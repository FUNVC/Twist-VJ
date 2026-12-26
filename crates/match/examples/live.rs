//! 本番用の照合: マイク(またはライン入力)から聴いて照合し、候補を標準出力に JSON で 1 行ずつ書く。
//!
//!   live --list-devices [--json]
//!   live <照合データ> [--device <名前(一致しなければ名前の一部)または 番号>] [--channel 1|2|mean] [--method A|AB|ABC]
//!   live <照合データ> --simulate <テスト音声.wav> [--limit 秒]   # マイクの代わりに wav を実時間で流す(音は出さない)
//!
//! <照合データ> は build_library の出力フォルダ(songs.json と fingerprints.bin がある)。
//!
//! 出力(標準出力。docs/tasks/005-live-quick-build.md の「プロセス間の約束」):
//!   {"t": 入力開始からの秒, "epoch": その最後のサンプルがマイクに入った UNIX 秒,
//!    "cands": [{"song", "file", "pos", "speed", "conf"}, ...最大 3],
//!    "follow": [{"song", "file", "pos", "speed", "hits"}, ...最大 2],
//!    "tempo": {"bpm", "beat_epoch", "conf"} または null}
//!   follow は追っている曲の直線(docs/architecture/adr/0006-unlock-by-following-locked-song.md、matcher::Follower)。
//!   song と file は cands と同じ、pos はその行の時点の原曲の位置 [s]、speed は直線の速度、hits は直近の一致数(整数)。
//!   追っている直線がなければ []。32 ビットの照合データで pairs.bin がなければ、follow の項目そのものを書かない
//!   tempo は docs/architecture/control-protocol.md の「追加 v1.1」。照合が当たっているかに関係なく常に解析する
//!   (matcher::TempoTracker)。beat_epoch は拍の頭の 1 つ(その行の最後のサンプル以前で最も新しいもの)の音の位置を
//!   epoch と同じ直線で UNIX 秒に直したもの。決まるまで(最初の 3〜5 秒)と長い無音のあとは null。
//!   chunk 秒(既定 0.5)の塊を処理するたびに 1 行(候補がなくても)。ログ・警告は標準エラーだけに書く。
//!
//! epoch の求め方
//!   録音コールバックに付いてくる capture 時刻(WASAPI では GetBuffer が返す QPC 位置 = その塊の先頭サンプルが
//!   取り込まれた時刻)を、UNIX 秒に直す。直し方: 主スレッドでストリームの時計(QueryPerformanceCounter)を
//!   システム時刻(GetSystemTimePreciseAsFileTime)2 回で挟んで読み、挟んだ幅が最小のものの差を使う。
//!   塊ごとの (通しのサンプル番号, 時刻) に直近 60 秒で直線を当て(傾き = 実際のサンプリング周波数、切片は中央値)、
//!   コールバックの揺れを均す。出力する行の epoch は、その行の最後のサンプル(境界)の番号をこの直線に入れた値。
//!   照合にかかった時間は入らない(何秒遅れて処理しても、同じサンプルには同じ epoch がつく)。

mod common;

use std::collections::VecDeque;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use matcher::dsp::Resampler;
use matcher::{Follower, HashKind, Library, Method, PairSource, PairsFile, StreamingMatcher, TempoTracker, SR};

fn log(msg: &str) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // 時刻は UTC の時:分:秒(ログの前後関係を見る用)
    let (h, m, s) = ((now / 3600) % 24, (now / 60) % 60, now % 60);
    let _ = writeln!(std::io::stderr(), "[{h:02}:{m:02}:{s:02}Z] {msg}");
}

/// システム時刻(UNIX 秒)。Windows では GetSystemTimePreciseAsFileTime(1 µs 未満の刻み)
fn wall_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// ---------------------------------------------------------------- 時刻

/// 通しのサンプル番号 n → そのサンプルが AD 変換された UNIX 秒
struct ClockModel {
    sr: f64,
    pts: VecDeque<(f64, f64)>,
    fit: Option<(f64, f64, f64)>, // (n_ref, e_ref, sec_per_sample)
}

impl ClockModel {
    const WIN_SEC: f64 = 60.0;

    fn new(sr: f64) -> Self {
        Self { sr, pts: VecDeque::new(), fit: None }
    }

    fn add(&mut self, n: f64, epoch: f64) {
        self.pts.push_back((n, epoch));
        while let (Some(f), Some(l)) = (self.pts.front(), self.pts.back()) {
            if l.0 - f.0 > Self::WIN_SEC * self.sr {
                self.pts.pop_front();
            } else {
                break;
            }
        }
    }

