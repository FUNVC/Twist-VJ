//! 005 B:本番用。標準入力から照合の結果(JSON 1 行ずつ)を読み、MV を出す。当たらないときは汎用素材をループで流す。
//! 基準時計はシステムの時刻(UNIX 秒)。照合の側が付けた `epoch`(最後のサンプルがマイクに入った時刻)をアンカーの input_time にする。
//!
//! 008:UI から操作する制御の口(`--control-port`、docs/architecture/control-protocol.md)と、手動レイヤー(複数)、
//! ブレンド、確認待ちモード、出力プレビュー(`--preview-port`)。制御の接続がなければ、いままでと同じに動く
//! (下から「汎用素材」(指定フォルダを順に流す。MV が出ている間は隠れる)、「自動(MV)」の 2 枚)。
//!
//! 最優先は「落ちない・黒画面にならない」:壊れた行は読み飛ばし、MV が出せなければ汎用素材に戻し、
//! 入力が 3 秒来なければ汎用素材に戻して状態を出す。入力が終わっても窓は閉じない。

use crate::comp::{Blend, Comp, Draw, LayerGpu};
use crate::control::{Control, Preview};
use crate::data::{Cand, Follow, Rec};
use crate::decoder::Decoder;
use crate::perf::{Perf, StallMark};
use crate::play::{draw_text, OV_LINES, OV_SCALE};
use crate::player::{Player, PlayerCfg};
use crate::screen;
use crate::sync::{Event, LockKind, Params};
use crate::tempo::{Reading, Tempo, TestTempo};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

pub struct LiveCfg {
    pub generic_dir: Option<PathBuf>,
    pub window: bool,
    pub display: Option<usize>,
    pub list_displays: bool,
    pub exit_after: Option<f64>,
    pub latency_ms: f64,
    pub show_status: bool,
    pub stale_sec: f64,
    /// 照合の側をこのコマンドラインで起動し(cmd.exe /c。Windows 以外では /bin/sh -c)、その標準出力を読む。PowerShell のパイプを使わないため
    pub from_cmd: Option<String>,
    /// 008:制御の口(127.0.0.1)。0 なら空きを選ぶ
    pub control_port: Option<u16>,
    /// 008:出力プレビューの口
    pub preview_port: Option<u16>,
    /// 011:使う GPU(high / low / 名前の一部)
    pub gpu: String,
    /// 011:プロセスの優先度(above / high / normal)
    pub priority: String,
    /// 011:オフスクリーン経由で描く(比べる用)
    pub offscreen: bool,
    /// 012:照合の行に tempo がないとき、決まった BPM の解析値が届いたことにする("128" / "128,140@20")
    pub test_bpm: Option<String>,
    /// 012:--test-bpm の拍の頭の時刻のばらつき(ms)
    pub test_bpm_jitter_ms: f64,
    /// 012:照合の行の tempo を使わず、いつも --test-bpm の値を使う
    pub test_bpm_force: bool,
    /// 012:テンポの解析値ごとに標準エラーへ 1 行
    pub tempo_log: bool,
    /// 012:これより低い確信度の解析値は使わない
    pub tempo_min_conf: f64,
    /// 012:解析値がこの秒数来なければ hold
    pub tempo_hold_sec: f64,
}

pub fn epoch_now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// ------------------------------------------------------------------ 入力

#[derive(Deserialize)]
struct LineCand {
    song: serde_json::Value,
    file: String,
    pos: f64,
    speed: f64,
    conf: f64,
}

#[derive(Deserialize)]
struct Line {
    #[allow(dead_code)]
    t: f64,
    epoch: f64,
    #[serde(default)]
    level_db: Option<f64>,
    cands: Vec<LineCand>,
    /// 012:テンポの解析(任意。形が違っても行は捨てない)
    #[serde(default)]
    tempo: Option<Value>,
    /// ADR 0006:ロック中の曲を追って数えた一致(任意。形が違っても行は捨てない)
    #[serde(default)]
    follow: Option<Value>,
}

#[derive(Deserialize)]
struct LineFollow {
    song: Value,
    file: String,
    pos: f64,
    hits: u32,
}

/// 曲 id を引くキー。同じ名前の曲があるので、ファイルと合わせて引く
fn song_key(song: &Value, file: &str) -> String {
    match song {
        Value::String(s) => format!("{s}\u{0}{file}"),
        v => format!("{v}\u{0}{file}"),
    }
}

/// 行の follow をエンジンの曲 id に直す。形が違えば None(follow のない行と同じに扱う)。
/// ids は cands の song → エンジンの曲 id。cands に出たことのない曲はロック中の曲ではないので落とす
fn follows(v: Option<Value>, ids: &HashMap<String, i64>) -> Option<Vec<Follow>> {
    let items: Vec<LineFollow> = serde_json::from_value(v?).ok()?;
    Some(items.into_iter().filter_map(|f| Some(Follow { song: *ids.get(&song_key(&f.song, &f.file))?, pos: f.pos, hits: f.hits })).collect())
}

enum Msg {
    Line(Line),
    Bad(String),
    Eof,
}

/// 入力:標準入力、または --from-cmd で起動した照合の側の標準出力
fn spawn_reader(src: Box<dyn std::io::Read + Send>) -> Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut lock = std::io::BufReader::new(src);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match lock.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let s = String::from_utf8_lossy(&buf);
            let s = s.trim().trim_start_matches('\u{feff}');
            if s.is_empty() {
                continue;
            }
            let m = match serde_json::from_str::<Line>(s) {
                Ok(l) if l.epoch.is_finite() && l.cands.iter().all(|c| c.pos.is_finite() && c.speed.is_finite() && c.speed > 0.5 && c.speed < 2.0) => Msg::Line(l),
                Ok(_) => Msg::Bad("値がおかしい".into()),
                Err(e) => Msg::Bad(format!("{e}")),
            };
            if tx.send(m).is_err() {
                return;
            }
        }
        let _ = tx.send(Msg::Eof);
    });
    rx
}

// ------------------------------------------------------------------ クリップ(手動レイヤーの中身)

/// 静止画として扱う拡張子(クリップのみ。汎用素材のフォルダと MV の探索では拾わない)
const IMAGE_EXT: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

fn is_image(p: &std::path::Path) -> bool {
    p.extension().and_then(|x| x.to_str()).is_some_and(|x| IMAGE_EXT.contains(&x.to_ascii_lowercase().as_str()))
}

/// 1 本の動画を、速度とループの指定で流す。フレームの時刻 pts を、時刻 t0 + pts / speed に出す。
/// 静止画は 1 回だけデコードし、その絵を出し続ける(ループ・速度は使わない。尺は None)
struct Clip {
    file: PathBuf,
    still: bool,
    looping: bool,
    speed: f64,
    dec: Option<Decoder>,
    /// ループ用に先に起動しておく次のデコーダー(頭から)
    next: Option<Decoder>,
    t0: Option<f64>,
    /// 出したフレームの pts
    cur_pts: Option<f64>,
    /// 隠れたあと、続きを出すときの位置
    resume_at: f64,
    duration: Option<f64>,
    /// 1 枚も出せなかった
    failed: bool,
    /// ループしないクリップの終わり(最後のフレームを出し続けている)
    ended: bool,
    spawned: Instant,
    got_first: bool,
    w: u32,
    h: u32,
    gen: u64,
    /// 動画の 1 フレームの長さ(秒、動画の時間)。pts の差から見積もる
    fd: f64,
    last_n: Option<u64>,
    stall: StallMark,
    /// 012:最後に出したフレームの画素を持っておく(拍ごとの切り替えで、裏で流しているものに切り替えたときに出す)
    keep_last: bool,
    last: Option<Vec<u8>>,
}

impl Clip {
    fn new(file: PathBuf, looping: bool, speed: f64, w: u32, h: u32, gen: u64) -> Clip {
        Clip {
            still: is_image(&file),
            file,
            looping,
            speed: if speed.is_finite() { speed.clamp(0.05, 8.0) } else { 1.0 },
            dec: None,
            next: None,
            t0: None,
            cur_pts: None,
            resume_at: 0.0,
            duration: None,
            failed: false,
            ended: false,
            spawned: Instant::now(),
            got_first: false,
            w,
            h,
            gen,
            fd: 1.0 / 30.0,
            last_n: None,
            stall: StallMark::default(),
            keep_last: false,
            last: None,
        }
    }