    fn refit(&mut self) {
        let Some(&(n_ref, e_ref0)) = self.pts.back() else { return };
        let xs: Vec<f64> = self.pts.iter().map(|p| p.0 - n_ref).collect();
        let ys: Vec<f64> = self.pts.iter().map(|p| p.1 - e_ref0).collect();
        let mut k = 1.0 / self.sr;
        if xs.len() >= 50 && xs[xs.len() - 1] - xs[0] > 10.0 * self.sr {
            let n = xs.len() as f64;
            let xm = xs.iter().sum::<f64>() / n;
            let ym = ys.iter().sum::<f64>() / n;
            let (mut sxy, mut sxx) = (0.0, 0.0);
            for (x, y) in xs.iter().zip(&ys) {
                sxy += (x - xm) * (y - ym);
                sxx += (x - xm) * (x - xm);
            }
            let kk = sxy / sxx;
            // ±1000 ppm を超えるものは信じない
            if (kk * self.sr - 1.0).abs() < 1e-3 {
                k = kk;
            }
        }
        let mut r: Vec<f64> = xs.iter().zip(&ys).map(|(x, y)| y - k * x).collect();
        r.sort_by(|a, b| a.total_cmp(b));
        let c = if r.len() % 2 == 1 { r[r.len() / 2] } else { (r[r.len() / 2 - 1] + r[r.len() / 2]) / 2.0 };
        self.fit = Some((n_ref, e_ref0 + c, k));
    }

    fn epoch(&self, n: f64) -> Option<f64> {
        self.fit.map(|(n_ref, e_ref, k)| e_ref + (n - n_ref) * k)
    }
}

// ---------------------------------------------------------------- 照合と出力

struct Engine {
    lib: Arc<Library>,
    method: Method,
    n_chunk: usize,
    matcher: StreamingMatcher,
    /// テンポの解析(照合と同じ音を同じ順に入れる。照合器と一緒に作り直す)
    tempo: TempoTracker,
    /// 曲の直線を追う(照合器と一緒に作り直す)。None なら follow を書かない
    follower: Option<Follower>,
    /// matcher を作り直したときの時刻のずれ
    t_base: f64,
    pending: Vec<f32>,
    proc_sec: VecDeque<f64>,
    n_lines: u64,
    n_errors: u64,
    /// 行を書いた時点での、その行の最後のサンプルの古さ [s](直近 120 行)
    ages: VecDeque<f64>,
}

impl Engine {
    fn new(lib: Arc<Library>, method: Method, chunk: f64, follower: Option<Follower>) -> Self {
        Self {
            matcher: StreamingMatcher::new(lib.clone(), method),
            tempo: TempoTracker::new(),
            follower,
            lib,
            method,
            n_chunk: (chunk * SR as f64).round() as usize,
            t_base: 0.0,
            pending: Vec::new(),
            proc_sec: VecDeque::new(),
            n_lines: 0,
            n_errors: 0,
            ages: VecDeque::new(),
        }
    }

    fn t_pushed(&self) -> f64 {
        self.t_base + self.matcher.samples_in() as f64 / SR as f64
    }

    fn t_buffered(&self) -> f64 {
        self.t_pushed() + self.pending.len() as f64 / SR as f64
    }

    /// x16 を足し、chunk ぶん溜まるたびに照合して出力する
    fn feed(&mut self, x16: &[f32], epoch_of_t: &dyn Fn(f64) -> Option<f64>) {
        self.pending.extend_from_slice(x16);
        while self.pending.len() >= self.n_chunk {
            let c: Vec<f32> = self.pending.drain(..self.n_chunk).collect();
            self.step(&c, epoch_of_t);
        }
    }