    fn name(&self) -> String {
        self.file.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn spawn(&mut self, pos: f64) -> Result<Decoder, String> {
        self.gen += 1;
        if !self.file.is_file() {
            return Err(format!("ファイルがない: {}", self.file.display()));
        }
        if self.still {
            return Decoder::spawn_still(&self.file, self.w, self.h, self.gen);
        }
        Decoder::spawn(&self.file, pos, self.w, self.h, 8, self.gen)
    }

    /// デコードを止める(隠れている間)。最後の絵はレイヤーに残る
    fn pause(&mut self) {
        if self.still {
            // 静止画は 1 枚出したらデコーダーを持たない。出す前ならそのまま待つ
            return;
        }
        if self.dec.is_some() || self.next.is_some() {
            self.resume_at = self.cur_pts.unwrap_or(0.0);
            self.dec = None;
            self.next = None;
            self.t0 = None;
            self.last_n = None;
        }
    }

    /// 時刻 now に出すフレームを選ぶ。新しい絵があれば f(画素) を呼ぶ。
    /// 返り値:デコードが間に合わず同じ絵を出した(動画の 1 フレームにつき 1 回 true)
    fn tick(&mut self, now: f64, f: &mut dyn FnMut(&[u8])) -> bool {
        if self.failed || self.ended {
            return false;
        }
        if self.still {
            self.tick_still(f);
            return false;
        }
        if self.dec.is_none() {
            match self.spawn(self.resume_at) {
                Ok(d) => {
                    self.dec = Some(d);
                    self.t0 = None;
                }
                Err(e) => {
                    eprintln!("クリップ: {e}");
                    self.failed = true;
                    return false;
                }
            }
        }
        let dec = self.dec.as_ref().unwrap();
        let (t0, speed, fd, cur) = (self.t0, self.speed, self.fd, self.cur_pts);
        let (taken, eof_empty, any, dur, behind) = dec.with(|st| {
            let t0v = match t0 {
                Some(v) => v,
                None => match st.q.front() {
                    Some(f) => now - f.pts / speed,
                    None => return (None, st.eof, st.first_frame_at.is_some(), st.duration, false),
                },
            };
            let pos = (now - t0v) * speed;
            let mut j = None;
            for (i, f) in st.q.iter().enumerate() {
                if f.pts <= pos + 0.008 {
                    j = Some(i);
                } else {
                    break;
                }
            }
            // 出すべき位置まで、デコードが追いついていない(起動・頭出しの直後は数えない)
            let newest = st.q.back().map(|f| f.pts).or(cur);
            let behind = t0.is_some() && !st.eof && newest.is_some_and(|l| l < pos - fd * 1.5);
            (j.map(|j| (st.take_upto(j), t0v)), st.eof && st.q.is_empty(), st.first_frame_at.is_some(), st.duration, behind)
        });
        let stalled = self.stall.check(behind, now, fd / speed.max(0.05));
        if self.duration.is_none() {
            self.duration = dur;
        }
        if let Some((fr, t0v)) = taken {
            self.t0 = Some(t0v);
            if let (Some(p), Some(n)) = (self.cur_pts, self.last_n) {
                let dt = fr.pts - p;
                if fr.n == n + 1 && dt > 0.0 && dt < 0.2 {
                    self.fd = 0.9 * self.fd + 0.1 * dt;
                }
            }
            self.last_n = Some(fr.n);
            self.cur_pts = Some(fr.pts);
            f(&fr.data);
            if !self.got_first {
                self.got_first = true;
                eprintln!("クリップ {}: 起動から最初のフレームまで {:.0} ms", self.name(), self.spawned.elapsed().as_secs_f64() * 1000.0);
            }
            if self.keep_last {
                if let Some(old) = self.last.replace(fr.data) {
                    dec.recycle(old);
                }
            } else {
                dec.recycle(fr.data);
            }
        }
        // ループ:終わりの 1.5 秒前に次(頭から)を起動しておく
        if self.looping && self.next.is_none() {
            if let (Some(d), Some(p)) = (self.duration, self.cur_pts) {
                if p > d - 1.5 * self.speed.max(1.0) {
                    self.next = self.spawn(0.0).ok();
                }
            }
        }
        if eof_empty {
            if !any && !self.got_first {
                eprintln!("クリップを再生できない: {}", self.file.display());
                self.failed = true;
                self.dec = None;
            } else if !any {
                // 頭出しした先にフレームがない(終わりの近く)
                if self.looping {
                    self.resume_at = 0.0;
                    self.dec = None;
                } else {
                    self.ended = true;
                    self.dec = None;
                }
            } else if self.looping {
                self.dec = self.next.take();
                self.t0 = None;
                self.last_n = None;
                self.resume_at = 0.0;
            } else {
                self.ended = true;
                self.dec = None;
            }
        }
        stalled
    }

    /// 静止画:1 枚目が来たら出してデコーダーを捨てる。あとは何もしない(絵はレイヤーのテクスチャに残る)
    fn tick_still(&mut self, f: &mut dyn FnMut(&[u8])) {
        if self.got_first {
            return;
        }
        if self.dec.is_none() {
            match self.spawn(0.0) {
                Ok(d) => self.dec = Some(d),
                Err(e) => {
                    eprintln!("クリップ: {e}");
                    self.failed = true;
                    return;
                }
            }
        }
        let dec = self.dec.as_ref().unwrap();
        let (fr, eof) = dec.with(|st| (if st.q.is_empty() { None } else { Some(st.take_upto(0)) }, st.eof && st.q.is_empty()));
        if let Some(fr) = fr {
            f(&fr.data);
            self.got_first = true;
            eprintln!("クリップ {}(静止画): 起動から表示まで {:.0} ms", self.name(), self.spawned.elapsed().as_secs_f64() * 1000.0);
            if self.keep_last {
                self.last = Some(fr.data);
            }
            self.dec = None;
        } else if eof {
            eprintln!("クリップを再生できない: {}", self.file.display());
            self.failed = true;
            self.dec = None;
        }
    }

    fn pos(&self) -> Option<f64> {
        if self.still {
            return None;
        }
        self.cur_pts
    }
}

/// フォルダの下(深さ 8 まで)の動画を集める
fn walk_videos(d: &std::path::Path, depth: usize, out: &mut Vec<PathBuf>) {
    const EXT: [&str; 6] = ["mp4", "mkv", "mov", "webm", "avi", "m4v"];
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 8 {
                walk_videos(&p, depth + 1, out);
            }
        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| EXT.contains(&x.to_ascii_lowercase().as_str())) {
            out.push(p);
        }
    }
}

/// 汎用素材:フォルダの動画を名前順に流す(005 の動き)
struct Folder {
    files: Vec<PathBuf>,
    idx: usize,
    clip: Option<Clip>,
    fails: usize,
    retry_at: f64,
}

impl Folder {
    fn new(dir: Option<&PathBuf>) -> Folder {
        // 下の階層まで探す(009)。動画でないファイルは無視する
        let mut files: Vec<PathBuf> = Vec::new();
        if let Some(d) = dir {
            walk_videos(d, 0, &mut files);
        }
        files.sort();
        Folder { files, idx: 0, clip: None, fails: 0, retry_at: 0.0 }
    }

    fn name(&self) -> String {
        self.files.get(self.idx).and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "(none)".into())
    }

    fn tick(&mut self, now: f64, w: u32, h: u32, f: &mut dyn FnMut(&[u8])) -> bool {
        if self.files.is_empty() || now < self.retry_at {
            return false;
        }
        if self.clip.is_none() {
            // 1 本だけならループ(切れ目なし)
            self.clip = Some(Clip::new(self.files[self.idx].clone(), self.files.len() == 1, 1.0, w, h, 1_000_000 + self.idx as u64 * 1000));
        }
        let c = self.clip.as_mut().unwrap();
        let stalled = c.tick(now, f);
        if c.failed {
            self.fails += 1;
            eprintln!("汎用素材を再生できない: {}", self.name());
            if self.fails >= self.files.len() {
                // 全部だめ:5 秒おいてやり直す(起動を繰り返して CPU を使い切らない)
                self.retry_at = now + 5.0;
                self.fails = 0;
            }
            self.clip = None;
            self.idx = (self.idx + 1) % self.files.len();
        } else if c.ended {
            self.fails = 0;
            self.clip = None;
            self.idx = (self.idx + 1) % self.files.len();
        } else if c.got_first {
            self.fails = 0;
        }
        stalled
    }

    fn pause(&mut self) {
        if let Some(c) = &mut self.clip {
            c.pause();
        }
    }
}

/// 012:拍ごとの切り替え。items の動画はすべて裏で流し続け、見せるもの(index)だけを拍の頭で替える
struct Seq {
    items: Vec<Clip>,
    index: usize,
    step: u32,
    /// 最後に数えた「step 拍の区切り」の番号(floor(拍 / step))。None = 次のフレームで数え始める(進めない)
    boundary: Option<i64>,
    /// レイヤーのテクスチャにいま入っている絵が、どの item のものか
    shown: Option<usize>,
}

impl Seq {
    /// 拍の位置 beat で区切りを越えていたら進める。越えた区切りの拍(step の倍数)を返す
    fn advance(&mut self, beat: f64) -> Option<i64> {
        let k = (beat / self.step as f64).floor() as i64;
        match self.boundary {
            None => {
                self.boundary = Some(k);
                None
            }
            Some(b) if k > b => {
                self.boundary = Some(k);
                let n = self.items.len();
                if n > 1 {
                    // 隠れていた間に何区切りも進んだときは、その分だけ進める(そのときの拍のスロットを出す)
                    let d = ((k - b) as usize) % n;
                    for _ in 0..d {
                        self.index = self.next_ok(self.index);
                    }
                    if d == 0 {
                        return None;
                    }
                    return Some(k * self.step as i64);
                }
                None
            }
            _ => None,
        }
    }

    /// i の次の、再生できる item(全部だめなら i のまま)
    fn next_ok(&self, i: usize) -> usize {
        let n = self.items.len();
        for d in 1..=n {
            let j = (i + d) % n;
            if !self.items[j].failed {
                return j;
            }
        }
        i
    }
}