    fn step(&mut self, c: &[f32], epoch_of_t: &dyn Fn(f64) -> Option<f64>) {
        let t0 = Instant::now();
        let m = &mut self.matcher;
        let est = match catch_unwind(AssertUnwindSafe(|| m.push(c))) {
            Ok(e) => e,
            Err(_) => {
                self.n_errors += 1;
                log("照合で例外(照合器を作り直す)");
                let t = self.t_pushed() + c.len() as f64 / SR as f64;
                self.reset_matcher(t);
                Vec::new()
            }
        };
        let tr = &mut self.tempo;
        let tempo = match catch_unwind(AssertUnwindSafe(|| tr.push(c))) {
            Ok(e) => e,
            Err(_) => {
                log("テンポの解析で例外(作り直す)");
                self.tempo = TempoTracker::new();
                None
            }
        };
        let follow_json = self.follower.as_mut().map(|f| {
            let m = &self.matcher;
            let (fl, err) = f.update(&est, |h| m.hyps[h].alpha, m.recent_peaks(), m.now_frame());
            if let Some(e) = err {
                log(&format!("pairs.bin を読めない: {e}"));
            }
            let items: Vec<String> = fl
                .iter()
                .map(|x| {
                    let s = self.lib.songs.get(x.song);
                    format!(
                        "{{\"song\": {}, \"file\": {}, \"pos\": {}, \"speed\": {}, \"hits\": {}}}",
                        common::json_str(s.map(|s| s.name.as_str()).unwrap_or("")),
                        common::json_str(s.map(|s| s.path.as_str()).unwrap_or("")),
                        common::num(x.pos, 4),
                        common::num(x.speed, 6),
                        x.hits
                    )
                })
                .collect();
            format!(", \"follow\": [{}]", items.join(", "))
        });
        let t = self.t_pushed();
        let ep = epoch_of_t(t);
        // 拍の頭の時刻は、照合と同じ時計(epoch)に、音の位置から直す(処理にかかった時間は入らない)
        let tempo_json = match tempo {
            Some(e) => {
                let tb = self.t_base + e.beat_sample / SR as f64;
                match epoch_of_t(tb) {
                    Some(be) => format!(
                        "{{\"bpm\": {}, \"beat_epoch\": {be:.6}, \"conf\": {}}}",
                        common::num(e.bpm, 2),
                        common::num(e.conf, 2)
                    ),
                    None => "null".into(),
                }
            }
            None => "null".into(),
        };
        // 32 ビットの確信度は、20 ビットの半分のしきい値で同じ働きになる(指示書 004)。読む側のしきい値を 1 つで済ませるため、20 ビットの尺度にそろえる
        let scale = if self.lib.kind == HashKind::Triplet32 { 2.0 } else { 1.0 };
        let cands: Vec<String> = est
            .iter()
            .take(3)
            .map(|e| {
                let s = self.lib.songs.get(e.song);
                format!(
                    "{{\"song\": {}, \"file\": {}, \"pos\": {}, \"speed\": {}, \"conf\": {}}}",
                    common::json_str(s.map(|s| s.name.as_str()).unwrap_or("")),
                    common::json_str(s.map(|s| s.path.as_str()).unwrap_or("")),
                    common::num(e.pos, 4),
                    common::num(e.speed, 6),
                    common::num(e.conf * scale, 2)
                )
            })
            .collect();
        // その塊の入力の最大(dBFS)。16 kHz に直した後の値で代える(UI の入力レベル表示用)
        let peak = c.iter().fold(0.0f32, |p, v| p.max(v.abs())) as f64;
        let level_db = 20.0 * (peak + 1e-12).log10();
        let line = format!(
            "{{\"t\": {}, \"epoch\": {}, \"level_db\": {}, \"cands\": [{}]{}, \"tempo\": {}}}\n",
            common::num(t, 4),
            ep.map(|e| format!("{e:.6}")).unwrap_or_else(|| "null".into()),
            common::num(level_db.max(-120.0), 1),
            cands.join(", "),
            follow_json.unwrap_or_default(),
            tempo_json
        );
        let mut out = std::io::stdout().lock();
        if out.write_all(line.as_bytes()).and_then(|_| out.flush()).is_err() {
            log("標準出力に書けない(読む側が終了した)。終わる");
            std::process::exit(0);
        }
        self.n_lines += 1;
        if let Some(e) = ep {
            self.ages.push_back(wall_now() - e);
            if self.ages.len() > 120 {
                self.ages.pop_front();
            }
        }
        self.proc_sec.push_back(t0.elapsed().as_secs_f64());
        if self.proc_sec.len() > 120 {
            self.proc_sec.pop_front();
        }
    }

    fn reset_matcher(&mut self, t_now: f64) {
        self.matcher = StreamingMatcher::new(self.lib.clone(), self.method);
        self.tempo = TempoTracker::new();
        if let Some(f) = self.follower.as_mut() {
            f.reset();
        }
        self.t_base = t_now;
        self.pending.clear();
    }

    /// 入力の途切れ(捨てた音・再接続)。sec 秒を無音で埋めて時刻を保つ。長ければ照合器を作り直す
    fn gap(&mut self, sec: f64, why: &str) {
        let t_now = self.t_buffered() + sec.max(0.0);
        self.pending.clear();
        if sec <= 0.0 {
            return;
        }
        if sec > 20.0 {
            log(&format!("{why}: {sec:.1} 秒の途切れ。照合器を作り直す"));
            self.reset_matcher(t_now);
            return;
        }
        log(&format!("{why}: {sec:.2} 秒を無音で埋める"));
        let n = ((t_now - self.t_pushed()) * SR as f64).round() as i64;
        if n > 0 {
            let z = vec![0.0f32; n as usize];
            let m = &mut self.matcher;
            let tr = &mut self.tempo;
            if catch_unwind(AssertUnwindSafe(|| {
                m.push(&z);
                tr.push(&z);
            }))
            .is_err()
            {
                log("無音で埋めるときに例外(照合器を作り直す)");
                self.reset_matcher(t_now);
            }
        }
    }