enum Source {
    Empty,
    Clip(Clip),
    Folder(Folder),
    Seq(Seq),
}

#[derive(Clone, Copy, PartialEq)]
enum Link {
    Always,
    WhenNoMatch,
}

struct Layer {
    id: String,
    name: String,
    auto: bool,
    opacity: f64,
    blend: Blend,
    link: Link,
    factor: f64,
    src: Source,
    /// 起動したばかりで、最初のフレームを待っているクリップ(来るまで前の絵を出し続ける)
    pending: Option<Clip>,
    has_frame: bool,
    gpu: Option<LayerGpu>,
}

impl Layer {
    fn manual(id: &str, name: &str, link: Link, src: Source) -> Layer {
        Layer { id: id.into(), name: name.into(), auto: false, opacity: 1.0, blend: Blend::Normal, link, factor: 1.0, src, pending: None, has_frame: false, gpu: None }
    }
}

// ------------------------------------------------------------------ アプリ

struct App {
    cfg: LiveCfg,
    player: Player,
    recs: Vec<Rec>,
    rx: Receiver<Msg>,
    song_ids: HashMap<String, i64>,
    song_names: HashMap<i64, String>,
    layers: Vec<Layer>,
    comp: Option<Comp>,
    w: u32,
    h: u32,
    ov: Vec<u8>,
    mods: ModifiersState,
    nudge_ms: f64,
    wall0: Instant,
    last_line: Option<Instant>,
    last_level: Option<f64>,
    last_cands: Vec<Cand>,
    lines: u64,
    bad: u64,
    eof: bool,
    stale: bool,
    alpha: f64,
    last_now: f64,
    msg: String,
    esc_at: Option<Instant>,
    err: Option<String>,
    frames: u64,
    proc_ms_max: f64,
    proc_ms_sum: f64,
    /// 描画したフレームの内訳:MV / 汎用素材 / 混ざっている / 黒(汎用素材の絵もない)
    n_mv: u64,
    n_gen: u64,
    n_mix: u64,
    n_black: u64,
    // 008
    control: Option<Control>,
    preview: Option<Preview>,
    monitors: Vec<MonitorHandle>,
    last_state: Option<Instant>,
    last_preview: Option<Instant>,
    fps: f64,
    last_frame_at: Option<Instant>,
    /// ロックした時刻(曲が変わったとき)、最後に位置を直した時刻
    lock_at: Option<f64>,
    refined_at: Option<f64>,
    confirm_mode: bool,
    /// 確認待ちモードで確定した曲
    approved: Option<i64>,
    clip_gen: u64,
    quit: bool,
    // 011
    perf: Perf,
    mv_stall: StallMark,
    focused: bool,
    refresh_checked: Option<Instant>,
    // 012
    tempo: Tempo,
    test_tempo: Option<TestTempo>,
    /// 照合の行で本物の tempo を最後に受け取った時刻
    real_tempo_at: Option<f64>,
    /// 出力の拍の位置(遅延補正をかけたもの。戻らない)
    out_beat: f64,
    /// 切り替えが拍の頭から何 ms ずれたか(フレームの時刻 − 拍の頭の時刻):直近 10 秒と全部
    sw_recent: std::collections::VecDeque<(Instant, f64)>,
    sw_all: Vec<f64>,
    sw_logged: u32,
}

/// いまの MV の再生速度(実時間 1 秒あたりの MV の秒)。わからなければ 1
fn out_speed(p: &Player, now: f64) -> f64 {
    p.sync.mapping.map(|m| m.speed(now)).filter(|s| s.is_finite() && *s > 0.05).unwrap_or(1.0)
}

fn ascii(s: &str, n: usize) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_control() { c } else { '?' }).take(n).collect()
}

fn path_str(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

impl App {
    fn ingest(&mut self, now: f64) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Line(l) => {
                    self.lines += 1;
                    self.last_line = Some(Instant::now());
                    self.last_level = l.level_db.filter(|v| v.is_finite());
                    if let Some(tv) = l.tempo.as_ref().filter(|v| v.is_object() && !self.cfg.test_bpm_force) {
                        let g = |k: &str| tv.get(k).and_then(|x| x.as_f64());
                        if let (Some(bpm), Some(be)) = (g("bpm"), g("beat_epoch")) {
                            self.real_tempo_at = Some(now);
                            self.tempo.reading(Reading { bpm, beat_epoch: be, conf: g("conf").unwrap_or(1.0), at: now }, now);
                        }
                    }
                    let mut cands = Vec::new();
                    for c in l.cands {
                        let key = song_key(&c.song, &c.file);
                        let next = self.song_ids.len() as i64;
                        let id = *self.song_ids.entry(key).or_insert(next);
                        if id == next {
                            let path = PathBuf::from(&c.file);
                            let name = match &c.song {
                                serde_json::Value::String(s) if !s.is_empty() => s.clone(),
                                _ => path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                            };
                            self.song_names.insert(id, name);
                            self.player.add_song(id, path);
                        }
                        cands.push(Cand { song: id, pos: c.pos, speed: c.speed, conf: c.conf });
                    }
                    self.last_cands = cands.clone();
                    // 時刻が戻る・未来の行は、届いた時刻に寄せる(先の時刻のまま貯めると読まれないため)
                    let last = self.recs.last().map(|r| r.t).unwrap_or(f64::MIN);
                    let t = l.epoch.min(now).max(last);
                    let follow = follows(l.follow, &self.song_ids);
                    self.recs.push(Rec { t, cands, follow });
                }
                Msg::Bad(e) => {
                    self.bad += 1;
                    eprintln!("壊れた行を読み飛ばした: {e}");
                }
                Msg::Eof => {
                    self.eof = true;
                    eprintln!("入力が終わった(汎用素材を出し続ける)");
                }
            }
        }
        // 長時間動かしても貯まり過ぎないように(Sync は読んだ位置しか見ないので、先頭を捨てるときは位置ごと詰める)
        if self.recs.len() > 200_000 {
            let cut = 100_000;
            self.player.sync.shift_recs(cut);
            self.recs.drain(..cut);
        }
    }

    fn set_fullscreen(&mut self, display: Option<usize>, fullscreen: bool) {
        let Some(c) = &self.comp else { return };
        let mon = match display {
            Some(i) => match self.monitors.get(i) {
                Some(m) => Some(m.clone()),
                None => {
                    self.error(format!("ディスプレイ {i} がない"));
                    return;
                }
            },
            None => c.window.current_monitor(),
        };
        if fullscreen {
            screen::enter(&c.window, mon);
            c.window.set_cursor_visible(false);
        } else {
            screen::leave(&c.window);
            if let Some(m) = mon {
                screen::place(&c.window, &m, 40);
            }
            c.window.set_cursor_visible(true);
        }
    }

    fn key(&mut self, el: &ActiveEventLoop, k: &Key) {
        let step = if self.mods.shift_key() { 100.0 } else { 10.0 };
        let now = epoch_now();
        if !matches!(k, Key::Named(NamedKey::Escape)) {
            self.esc_at = None;
        }
        match k {
            Key::Named(NamedKey::ArrowLeft) => self.nudge_ms -= step,
            Key::Named(NamedKey::ArrowRight) => self.nudge_ms += step,
            Key::Named(NamedKey::ArrowUp) => self.cfg.latency_ms += step,
            Key::Named(NamedKey::ArrowDown) => self.cfg.latency_ms -= step,
            Key::Named(NamedKey::Escape) => {
                if self.esc_at.map(|t| t.elapsed().as_secs_f64() < 2.0).unwrap_or(false) {
                    el.exit();
                } else {
                    self.esc_at = Some(Instant::now());
                    self.msg = "press Esc again within 2 s to quit".into();
                }
            }
            Key::Named(NamedKey::Backspace) | Key::Named(NamedKey::Delete) => self.drop_mv(now),
            Key::Character(c) => match c.as_str() {
                "d" | "D" => self.drop_mv(now),
                "r" | "R" => {
                    self.player.sync.request_relock();
                    self.msg = "relock requested".into();
                }
                "0" => self.nudge_ms = 0.0,
                "t" | "T" => {
                    self.tempo.tap(now, now);
                }
                "1" => self.player.sync.set_interval(None, now),
                "2" => self.player.sync.set_interval(Some(15.0), now),
                "3" => self.player.sync.set_interval(Some(30.0), now),
                "h" | "H" | "s" | "S" => self.cfg.show_status = !self.cfg.show_status,
                "f" | "F" => {
                    if let Some(g) = &self.comp {
                        let fs = !screen::is_full(&g.window);
                        self.set_fullscreen(None, fs);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn drop_mv(&mut self, now: f64) {
        if let Some(l) = &self.player.sync.locked {
            self.msg = format!("dropped MV {}", ascii(self.song_names.get(&l.song).map(|s| s.as_str()).unwrap_or(""), 40));
        }
        self.player.release(now, true);
    }

    fn error(&mut self, m: String) {
        eprintln!("制御: {m}");
        if let Some(c) = &self.control {
            c.send(json!({"type": "error", "message": m}).to_string());
        }
    }

    fn layer_idx(&self, id: &str) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    /// UI からのコマンド
    fn command(&mut self, v: Value, now: f64) {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64());
        let cmd = s("cmd").unwrap_or_default();
        // レイヤーを指すコマンドは先に探す
        let li = s("layer").and_then(|id| self.layer_idx(&id));
        let need_layer = |me: &mut App| -> Option<usize> {
            if li.is_none() {
                me.error(format!("{cmd}: レイヤーがない: {}", s("layer").unwrap_or_default()));
            }
            li
        };
        match cmd.as_str() {
            "nudge" => {
                if v.get("reset").and_then(|x| x.as_bool()).unwrap_or(false) {
                    self.nudge_ms = 0.0;
                } else if let Some(ms) = f("ms") {
                    self.nudge_ms += ms;
                }
            }
            "set_latency" => {
                if let Some(ms) = f("ms") {
                    self.cfg.latency_ms = ms;
                }
            }
            "release" => self.drop_mv(now),
            "relock" => {
                self.player.sync.request_relock();
                self.msg = "relock requested".into();
            }
            "set_reanalysis" => {
                if let Some(sec) = f("sec") {
                    self.player.sync.set_interval(if sec > 0.0 { Some(sec) } else { None }, now);
                }
            }
            "set_output" => {
                let d = v.get("display").and_then(|x| x.as_u64()).map(|x| x as usize);
                let fs = v.get("fullscreen").and_then(|x| x.as_bool()).unwrap_or(true);
                self.set_fullscreen(d, fs);
            }
            "quit" => self.quit = true,
            "set_opacity" => {
                if let (Some(i), Some(x)) = (need_layer(self), f("value")) {
                    self.layers[i].opacity = x.clamp(0.0, 1.0);
                }
            }
            "trigger_clip" => {
                let Some(i) = need_layer(self) else { return };
                if self.layers[i].auto {
                    return self.error("trigger_clip: auto レイヤーには起動できない".into());
                }
                let Some(file) = s("file") else { return self.error("trigger_clip: file がない".into()) };
                let looping = v.get("loop").and_then(|x| x.as_bool()).unwrap_or(true);
                let speed = f("speed").unwrap_or(1.0);
                let path = PathBuf::from(&file);
                if !path.is_file() {
                    return self.error(format!("trigger_clip: ファイルがない: {file}"));
                }
                self.clip_gen += 10_000;
                let mut c = Clip::new(path, looping, speed, self.w, self.h, self.clip_gen);
                // 隠れていても最初のフレームまでは用意する(押した瞬間に出せるように)
                match c.spawn(0.0) {
                    Ok(d) => c.dec = Some(d),
                    Err(e) => return self.error(format!("trigger_clip: {e}")),
                }
                self.layers[i].pending = Some(c);
            }
            "stop_layer" => {
                let Some(i) = need_layer(self) else { return };
                if self.layers[i].auto {
                    return self.error("stop_layer: auto は空にできない(release を使う)".into());
                }
                let l = &mut self.layers[i];
                l.src = Source::Empty;
                l.pending = None;
                l.has_frame = false;
            }
            "set_link" => {
                let Some(i) = need_layer(self) else { return };
                let link = match s("link").as_deref() {
                    Some("always") => Link::Always,
                    Some("when_no_match") => Link::WhenNoMatch,
                    o => return self.error(format!("set_link: 知らない値: {o:?}")),
                };
                if !self.layers[i].auto {
                    self.layers[i].link = link;
                }
            }
            "add_layer" => {
                let Some(id) = s("id").filter(|x| !x.is_empty()) else { return self.error("add_layer: id がない".into()) };
                if self.layer_idx(&id).is_some() {
                    return self.error(format!("add_layer: 同じ id がある: {id}"));
                }
                if self.layers.len() >= 16 {
                    return self.error("add_layer: レイヤーは 16 枚まで".into());
                }
                let name = s("name").unwrap_or_else(|| id.clone());
                let idx = v.get("index").and_then(|x| x.as_u64()).map(|x| x as usize).unwrap_or(self.layers.len()).min(self.layers.len());
                self.layers.insert(idx, Layer::manual(&id, &name, Link::Always, Source::Empty));
            }
            "remove_layer" => {
                let Some(i) = need_layer(self) else { return };
                if self.layers[i].auto {
                    return self.error("remove_layer: auto は消せない".into());
                }
                self.layers.remove(i);
            }
            "move_layer" => {
                let Some(i) = need_layer(self) else { return };
                let Some(to) = v.get("index").and_then(|x| x.as_u64()) else { return };
                let l = self.layers.remove(i);
                let to = (to as usize).min(self.layers.len());
                self.layers.insert(to, l);
            }
            "set_blend" => {
                let Some(i) = need_layer(self) else { return };
                match s("mode").as_deref().and_then(Blend::parse) {
                    Some(b) => self.layers[i].blend = b,
                    None => self.error(format!("set_blend: 知らないモード: {:?}", s("mode"))),
                }
            }
            "set_mode" => match s("mode").as_deref() {
                Some("auto") => self.confirm_mode = false,
                Some("confirm") => {
                    self.confirm_mode = true;
                    // いま出ている曲はそのまま(確定済みとする)
                    self.approved = self.player.sync.locked.as_ref().map(|l| l.song);
                }
                o => self.error(format!("set_mode: 知らない値: {o:?}")),
            },
            "confirm" => {
                if let Some(l) = &self.player.sync.locked {
                    self.approved = Some(l.song);
                }
            }
            "reject" => {
                if self.pending_song().is_some() {
                    self.player.release(now, true);
                }
            }
            // 012:マスターテンポ。時刻は制御の読み取りのスレッドで受け取った時刻(_recv_epoch。なければいま)
            "tap" => {
                let t = f("_recv_epoch").unwrap_or(now);
                self.tempo.tap(t, now);
            }
            "bpm_adjust" => match f("delta") {
                Some(d) => self.tempo.adjust(now, d),
                None => self.error("bpm_adjust: delta がない".into()),
            },
            "set_bpm" => match f("bpm").filter(|b| b.is_finite() && *b > 0.0) {
                Some(b) => self.tempo.set_bpm(now, b),
                None => self.error("set_bpm: bpm がない".into()),
            },
            "tempo_scale" => match f("factor").filter(|x| x.is_finite() && *x > 0.0) {
                Some(x) => self.tempo.scale_by(now, x),
                None => self.error("tempo_scale: factor がない".into()),
            },
            "beat_resync" => {
                // 拍の頭は「聞こえた音」の時刻。出力の拍は遅延補正をかけた時刻で数えるので、ここではかけない
                let t = f("_recv_epoch").unwrap_or(now);
                self.tempo.resync(t, now);
            }
            "tempo_auto" => self.tempo.auto(now),
            "set_sequence" => {
                let Some(i) = need_layer(self) else { return };
                if self.layers[i].auto {
                    return self.error("set_sequence: auto レイヤーには使えない".into());
                }
                let step = v.get("step_beats").and_then(|x| x.as_u64()).unwrap_or(1).clamp(1, 64) as u32;
                let mut want: Vec<(PathBuf, bool, f64)> = Vec::new();
                for it in v.get("items").and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
                    let Some(file) = it.get("file").and_then(|x| x.as_str()) else {
                        self.error("set_sequence: file のない item を飛ばした".into());
                        continue;
                    };
                    let path = PathBuf::from(file);
                    // ないファイルも並びには残す(index が UI の並びとずれないように)。切り替えでは飛ばす
                    if !path.is_file() {
                        self.error(format!("set_sequence: ファイルがない(飛ばす): {file}"));
                    }
                    let looping = it.get("loop").and_then(|x| x.as_bool()).unwrap_or(true);
                    let speed = it.get("speed").and_then(|x| x.as_f64()).unwrap_or(1.0);
                    want.push((path, looping, speed));
                }
                self.set_sequence(i, want, step);
            }
            "" => self.error("cmd がない".into()),
            o => eprintln!("制御: 知らないコマンドを無視した: {o}"),
        }
    }

    /// 012:レイヤー i を拍ごとの切り替えにする。前の中身(切り替え・クリップ)で同じもの(ファイル・ループ・速度)は、
    /// 再生をやり直さずに使い回す
    fn set_sequence(&mut self, i: usize, want: Vec<(PathBuf, bool, f64)>, step: u32) {
        let (w, h) = (self.w, self.h);
        let (old, had_frame) = {
            let l = &mut self.layers[i];
            l.pending = None;
            (std::mem::replace(&mut l.src, Source::Empty), l.has_frame)
        };
        // 前の中身を使い回しの候補に。いまテクスチャに入っている絵がどれかも覚える
        let mut pool: Vec<(Clip, bool)> = Vec::new();
        let mut old_index = 0;
        let mut shown_before: Option<String> = None;
        match old {
            Source::Seq(sq) => {
                old_index = sq.index;
                shown_before = sq.shown.map(|j| sq.items[j].name());
                for (j, c) in sq.items.into_iter().enumerate() {
                    pool.push((c, sq.shown == Some(j)));
                }
            }
            Source::Clip(c) => {
                shown_before = Some(c.name());
                pool.push((c, had_frame))
            }
            _ => {}
        }
        if want.is_empty() {
            self.layers[i].has_frame = false;
            return;
        }
        let mut items: Vec<Clip> = Vec::new();
        let mut shown = None;
        let mut reused = 0usize;
        let mut errs = Vec::new();
        for (path, looping, speed) in want {
            let sp = if speed.is_finite() { speed.clamp(0.05, 8.0) } else { 1.0 };
            let hit = pool.iter().position(|(c, _)| c.file == path && c.looping == looping && (c.speed - sp).abs() < 1e-9 && !c.failed);
            let c = match hit {
                Some(k) => {
                    let (mut c, was_shown) = pool.remove(k);
                    reused += 1;
                    if was_shown {
                        shown = Some(items.len());
                    }
                    c.keep_last = true;
                    c
                }
                None => {
                    self.clip_gen += 10_000;
                    let mut c = Clip::new(path, looping, sp, w, h, self.clip_gen);
                    c.keep_last = true;
                    // すぐ起動しておく(切り替えの瞬間に読み込みで待たせない)
                    match c.spawn(0.0) {
                        Ok(d) => c.dec = Some(d),
                        Err(e) => {
                            errs.push(format!("set_sequence: {e}"));
                            c.failed = true;
                        }
                    }
                    c
                }
            };
            items.push(c);
        }
        let n = items.len();
        // いま出している絵が残っていれば、それを出し続ける(次の区切りで次へ)。なければ前の番号の位置から
        let index = shown.unwrap_or(old_index.min(n - 1));
        let mut sq = Seq { items, index, step, boundary: None, shown };
        if sq.items[sq.index].failed {
            sq.index = sq.next_ok(sq.index);
        }
        eprintln!(
            "set_sequence {}: {} 個(使い回し {}・新しく起動 {})、{} 拍ごと、いまの絵 {:?} → index {}",
            self.layers[i].id, n, reused, n - reused, step, shown_before, sq.index
        );
        // shown が None なら、テクスチャの絵は前の中身のまま(新しい絵が来るまで)
        self.layers[i].src = Source::Seq(sq);
        for e in errs {
            self.error(e);
        }
    }

    /// 確認待ちの曲(確認待ちモードでロックしたが、まだ確定していない)
    fn pending_song(&self) -> Option<i64> {
        if !self.confirm_mode {
            return None;
        }
        let s = self.player.sync.locked.as_ref()?.song;
        if self.approved == Some(s) {
            None
        } else {
            Some(s)
        }
    }

    fn frame(&mut self, el: &ActiveEventLoop) {
        if let Some(x) = self.cfg.exit_after {
            if self.wall0.elapsed().as_secs_f64() >= x {
                el.exit();
                return;
            }
        }
        let t_start = Instant::now();
        if let Some(t) = self.last_frame_at {
            let dt = t.elapsed().as_secs_f64();
            if dt > 0.0 {
                self.fps = if self.fps <= 0.0 { 1.0 / dt } else { 0.95 * self.fps + 0.05 / dt };
            }
        }
        self.last_frame_at = Some(t_start);
        let now = epoch_now();
        let dt = (now - self.last_now).clamp(0.0, 0.2);
        self.last_now = now;
        self.ingest(now);

        // UI からのコマンド
        let cmds: Vec<Value> = match &self.control {
            Some(c) => c.rx.try_iter().collect(),
            None => Vec::new(),
        };
        for v in cmds {
            self.command(v, now);
        }
        if self.quit {
            el.exit();
            return;
        }

        // 012:マスターテンポ。--test-bpm は本物の tempo が 2 秒来ないときだけ
        if let Some(tt) = &mut self.test_tempo {
            if self.real_tempo_at.is_none_or(|t| now - t > 2.0) {
                if let Some(r) = tt.poll(now) {
                    self.tempo.reading(r, now);
                }
            }
        }
        self.tempo.tick(now, dt);
        let lat = self.cfg.latency_ms / 1000.0;
        self.out_beat = self.out_beat.max(self.tempo.beat_at(now + lat));
        // 切り替えは、拍の頭に一番近い出力のフレームで:このフレームの時刻から半フレーム先までに拍の頭が来ていれば、いま切り替える
        let half = 0.5 / if self.perf.refresh_hz > 1.0 { self.perf.refresh_hz } else { 60.0 };
        let beat_eval = self.tempo.beat_at(now + lat + half).max(self.out_beat);

        // 照合が止まった:汎用素材に戻す
        let age = self.last_line.map(|t| t.elapsed().as_secs_f64()).unwrap_or(f64::INFINITY);
        let stale = age > self.cfg.stale_sec;
        if stale && !self.stale {
            eprintln!("照合の入力が {:.0} 秒来ない。汎用素材に戻す", self.cfg.stale_sec);
            self.player.release(now, false);
        }
        self.stale = stale;

        let offset = (self.cfg.latency_ms + self.nudge_ms) / 1000.0;
        let out = self.player.tick(now, offset, &self.recs);
        for e in std::mem::take(&mut self.player.fresh) {
            match e {
                Event::Lock { song, kind, .. } => {
                    if kind != LockKind::Reposition {
                        self.lock_at = Some(now);
                        self.refined_at = None;
                        if self.approved != Some(song) && !self.confirm_mode {
                            self.approved = None;
                        }
                    } else {
                        self.refined_at = Some(now);
                    }
                }
                Event::Corrected(_) => self.refined_at = Some(now),
                _ => {}
            }
        }
        if out.failed {
            if let Some(l) = &self.player.sync.locked {
                let name = self.song_names.get(&l.song).cloned().unwrap_or_default();
                self.msg = format!("MV failed: {}", ascii(&name, 50));
                eprintln!("MV を出せない(ファイルがない・読めない): {name}。別の曲が当たるまで汎用素材");
                self.error(format!("MV を出せない: {name}"));
            }
            self.player.release(now, true);
        }
        let comp = self.comp.as_ref().unwrap();
        let shown = self.player.shown().is_some();
        let auto_i = self.layers.iter().position(|l| l.auto).unwrap();
        if self.layers[auto_i].gpu.is_none() {
            self.layers[auto_i].gpu = Some(comp.new_layer());
        }
        if out.changed {
            if let (Some((f, _)), Some(g)) = (self.player.shown(), &self.layers[auto_i].gpu) {
                comp.upload_layer(g, &f.data);
            }
        }
        // MV の混ぜ具合:絵があって、尺が終わっていないときだけ。確認待ちの間は出さない。急に変えない
        let pending = self.pending_song();
        let target = if shown && !out.past_end && !out.failed && pending.is_none() { out.fade } else { 0.0 };
        let rate = dt / self.player.cfg.fade_sec.max(0.05);
        self.alpha = if target > self.alpha { (self.alpha + rate).min(target) } else { (self.alpha - rate).max(target) };
        self.layers[auto_i].factor = self.alpha;
        self.layers[auto_i].has_frame = shown;
        // MV のデコードが間に合わず、同じ絵を出している(見えているときだけ数える)
        let mv_visible = shown && self.alpha * self.layers[auto_i].opacity > 0.001;
        let fd_wall = self.player.fd / out_speed(&self.player, now);
        if self.mv_stall.check(mv_visible && out.late, now, fd_wall) {
            self.perf.stall();
        }

        // 手動レイヤー
        let mv_full = self.alpha >= 0.999;
        let (w, h) = (self.w, self.h);
        let mut errs: Vec<String> = Vec::new();
        let mut stalls = 0u32;
        let mut switched: Option<i64> = None;
        for l in self.layers.iter_mut().filter(|l| !l.auto) {
            // 連動:MV が出きったら隠す(フェードで)。MV が下がり始めたらすぐ戻す(最後の絵から)
            match l.link {
                Link::Always => l.factor = 1.0,
                Link::WhenNoMatch => {
                    l.factor = if mv_full { (l.factor - rate).max(0.0) } else { 1.0 };
                }
            }
            if l.gpu.is_none() {
                l.gpu = Some(comp.new_layer());
            }
            let g = l.gpu.as_ref().unwrap();
            let up = |d: &[u8]| comp.upload_layer(g, d);
            // 起動したクリップ:最初のフレームが来たら差し替える
            if let Some(p) = &mut l.pending {
                let mut got = false;
                p.tick(now, &mut |d: &[u8]| {
                    up(d);
                    got = true;
                });
                if got {
                    l.src = Source::Clip(l.pending.take().unwrap());
                    l.has_frame = true;
                } else if p.failed {
                    errs.push(format!("クリップを起動できない: {}", p.file.display()));
                    l.pending = None;
                }
                if got {
                    continue;
                }
            }
            let visible = l.opacity * l.factor > 0.001;
            match &mut l.src {
                Source::Empty => {}
                Source::Clip(c) => {
                    if visible {
                        let mut got = false;
                        if c.tick(now, &mut |d: &[u8]| {
                            up(d);
                            got = true;
                        }) {
                            stalls += 1;
                        }
                        l.has_frame |= got;
                    } else {
                        c.pause();
                    }
                    // ループしないクリップが終わった・再生できなくなった:レイヤーを空にする
                    if c.ended || c.failed {
                        l.src = Source::Empty;
                        l.has_frame = false;
                    }
                }
                Source::Folder(fo) => {
                    if visible {
                        let mut got = false;
                        if fo.tick(now, w, h, &mut |d: &[u8]| {
                            up(d);
                            got = true;
                        }) {
                            stalls += 1;
                        }
                        l.has_frame |= got;
                    } else {
                        fo.pause();
                    }
                }
                Source::Seq(sq) => {
                    // 拍は隠れている間も数える(戻ったときは、そのときの拍のスロットを出す)
                    if let Some(b) = sq.advance(beat_eval) {
                        switched = Some(b);
                    }
                    if visible {
                        // すべての item を流し続ける。見せるものだけテクスチャに載せる。デコード待ちは見せているものだけ数える
                        let cur = sq.index;
                        for (j, c) in sq.items.iter_mut().enumerate() {
                            if j == cur {
                                let mut got = false;
                                if c.tick(now, &mut |d: &[u8]| {
                                    up(d);
                                    got = true;
                                }) {
                                    stalls += 1;
                                }
                                if got {
                                    sq.shown = Some(j);
                                    l.has_frame = true;
                                }
                            } else {
                                c.tick(now, &mut |_: &[u8]| {});
                            }
                        }
                        // 切り替えた先の絵(裏で流していたものの最新)を載せる
                        if sq.shown != Some(cur) {
                            if let Some(d) = &sq.items[cur].last {
                                up(d);
                                sq.shown = Some(cur);
                                l.has_frame = true;
                            }
                        }
                    } else {
                        for c in &mut sq.items {
                            c.pause();
                        }
                    }
                }
            }
        }
        // 切り替えが拍の頭から何 ms ずれたか(このフレームの時刻 − 拍の頭の時刻)
        if let Some(b) = switched {
            let tb = self.tempo.time_of(b as f64) - lat;
            let ms = (now - tb) * 1000.0;
            let at = Instant::now();
            self.sw_recent.push_back((at, ms));
            while self.sw_recent.front().is_some_and(|(t, _)| at.duration_since(*t).as_secs_f64() > 10.0) {
                self.sw_recent.pop_front();
            }
            self.sw_all.push(ms);
            if self.sw_logged < 8 {
                self.sw_logged += 1;
                eprintln!("切り替え: 拍 {b}(bpm {:.2})、拍の頭から {ms:+.2} ms", self.tempo.bpm);
            }
        }

        for e in errs {
            self.error(e);
        }
        for _ in 0..stalls {
            self.perf.stall();
        }

        // 文字
        let mut lines: Vec<String> = Vec::new();
        if self.cfg.show_status {
            let state = match &self.player.sync.locked {
                Some(l) => format!(
                    "{} {}",
                    if pending.is_some() { "PENDING" } else { "LOCK" },
                    ascii(self.song_names.get(&l.song).map(|s| s.as_str()).unwrap_or(""), 48)
                ),
                None => "GENERIC".into(),
            };
            let m = self.player.sync.mapping;
            lines.push(format!(
                "{state}  mix {:.2}  input {}",
                self.alpha,
                if self.eof {
                    "ENDED".to_string()
                } else if stale {
                    format!("STOPPED ({:.0}s)", age.min(9999.0))
                } else {
                    format!("ok {:.1}s ago", age)
                }
            ));
            lines.push(format!(
                "MV pos {}  rate {}  lines {} bad {}",
                out.target.map(|p| format!("{p:.3}s")).unwrap_or("-".into()),
                m.map(|m| format!("{:.5}", m.speed(now))).unwrap_or("-".into()),
                self.lines,
                self.bad
            ));
            let iv = match self.player.sync.p.interval {
                None => "off".to_string(),
                Some(s) => format!("{s:.0}s"),
            };
            let ob = self.out_beat;
            lines.push(format!(
                "nudge {:+.0}ms  latency {:+.0}ms  reanalysis {iv}  tempo {:.2} {} x{} beat {} {}",
                self.nudge_ms,
                self.cfg.latency_ms,
                self.tempo.bpm,
                self.tempo.source(now).name(),
                self.tempo.scale,
                ob.floor(),
                if ob - ob.floor() < 0.15 { "*" } else { " " }
            ));
            let ctl = match &self.control {
                Some(c) => format!("control :{} {}", c.port, if c.connected() { "connected" } else { "waiting" }),
                None => "control off".into(),
            };
            let lay: Vec<String> = self
                .layers
                .iter()
                .map(|l| {
                    let f = match &l.src {
                        Source::Clip(c) => c.name(),
                        Source::Folder(fo) => fo.name(),
                        Source::Seq(sq) => format!("seq{}/{}:{}", sq.index, sq.items.len(), sq.items[sq.index].name()),
                        Source::Empty => if l.auto { "MV".into() } else { "-".into() },
                    };
                    format!("{}:{}({:.1})", ascii(&l.id, 10), ascii(&f, 16), l.opacity * l.factor)
                })
                .collect();
            lines.push(format!("{ctl}  layers {}", lay.join(" ")));
            lines.push(self.msg.clone());
            lines.push("<- -> nudge  up/down latency  D drop MV  R relock  1/2/3 reanalysis  H status  F fullscreen  Esc x2 quit".into());
        } else if stale || self.eof {
            lines.push(if self.eof { "MATCHER INPUT ENDED - generic".into() } else { "MATCHER STOPPED - generic".into() });
        } else if self.esc_at.map(|t| t.elapsed().as_secs_f64() < 2.0).unwrap_or(false) {
            lines.push(self.msg.clone());
        }
        let show_ov = !lines.is_empty();
        let comp = self.comp.as_mut().unwrap();
        if show_ov {
            draw_text(&mut self.ov, self.w, comp.ov_h, &lines);
            comp.upload_overlay(&self.ov);
        }

        // 重ねる(重ね順 = 並び。先頭が一番下)
        let mut draws = Vec::new();
        let mut gen_visible = false;

        for l in &self.layers {
            let a = l.opacity * l.factor;
            if a > 0.001 && l.has_frame {
                if let Some(g) = &l.gpu {
                    draws.push(Draw { gpu: g, alpha: a as f32, blend: l.blend });
                    if !l.auto {
                        gen_visible = true;
                    }
                }
            }
        }
        let draws_n = draws.len();
        // プレビュー:接続した側が選んだ頻度で(既定 1 秒に 10 回。0 なら取らない)
        let prev_iv = self.preview.as_ref().filter(|p| p.connected()).and_then(|p| p.interval());
        let want_prev = prev_iv.is_some_and(|iv| self.last_preview.map(|t| t.elapsed().as_secs_f64() >= iv).unwrap_or(true));
        if want_prev {
            self.last_preview = Some(Instant::now());
        }
        let proc = t_start.elapsed().as_secs_f64() * 1000.0;
        self.proc_ms_max = self.proc_ms_max.max(proc);
        self.proc_ms_sum += proc;
        let (wait_ms, presented) = comp.render(&draws, show_ov, want_prev);
        let work_ms = t_start.elapsed().as_secs_f64() * 1000.0 - wait_ms;
        if let (Some(px), Some(p)) = (comp.take_preview(), &self.preview) {
            p.publish(crate::comp::PREVIEW_W, comp.prev_h, &px);
        }
        self.frames += 1;
        if self.alpha >= 0.999 {
            self.n_mv += 1;
        } else if self.alpha <= 0.001 {
            if gen_visible {
                self.n_gen += 1;
            } else {
                self.n_black += 1;
            }
        } else {
            self.n_mix += 1;
        }

        // 計測(011)
        self.perf.frame(t_start, work_ms, wait_ms, presented);
        // 画面に出せなかった(最小化・隠れているなど)ときは垂直同期で待たないので、空回りしないようにリフレッシュの間隔だけ休む。
        // 時計と再生位置は時刻から決めているので、休んでも進み続ける
        if !presented {
            let period = if self.perf.refresh_hz > 1.0 { 1.0 / self.perf.refresh_hz } else { 1.0 / 60.0 };
            let left = period - t_start.elapsed().as_secs_f64();
            if left > 0.0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(left));
            }
        }
        if self.refresh_checked.map(|t| t.elapsed().as_secs_f64() > 2.0).unwrap_or(true) {
            self.refresh_checked = Some(Instant::now());
            if let Some(hz) = self.comp.as_ref().and_then(|c| c.window.current_monitor()).and_then(|m| m.refresh_rate_millihertz()) {
                self.perf.refresh_hz = hz as f64 / 1000.0;
            }
        }
        let minimized = self.comp.as_ref().and_then(|c| c.window.is_minimized()).unwrap_or(false);
        let sw = {
            let mut v: Vec<f64> = self.sw_recent.iter().map(|x| x.1).collect();
            if v.is_empty() {
                String::new()
            } else {
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let mx = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
                format!("・切り替え {} 回(拍の頭から 中央 {:+.2} ms・最大のずれ {:.2} ms)", v.len(), v[v.len() / 2], mx)
            }
        };
        let extra = format!(
            "・前面 {}・最小化 {}・レイヤー {} 枚(描いた {})・プレビュー {}{sw}・テンポ {:.2} {}",
            if self.focused { "はい" } else { "いいえ" },
            if minimized { "はい" } else { "いいえ" },
            self.layers.len(),
            draws_n,
            match self.preview.as_ref().filter(|p| p.connected()).and_then(|p| p.interval()) {
                Some(iv) => format!("{:.0}/秒", 1.0 / iv),
                None => "なし".into(),
            },
            self.tempo.bpm,
            self.tempo.source(now).name()
        );
        self.perf.maybe_log(&extra);

        // 状態を 1 秒に 10 回
        if self.control.is_some() && self.last_state.map(|t| t.elapsed().as_secs_f64() >= 0.1).unwrap_or(true) {
            self.last_state = Some(Instant::now());
            let mut perf = self.perf.json();
            perf["focused"] = json!(self.focused);
            perf["minimized"] = json!(minimized);
            let st = self.state_json(now, &out, age, perf).to_string();
            self.control.as_ref().unwrap().publish(st);
        }
    }

    fn state_json(&self, now: f64, out: &crate::player::TickOut, age: f64, perf: Value) -> Value {
        let sync = &self.player.sync;
        let pending = self.pending_song();
        let iv = sync.p.interval;
        let (state, song) = match &sync.locked {
            Some(l) => (if pending.is_some() { "pending" } else { "locked" }, Some(l.song)),
            None if self.alpha > 0.001 => ("releasing", None),
            None if sync.checking().is_some() => ("checking", None),
            None => ("listening", None),
        };
        let m = sync.mapping;
        let file = song.and_then(|s| self.player.song_path(s)).map(|p| path_str(p));
        let duration = song.and_then(|_| self.player.mv_duration());
        let conf = song.and_then(|s| self.last_cands.iter().find(|c| c.song == s).map(|c| c.conf));
        let next_refine = sync.locked.as_ref().and_then(|l| l.next_reanalysis).map(|t| (t - now).max(0.0));
        let mut mt = json!({
            "state": state,
            "song": song.and_then(|s| self.song_names.get(&s).cloned()),
            "file": file,
            "pos": song.and(out.target),
            "duration": duration,
            "speed": song.and(m.map(|m| m.speed(now))),
            "conf": conf,
            "locked_for": song.and(self.lock_at.map(|t| now - t)),
            "refined_ago": song.and(self.refined_at.map(|t| now - t)),
            "next_refine_in": next_refine,
            "correcting": song.is_some() && m.map(|m| m.absorbing(now)).unwrap_or(false),
            "nudge_ms": self.nudge_ms,
            "latency_ms": self.cfg.latency_ms,
            "reanalysis_sec": iv.unwrap_or(0.0),
            "mode": if self.confirm_mode { "confirm" } else { "auto" },
        });
        // 確かめている途中の曲(約束にない追加の項目。知らない項目は無視される)
        if let Some((s, n)) = sync.checking() {
            mt["checking"] = json!({"song": self.song_names.get(&s), "count": n, "need": sync.p.persist_n});
        }
        let (ow, oh, disp, fs) = match &self.comp {
            Some(c) => {
                let sz = c.window.inner_size();
                let cur = c.window.current_monitor();
                let disp = cur.and_then(|cm| self.monitors.iter().position(|m| *m == cm));
                (sz.width, sz.height, disp, screen::is_full(&c.window))
            }
            None => (0, 0, None, false),
        };
        let layers: Vec<Value> = self
            .layers
            .iter()
            .map(|l| {
                let (file, pos, dur) = if l.auto {
                    (if self.alpha > 0.001 || song.is_some() { self.player.cur_song.and_then(|s| self.player.song_path(s)).map(|p| path_str(p)) } else { None }, out.target, self.player.mv_duration())
                } else {
                    match &l.src {
                        Source::Empty => (None, None, None),
                        Source::Clip(c) => (Some(path_str(&c.file)), c.pos(), c.duration),
                        Source::Folder(fo) => match &fo.clip {
                            Some(c) => (Some(path_str(&c.file)), c.pos(), c.duration),
                            None => (fo.files.get(fo.idx).map(|p| path_str(p)), None, None),
                        },
                        Source::Seq(sq) => {
                            let c = &sq.items[sq.index];
                            (Some(path_str(&c.file)), c.pos(), c.duration)
                        }
                    }
                };
                let (pos, dur) = if file.is_some() { (pos, dur) } else { (None, None) };
                let mut v = json!({
                    "id": l.id, "kind": if l.auto { "auto" } else { "manual" }, "name": l.name,
                    "opacity": l.opacity, "blend": l.blend.name(),
                    "link": if l.auto || l.link == Link::Always { "always" } else { "when_no_match" },
                    "link_factor": l.factor, "file": file, "pos": pos, "duration": dur,
                });
                if let Source::Clip(c) = &l.src {
                    v["loop"] = json!(c.looping);
                    v["speed"] = json!(c.speed);
                }
                if let Some(p) = &l.pending {
                    v["starting"] = json!(path_str(&p.file));
                }
                // 012
                v["sequence"] = match &l.src {
                    Source::Seq(sq) => json!({
                        "files": sq.items.iter().map(|c| path_str(&c.file)).collect::<Vec<_>>(),
                        "index": sq.index,
                        "step_beats": sq.step,
                    }),
                    _ => Value::Null,
                };
                v
            })
            .collect();
        // 011:計測の項目を足す(任意の項目)
        let mut output = json!({"display": disp, "fullscreen": fs, "width": ow, "height": oh, "fps": self.fps});
        if let (Some(o), Value::Object(p)) = (output.as_object_mut(), perf) {
            o.extend(p);
        }
        // 012:マスターテンポ。拍の数と位置は出力の拍(遅延補正をかけたもの。切り替えと同じ)
        let ob = self.out_beat;
        let det = self.tempo.last.filter(|r| now - r.at <= self.tempo.hold_sec);
        let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
        let tempo = json!({
            "bpm": r3(self.tempo.bpm),
            "source": self.tempo.source(now).name(),
            "beat_count": ob.floor() as i64,
            "beat_phase": r3(ob - ob.floor()),
            "detected_bpm": det.map(|r| r3(r.bpm)),
            "detected_conf": det.map(|r| r3(r.conf)),
            "scale": self.tempo.scale,
        });
        json!({
            "type": "state",
            "time": now,
            "tempo": tempo,
            "match": mt,
            "matcher": {
                "alive": !self.eof && self.last_line.is_some() && age <= self.cfg.stale_sec,
                "ended": self.eof,
                "line_age": if age.is_finite() { Some(age) } else { None },
                "level_db": if age <= self.cfg.stale_sec { self.last_level } else { None },
            },
            "output": output,
            "layers": layers,
        })
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.comp.is_some() {
            return;
        }
        let monitors: Vec<_> = el.available_monitors().collect();
        for (i, m) in monitors.iter().enumerate() {
            let s = m.size();
            eprintln!("ディスプレイ {i}: {} {}x{}", screen::name(m), s.width, s.height);
        }
        if self.cfg.list_displays {
            el.exit();
            return;
        }
        if let Some(c) = &self.control {
            let d: Vec<Value> = monitors
                .iter()
                .enumerate()
                .map(|(i, m)| json!({"index": i, "name": screen::name(m), "width": m.size().width, "height": m.size().height}))
                .collect();
            c.set_hello(json!({"type": "hello", "protocol": 1, "displays": d}).to_string());
        }
        self.monitors = monitors.clone();
        let mut attrs = Window::default_attributes()
            .with_title("sync-playback live")
            .with_inner_size(winit::dpi::LogicalSize::new(self.w as f64 / 1.5, self.h as f64 / 1.5));
        let mut full_on = None;
        if !self.cfg.window {
            let mon = match self.cfg.display {
                Some(i) => monitors.get(i).cloned().or_else(|| {
                    eprintln!("ディスプレイ {i} がない。既定のディスプレイに出す");
                    None
                }),
                None => None,
            };
            full_on = mon.or_else(|| el.primary_monitor());
            // macOS では窓を作ったあとに screen::enter で覆う
            if !cfg!(target_os = "macos") {
                attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(full_on.clone())));
            }
        }
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.err = Some(format!("窓を作れない: {e}"));
                el.exit();
                return;
            }
        };
        if !self.cfg.window {
            if cfg!(target_os = "macos") {
                screen::enter(&window, full_on);
            }
            window.set_cursor_visible(false);
        }
        let ov_h = OV_LINES * (8 * OV_SCALE + 4) + 8;
        match Comp::new(window, self.w, self.h, ov_h, &self.cfg.gpu, self.cfg.offscreen) {
            Ok(g) => self.comp = Some(g),
            Err(e) => {
                self.err = Some(e);
                el.exit();
                return;
            }
        }
        self.wall0 = Instant::now();
        self.last_now = epoch_now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                if let Some(g) = self.comp.as_mut() {
                    g.resize(s.width, s.height);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Focused(f) => self.focused = f,
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed && !event.repeat {
                    self.key(el, &event.logical_key);
                }
            }
            WindowEvent::RedrawRequested => {
                if self.comp.is_some() {
                    self.frame(el);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(g) = &self.comp {
            g.window.request_redraw();
            // 011:最小化などで描画の合図が届かない環境でも、照合の取り込み・再生位置・state の送信を止めない
            // (この PC では最小化中も合図は届いた。届かないときだけここで回す。画面に出せなければ frame の中で休む)
            if self.last_frame_at.is_some_and(|t| t.elapsed().as_millis() > 100) {
                self.frame(el);
            }
        }
    }
}