    fn load_stats(&self) -> String {
        if self.proc_sec.is_empty() {
            return "処理 —".into();
        }
        let mean = self.proc_sec.iter().sum::<f64>() / self.proc_sec.len() as f64;
        let mx = self.proc_sec.iter().cloned().fold(0.0, f64::max);
        let ch = self.n_chunk as f64 / SR as f64;
        let age = if self.ages.is_empty() {
            String::new()
        } else {
            let a = self.ages.iter().sum::<f64>() / self.ages.len() as f64;
            let amax = self.ages.iter().cloned().fold(f64::MIN, f64::max);
            format!("  行を書いた時点の音の古さ 平均 {:.0} ms / 最大 {:.0} ms", a * 1000.0, amax * 1000.0)
        };
        format!(
            "処理 平均 {:.0} ms / 最大 {:.0} ms(塊 {:.2} 秒の {:.0}%){age}",
            mean * 1000.0,
            mx * 1000.0,
            ch,
            mean / ch * 100.0
        )
    }
}

// ---------------------------------------------------------------- 入力: wav を実時間で

struct Opts {
    device: Option<String>,
    channel: String,
    max_lag: f64,
    stall_sec: f64,
    fallback_after: u32,
    stat_every: f64,
    duration: Option<f64>,
}

fn run_simulate(path: &Path, limit: Option<f64>, o: &Opts, eng: &mut Engine) {
    let (x, sr) = match common::read_wav_mono(path) {
        Ok(v) => v,
        Err(e) => {
            log(&format!("wav を読めない: {e}"));
            std::process::exit(1);
        }
    };
    let mut x16 = matcher::dsp::resample(&x, sr, SR);
    if let Some(l) = limit {
        x16.truncate((l * SR as f64) as usize);
    }
    log(&format!("--simulate: {}({:.1} 秒)を実時間で流す(音は出さない)", path.display(), x16.len() as f64 / SR as f64));
    let start_wall = wall_now();
    let start = Instant::now();
    let n = eng.n_chunk;
    let mut i = 0usize;
    let mut last_stat = Instant::now();
    while i < x16.len() {
        let due = (i + n) as f64 / SR as f64; // この塊の最後のサンプルが「届く」時刻
        let el = start.elapsed().as_secs_f64();
        if due > el {
            std::thread::sleep(Duration::from_secs_f64(due - el));
        }
        let late = start.elapsed().as_secs_f64() - due;
        if late > o.max_lag {
            // 追いつけていない: 今の時刻まで飛ばす(捨てた分は無音で埋めて時刻を保つ)
            let j = (start.elapsed().as_secs_f64() * SR as f64) as usize;
            let j = j.saturating_sub(n);
            let j = (j - j % n).max(i).min(x16.len().saturating_sub(n));
            if j > i {
                log(&format!("警告: 処理が {late:.2} 秒遅れた。{:.1} 秒の音を捨てて追いつく", (j - i) as f64 / SR as f64));
                eng.gap((j - i) as f64 / SR as f64, "遅れ");
                i = j;
            }
        }
        let e = (i + n).min(x16.len());
        eng.feed(&x16[i..e], &|t| Some(start_wall + t));
        i = e;
        if last_stat.elapsed().as_secs_f64() > o.stat_every {
            last_stat = Instant::now();
            log(&format!("t={:.1}s  {}", eng.t_pushed(), eng.load_stats()));
        }
    }
    log(&format!("--simulate 終わり: {} 行。{}", eng.n_lines, eng.load_stats()));
}

// ---------------------------------------------------------------- 入力: マイク

fn dev_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "(名前不明)".into())
}

fn input_devices(host: &cpal::Host) -> Vec<cpal::Device> {
    host.input_devices().map(|it| it.collect()).unwrap_or_default()
}

/// --json: 1 行に 1 つ {"index","name","default"}(UI・起動スクリプトが読む用)
fn list_devices(json: bool) {
    let host = cpal::default_host();
    let def = host.default_input_device().map(|d| dev_name(&d));
    if json {
        for (i, d) in input_devices(&host).iter().enumerate() {
            let name = dev_name(d);
            println!(
                "{{\"index\": {i}, \"name\": {}, \"default\": {}}}",
                common::json_str(&name),
                Some(&name) == def.as_ref()
            );
        }
        return;
    }
    println!("ホスト: {:?}", host.id());
    for (i, d) in input_devices(&host).iter().enumerate() {
        let name = dev_name(d);
        let cfg = d
            .default_input_config()
            .map(|c| format!("{}ch, {} Hz, {:?}", c.channels(), c.sample_rate(), c.sample_format()))
            .unwrap_or_else(|e| format!("設定を取れない: {e}"));
        let mark = if Some(&name) == def.as_ref() { " [既定の入力]" } else { "" };
        println!("  {i:3}: {name}  ({cfg}){mark}");
    }
}

/// 番号 または 名前の一部。再接続のときは前に使った名前で探し直す(番号は変わることがある)
fn find_device(spec: Option<&str>, prev_name: Option<&str>, fallback_default: bool) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    let devs = input_devices(&host);
    let names: Vec<String> = devs.iter().map(dev_name).collect();
    if let Some(prev) = prev_name {
        if let Some(i) = names.iter().position(|n| n == prev) {
            return Ok(devs[i].clone());
        }
        if let Some(s) = spec.filter(|s| s.parse::<usize>().is_err()) {
            if let Some(i) = names.iter().position(|n| n.to_lowercase().contains(&s.to_lowercase())) {
                return Ok(devs[i].clone());
            }
        }
        if fallback_default {
            if let Some(d) = host.default_input_device() {
                log(&format!("警告: 入力デバイス '{prev}' が見つからない。既定の入力 {} を使う", dev_name(&d)));
                return Ok(d);
            }
        }
        return Err(format!("入力デバイス '{prev}' が見つからない"));
    }
    let fallback = |e: String| -> Result<cpal::Device, String> {
        if fallback_default {
            if let Some(d) = host.default_input_device() {
                log(&format!("警告: {e}。既定の入力 {} を使う", dev_name(&d)));
                return Ok(d);
            }
        }
        Err(e)
    };
    match spec {
        None => host.default_input_device().ok_or_else(|| "既定の入力デバイスがない".to_string()),
        Some(s) => {
            // 見つからないときは待たずに既定の入力に落とす(何もない番号・名前で黙って無音にならないように。009)
            let fallback_now = |e: String| -> Result<cpal::Device, String> {
                match host.default_input_device() {
                    Some(d) => {
                        log(&format!("警告: {e}。既定の入力 {} を使う", dev_name(&d)));
                        Ok(d)
                    }
                    None => Err(e),
                }
            };
            if let Ok(i) = s.parse::<usize>() {
                return match devs.get(i) {
                    Some(d) => Ok(d.clone()),
                    None => fallback_now(format!("デバイス {i} はない(--list-devices で確かめる)")),
                };
            }
            // 名前がそのまま一致するものを先に探す
            if let Some(i) = names.iter().position(|n| n == s) {
                return Ok(devs[i].clone());
            }
            let hits: Vec<usize> =
                (0..names.len()).filter(|&i| names[i].to_lowercase().contains(&s.to_lowercase())).collect();
            if hits.is_empty() {
                return fallback_now(format!("入力デバイス '{s}' が見つからない"));
            }
            if hits.len() != 1 {
                let l: Vec<String> = hits.iter().map(|&i| format!("{i}: {}", names[i])).collect();
                return fallback(format!("'{s}' に当たる入力デバイスが {} 個: {l:?}。番号で指定してください", hits.len()));
            }
            Ok(devs[hits[0]].clone())
        }
    }
}

enum Msg {
    Data { n: u64, capture_ns: u128, frames: usize, wall: f64, x: Vec<f32> },
    Error(cpal::Error),
}

fn build_stream<T>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    ch_sel: usize, // 0 = 平均、1.. = チャンネル番号
    tx: mpsc::Sender<Msg>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let nch = cfg.channels as usize;
    let tx2 = tx.clone();
    let mut n: u64 = 0;
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let w = wall_now();
            let ts = info.timestamp();
            let frames = data.len() / nch.max(1);
            let mut x = Vec::with_capacity(frames);
            for f in data.chunks_exact(nch) {
                let v = if ch_sel == 0 {
                    f.iter().map(|&s| <f32 as cpal::FromSample<T>>::from_sample_(s)).sum::<f32>() / nch as f32
                } else {
                    <f32 as cpal::FromSample<T>>::from_sample_(f[ch_sel - 1])
                };
                x.push(v);
            }
            let _ = tx.send(Msg::Data { n, capture_ns: ts.capture.as_nanos(), frames, wall: w, x });
            n += frames as u64;
        },
        move |e: cpal::Error| {
            let _ = tx2.send(Msg::Error(e));
        },
        None,
    )
}