/// 011:プロセスの優先度。出力 > プレビュー > UI のため、エンジンと ffmpeg を上げる(UI は通常のまま)。winproc.rs
fn set_priority(p: &str) {
    crate::decoder::set_child_priority(crate::winproc::class_of(p), p != "normal");
    crate::winproc::boost_self(p);
}

pub fn run(params: Params, mut pcfg: PlayerCfg, cfg: LiveCfg) -> Result<(), String> {
    pcfg.blocking = false;
    if !cfg.list_displays {
        set_priority(&cfg.priority);
    }
    let (w, h) = (pcfg.w, pcfg.h);
    let folder = Folder::new(cfg.generic_dir.as_ref());
    match &cfg.generic_dir {
        Some(d) => eprintln!("汎用素材: {} 本({})", folder.files.len(), d.display()),
        None => eprintln!("汎用素材のフォルダの指定なし(当たらないときは黒)"),
    }
    if cfg.generic_dir.is_some() && folder.files.is_empty() {
        eprintln!("汎用素材のフォルダに動画がない(当たらないときは黒)");
    }
    let control = match (cfg.control_port, cfg.list_displays) {
        (Some(p), false) => match Control::start(p) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("{e}(制御なしで続ける)");
                None
            }
        },
        _ => None,
    };
    let preview = match (cfg.preview_port, cfg.list_displays) {
        (Some(p), false) => match Preview::start(p) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("{e}(プレビューなしで続ける)");
                None
            }
        },
        _ => None,
    };
    let player = Player::with_paths(HashMap::new(), params, pcfg);
    let mut tempo = Tempo::new(epoch_now(), 120.0);
    tempo.min_conf = cfg.tempo_min_conf;
    tempo.hold_sec = cfg.tempo_hold_sec;
    tempo.log = cfg.tempo_log;
    let test_tempo = match &cfg.test_bpm {
        Some(s) => {
            let t = TestTempo::parse(s, cfg.test_bpm_jitter_ms, epoch_now())?;
            eprintln!("テンポ: 照合の行に tempo がないときは --test-bpm {s} の値を使う");
            Some(t)
        }
        None => None,
    };
    let el = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    el.set_control_flow(ControlFlow::Poll);
    let mut child = None;
    let rx = if cfg.list_displays {
        mpsc::channel().1
    } else if let Some(cmdline) = &cfg.from_cmd {
        eprintln!("照合の側を起動: {cmdline}");
        #[cfg(windows)]
        let mut c = std::process::Command::new("cmd.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.arg("/c").raw_arg(cmdline);
            // UI から起動されたとき、照合の側の黒い窓を出さない
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(not(windows))]
        let mut c = std::process::Command::new("/bin/sh");
        #[cfg(not(windows))]
        {
            use std::os::unix::process::CommandExt;
            // 終わるときに子孫ごと止められるよう、別のプロセスグループにする
            c.arg("-c").arg(cmdline).process_group(0);
        }
        match c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).spawn() {
            Ok(mut ch) => {
                let out = ch.stdout.take().unwrap();
                child = Some(ch);
                spawn_reader(Box::new(out))
            }
            Err(e) => {
                eprintln!("照合の側を起動できない: {e}(汎用素材を出し続ける)");
                mpsc::channel().1
            }
        }
    } else {
        spawn_reader(Box::new(std::io::stdin()))
    };
    let mut generic = Layer::manual("generic", "汎用素材", Link::WhenNoMatch, Source::Folder(folder));
    generic.factor = 1.0;
    let auto = Layer { id: "auto".into(), name: "自動(MV)".into(), auto: true, opacity: 1.0, blend: Blend::Normal, link: Link::Always, factor: 0.0, src: Source::Empty, pending: None, has_frame: false, gpu: None };
    let mut app = App {
        cfg,
        player,
        recs: Vec::new(),
        rx,
        song_ids: HashMap::new(),
        song_names: HashMap::new(),
        layers: vec![generic, auto],
        comp: None,
        w,
        h,
        ov: vec![0u8; (w * (OV_LINES * (8 * OV_SCALE + 4) + 8) * 4) as usize],
        mods: ModifiersState::empty(),
        nudge_ms: 0.0,
        wall0: Instant::now(),
        last_line: None,
        last_level: None,
        last_cands: Vec::new(),
        lines: 0,
        bad: 0,
        eof: false,
        stale: false,
        alpha: 0.0,
        last_now: epoch_now(),
        msg: String::new(),
        esc_at: None,
        err: None,
        frames: 0,
        proc_ms_max: 0.0,
        proc_ms_sum: 0.0,
        n_mv: 0,
        n_gen: 0,
        n_mix: 0,
        n_black: 0,
        control,
        preview,
        monitors: Vec::new(),
        last_state: None,
        last_preview: None,
        fps: 0.0,
        last_frame_at: None,
        lock_at: None,
        refined_at: None,
        confirm_mode: false,
        approved: None,
        clip_gen: 0,
        quit: false,
        perf: Perf::new(),
        mv_stall: StallMark::default(),
        focused: false,
        refresh_checked: None,
        tempo,
        test_tempo,
        real_tempo_at: None,
        out_beat: 0.0,
        sw_recent: std::collections::VecDeque::new(),
        sw_all: Vec::new(),
        sw_logged: 0,
    };
    let r = el.run_app(&mut app).map_err(|e| format!("event loop: {e}"));
    if let Some(mut c) = child {
        // シェルの子(照合の側)も止める
        #[cfg(windows)]
        let mut k = std::process::Command::new("taskkill");
        #[cfg(windows)]
        k.args(["/PID", &c.id().to_string(), "/T", "/F"]);
        #[cfg(not(windows))]
        let mut k = std::process::Command::new("/bin/kill");
        #[cfg(not(windows))]
        k.args(["-KILL", "--", &format!("-{}", c.id())]);
        k.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            k.creation_flags(0x0800_0000);
        }
        let _ = k.status();
        let _ = c.kill();
    }
    r?;
    if let Some(e) = app.err.take() {
        return Err(e);
    }
    let locks = app.player.events.iter().filter(|e| matches!(e, crate::sync::Event::Lock { .. })).count();
    println!(
        "== live のまとめ: 描画 {} フレーム、処理の平均 {:.2} ms・最大 {:.1} ms、入力 {} 行(壊れた行 {})、ロック {} 回、最後の遅延補正 {:+.0} ms・ナッジ {:+.0} ms",
        app.frames,
        app.proc_ms_sum / app.frames.max(1) as f64,
        app.proc_ms_max,
        app.lines,
        app.bad,
        locks,
        app.cfg.latency_ms,
        app.nudge_ms
    );
    println!("   フレームの内訳: MV {}、汎用素材 {}、切り替え中 {}、黒 {}", app.n_mv, app.n_gen, app.n_mix, app.n_black);
    if !app.sw_all.is_empty() {
        let mut v = app.sw_all.clone();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
        let mx = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        println!(
            "   拍ごとの切り替え {} 回: 拍の頭から 最小 {:+.2} / 中央 {:+.2} / 最大 {:+.2} ms(絶対値の最大 {:.2} ms)、最後のテンポ {:.2} BPM",
            v.len(), v[0], q(0.5), v[v.len() - 1], mx, app.tempo.bpm
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_follow() {
        let ids = HashMap::from([("a\u{0}x/a.mp4".to_string(), 0), ("a\u{0}y/a.mp4".to_string(), 2), ("7\u{0}7.mp4".to_string(), 1)]);
        let line = |follow: &str| serde_json::from_str::<Line>(&format!(r#"{{"t":1.0,"epoch":2.0,"cands":[]{follow}}}"#)).unwrap();
        // 文字列でも数でも cands と同じ曲に引く。同じ名前の曲は file で分ける。cands に出ていない曲は落とす
        let f = follows(line(r#","follow":[{"song":"a","file":"x/a.mp4","pos":4.5,"speed":1.0,"hits":7},{"song":7,"file":"7.mp4","pos":1.0,"speed":1.0,"hits":0},{"song":"a","file":"y/a.mp4","pos":2.0,"speed":1.0,"hits":5},{"song":"a","file":"z/a.mp4","pos":1.0,"speed":1.0,"hits":3}]"#).follow, &ids).unwrap();
        assert_eq!(f.iter().map(|f| (f.song, f.pos, f.hits)).collect::<Vec<_>>(), vec![(0, 4.5, 7), (1, 1.0, 0), (2, 2.0, 5)]);
        assert!(follows(line("").follow, &ids).is_none());
        assert_eq!(follows(line(r#","follow":[]"#).follow, &ids).unwrap().len(), 0);
        // 壊れた follow でも行は読め、follow のない行と同じになる
        for bad in [r#","follow":{"song":"a"}"#, r#","follow":null"#, r#","follow":[{"song":"a","file":"x/a.mp4","pos":"x","hits":1}]"#, r#","follow":[{"song":"a","pos":1.0,"hits":1}]"#] {
            assert!(follows(line(bad).follow, &ids).is_none(), "{bad}");
        }
    }
}