/// ストリームの時計(StreamInstant)→ UNIX 秒 の差。システム時刻 2 回で挟み、幅が最小のものを使う
struct QpcOffset {
    pts: VecDeque<(f64, f64)>, // (差, 挟んだ幅)
}

impl QpcOffset {
    fn measure(&mut self, stream: &cpal::Stream) {
        for _ in 0..3 {
            let w1 = wall_now();
            let q = stream.now().as_nanos() as f64 * 1e-9;
            let w2 = wall_now();
            self.pts.push_back(((w1 + w2) / 2.0 - q, w2 - w1));
        }
        while self.pts.len() > 60 {
            self.pts.pop_front();
        }
    }
    fn get(&self) -> Option<(f64, f64)> {
        self.pts.iter().cloned().min_by(|a, b| a.1.total_cmp(&b.1))
    }
}

fn run_live(o: &Opts, eng: &mut Engine) {
    let t_end = o.duration.map(|d| Instant::now() + Duration::from_secs_f64(d));
    let mut prev_name: Option<String> = None;
    let mut fail_count = 0u32;
    let mut last_epoch_end: Option<f64> = None;
    loop {
        if t_end.is_some_and(|t| Instant::now() > t) {
            return;
        }
        let r = catch_unwind(AssertUnwindSafe(|| {
            run_live_once(o, eng, &mut prev_name, fail_count, &mut last_epoch_end, t_end)
        }))
        .unwrap_or_else(|_| Err("入力の処理で例外".to_string()));
        match r {
            Ok(()) => return,
            Err(e) => {
                fail_count += 1;
                log(&format!("入力のエラー: {e}。1 秒後に再接続する({fail_count} 回目)"));
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
}

fn run_live_once(
    o: &Opts,
    eng: &mut Engine,
    prev_name: &mut Option<String>,
    fail_count: u32,
    last_epoch_end: &mut Option<f64>,
    t_end: Option<Instant>,
) -> Result<(), String> {
    let dev = find_device(o.device.as_deref(), prev_name.as_deref(), fail_count >= o.fallback_after)?;
    let name = dev_name(&dev);
    let sup = dev.default_input_config().map_err(|e| format!("入力の設定を取れない: {e}"))?;
    let sr_in = sup.sample_rate();
    let nch = sup.channels() as usize;
    let mut ch_sel = match o.channel.as_str() {
        "mean" => 0,
        s => s.parse::<usize>().unwrap_or(1),
    };
    if ch_sel > nch {
        log(&format!("警告: --channel {ch_sel} がない({nch}ch)。1 を使う"));
        ch_sel = 1;
    }
    let cfg = cpal::StreamConfig { channels: sup.channels(), sample_rate: sr_in, buffer_size: cpal::BufferSize::Default };
    let (tx, rx) = mpsc::channel::<Msg>();
    let stream = match sup.sample_format() {
        cpal::SampleFormat::F32 => build_stream::<f32>(&dev, cfg, ch_sel, tx),
        cpal::SampleFormat::I16 => build_stream::<i16>(&dev, cfg, ch_sel, tx),
        cpal::SampleFormat::I32 => build_stream::<i32>(&dev, cfg, ch_sel, tx),
        cpal::SampleFormat::U16 => build_stream::<u16>(&dev, cfg, ch_sel, tx),
        f => return Err(format!("対応していない形式 {f:?}")),
    }
    .map_err(|e| format!("入力を開けない: {e}"))?;
    stream.play().map_err(|e| format!("入力を始められない: {e}"))?;
    *prev_name = Some(name.clone());
    log(&format!(
        "入力: {name}  {sr_in} Hz, {nch}ch, チャンネル {}, 形式 {:?}",
        if ch_sel == 0 { "mean".to_string() } else { ch_sel.to_string() },
        sup.sample_format()
    ));
    let mut qpc = QpcOffset { pts: VecDeque::new() };
    qpc.measure(&stream);
    let mut rs = Resampler::new(sr_in, SR);
    let mut clock = ClockModel::new(sr_in as f64);
    let mut n_seg0: f64 = 0.0; // このリサンプラが始まった入力サンプル番号
    let mut t_seg0 = eng.t_buffered(); // そのときの照合の時刻
    let mut got_any = false;
    let mut no_cap_warned = false;
    let mut last_stat = Instant::now();
    let mut last_data = Instant::now();
    let mut peak = 0.0f32;
    let mut n_xrun = 0u64;
    // コールバックの遅れ = コールバックで読んだシステム時刻 - その塊の最後のサンプルの取り込み時刻(UNIX 秒に直したもの)
    let mut cb_delay: VecDeque<f64> = VecDeque::new();
    let mut cb_frames = 0usize;
    let mut y = Vec::new();
    loop {
        if t_end.is_some_and(|t| Instant::now() > t) {
            return Ok(());
        }
        let first = rx.recv_timeout(Duration::from_millis(200));
        qpc.measure(&stream);
        let mut items = Vec::new();
        match first {
            Ok(m) => items.push(m),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("入力のストリームが閉じた".into()),
        }
        while let Ok(m) = rx.try_recv() {
            items.push(m);
        }
        let mut data = Vec::new();
        for m in items {
            match m {
                Msg::Data { n, capture_ns, frames, wall, x } => data.push((n, capture_ns, frames, wall, x)),
                Msg::Error(e) => {
                    if e.kind() == cpal::ErrorKind::Xrun {
                        n_xrun += 1;
                    } else {
                        return Err(format!("入力のエラー: {e}"));
                    }
                }
            }
        }
        if data.is_empty() {
            if last_data.elapsed().as_secs_f64() > o.stall_sec {
                return Err(format!("入力が {} 秒止まった", o.stall_sec));
            }
            continue;
        }
        last_data = Instant::now();
        // 時計: capture 時刻(ストリームの時計)→ UNIX 秒
        let off = qpc.get().map(|p| p.0);
        for (n, cap, frames, wall, _) in &data {
            match (off, *cap > 0) {
                (Some(off), true) => {
                    let e = *cap as f64 * 1e-9 + off;
                    clock.add(*n as f64, e);
                    cb_delay.push_back(wall - (e + *frames as f64 / sr_in as f64));
                    if cb_delay.len() > 1000 {
                        cb_delay.pop_front();
                    }
                    cb_frames = *frames;
                }
                _ => {
                    if !no_cap_warned {
                        log("警告: ドライバーが取り込み時刻を返さない。コールバックの時刻で代える(精度が落ちる)");
                        no_cap_warned = true;
                    }
                    clock.add(*n as f64, wall - *frames as f64 / sr_in as f64);
                }
            }
        }
        clock.refit();
        // 遅れ: 溜まった音が多すぎたら古いものを捨てる
        let backlog = data.iter().map(|d| d.4.len()).sum::<usize>() as f64 / sr_in as f64;
        if backlog > o.max_lag {
            let need = eng.n_chunk as f64 / SR as f64 * sr_in as f64;
            let mut acc = 0usize;
            let mut k = data.len();
            while k > 0 {
                k -= 1;
                acc += data[k].4.len();
                if acc as f64 >= need {
                    break;
                }
            }
            data.drain(..k);
            let n_new = data[0].0 as f64;
            log(&format!("警告: 処理が {backlog:.2} 秒遅れた。古い音を捨てて追いつく"));
            let t_new = t_seg0 + (n_new - n_seg0) / sr_in as f64;
            let gap = t_new - eng.t_buffered();
            eng.gap(gap, "遅れ");
            rs = Resampler::new(sr_in, SR);
            n_seg0 = n_new;
            t_seg0 = eng.t_buffered();
        } else if !got_any {
            // 再接続の後の最初の音: 前の音の終わりから途切れた分を無音で埋める
            if let (Some(prev_end), Some(e0)) = (*last_epoch_end, clock.epoch(data[0].0 as f64)) {
                eng.gap(e0 - prev_end, "再接続");
            }
            n_seg0 = data[0].0 as f64;
            t_seg0 = eng.t_buffered();
        }
        got_any = true;
        y.clear();
        for d in &data {
            peak = d.4.iter().fold(peak, |p, v| p.max(v.abs()));
            rs.process(&d.4, false, &mut y);
        }
        let (n0, t0, sr) = (n_seg0, t_seg0, sr_in as f64);
        let epoch_of_t = |t: f64| clock.epoch(n0 + (t - t0) * sr);
        eng.feed(&y, &epoch_of_t);
        *last_epoch_end = epoch_of_t(eng.t_buffered());
        if last_stat.elapsed().as_secs_f64() > o.stat_every {
            last_stat = Instant::now();
            log(&format!(
                "t={:.1}s  入力の最大 {:.1} dBFS  {}  入力の異常 {} 回",
                eng.t_pushed(),
                20.0 * (peak as f64 + 1e-12).log10(),
                eng.load_stats(),
                n_xrun
            ));
            peak = 0.0;
            if let (Some((_, _, k)), Some((_, wq))) = (clock.fit, qpc.get()) {
                let ppm = (k * sr_in as f64 - 1.0) * 1e6;
                let mut d: Vec<f64> = cb_delay.iter().cloned().collect();
                d.sort_by(|a, b| a.total_cmp(b));
                let q = |p: f64| if d.is_empty() { f64::NAN } else { d[((d.len() - 1) as f64 * p) as usize] * 1000.0 };
                log(&format!(
                    "  時計: 録音機器とシステム時刻の速さの違い {ppm:+.2} ppm、時計の読み取りの幅 {:.2} µs、\
                     1 回のコールバック {cb_frames} サンプル、コールバックの遅れ(塊の最後のサンプル→コールバック) \
                     最小 {:.3} / 中央 {:.3} / 最大 {:.3} ms",
                    wq * 1e6,
                    q(0.0),
                    q(0.5),
                    q(1.0)
                ));
            }
        }
    }
}

// ---------------------------------------------------------------- main

fn find_library(p: &Path) -> PathBuf {
    if !p.join("fingerprints.bin").exists() && p.join("library").join("fingerprints.bin").exists() {
        return p.join("library");
    }
    p.to_path_buf()
}

fn main() {
    let args = common::Args::parse(&["list-devices", "debug", "json"]);
    if args.flag("list-devices") {
        list_devices(args.flag("json"));
        return;
    }
    if args.pos.is_empty() {
        eprintln!(
            "使い方: live <照合データ> [--list-devices [--json]] [--device 名前|番号] [--channel 1|2|mean] [--method A|AB|ABC]\n\
             \x20         [--simulate wav] [--limit 秒] [--duration 秒] [--chunk 0.5] [--max-lag 1.5] [--stall-sec 2]\n\
             \x20         [--fallback-after 10] [--stat-every 10]"
        );
        std::process::exit(2);
    }
    let channel = args.get("channel").unwrap_or("1").to_string();
    if !["1", "2", "mean"].contains(&channel.as_str()) {
        eprintln!("--channel は 1 / 2 / mean");
        std::process::exit(2);
    }
    let method: Method = args.get("method").unwrap_or("A").parse().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2)
    });
    let chunk = args.f64_or("chunk", 0.5);
    let libdir = find_library(Path::new(&args.pos[0]));
    let mut lib = match Library::load(&libdir) {
        Ok(l) => l,
        Err(e) => {
            log(&format!("照合データを読めない: {}: {e}", libdir.display()));
            std::process::exit(1);
        }
    };
    if let Some(n) = args.get("augment").and_then(|v| v.parse::<usize>().ok()) {
        log(&format!("測定用: 照合データを複製して {n} 曲相当にする"));
        lib = lib.augmented(n);
    }
    log(&format!(
        "照合データ: {} 曲、ハッシュ({} ビット){} 件、方式 {:?}、塊 {} 秒",
        lib.n_songs(),
        lib.kind.bits(),
        lib.n_entries(),
        method,
        chunk,
    ));
    let missing: Vec<&str> =
        lib.songs.iter().filter(|s| !Path::new(&s.path).exists()).map(|s| s.name.as_str()).take(5).collect();
    if !missing.is_empty() {
        log(&format!("警告: MV のファイルが見つからない曲がある(照合データを作り直す): {missing:?}"));
    }
    let o = Opts {
        // 環境変数 MATCHER_DEVICE でも渡せる(.cmd を経由しても名前の文字が崩れないように)
        device: args
            .get("device")
            .map(|s| s.to_string())
            .or_else(|| std::env::var("MATCHER_DEVICE").ok())
            .filter(|s| !s.trim().is_empty()),
        channel,
        max_lag: args.f64_or("max-lag", 1.5),
        stall_sec: args.f64_or("stall-sec", 2.0),
        fallback_after: args.f64_or("fallback-after", 10.0) as u32,
        stat_every: args.f64_or("stat-every", 10.0),
        duration: args.get("duration").and_then(|v| v.parse().ok()),
    };
    let lib = Arc::new(lib);
    let follower = match lib.kind {
        HashKind::Pair20 => Some(Follower::new(PairSource::Library(lib.clone()))),
        HashKind::Triplet32 => match PairsFile::open(&libdir, lib.n_songs()) {
            Ok(Some(f)) => Some(Follower::new(PairSource::File(f))),
            Ok(None) => {
                log("照合データに pairs.bin がないので、曲の直線を追わない(follow を書かない)");
                None
            }
            Err(e) => {
                log(&format!("pairs.bin を読めないので、曲の直線を追わない(follow を書かない): {e}"));
                None
            }
        },
    };
    let mut eng = Engine::new(lib, method, chunk, follower);
    if let Some(sim) = args.get("simulate") {
        run_simulate(Path::new(sim), args.get("limit").and_then(|v| v.parse().ok()), &o, &mut eng);
    } else {
        run_live(&o, &mut eng);
    }
}
