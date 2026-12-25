//! 検証 003: 同期再生。照合の結果(001 の Python が出した JSONL)を時刻どおりに届いたものとして読み、
//! ADR 0001 のアンカーで MV を再生する。使い方は README.md。

mod comp;
mod control;
mod data;
mod live;
mod decoder;
mod play;
mod perf;
mod player;
mod score;
mod screen;
mod sync;
mod tempo;
mod winproc;

use player::PlayerCfg;
use std::path::PathBuf;
use sync::Params;

const USAGE: &str = "\
使い方:
  sync-playback score <作業フォルダ> <MVフォルダ> --mode A --cond clean [オプション]
  sync-playback play  <作業フォルダ> <MVフォルダ> --mode A --cond clean [オプション]
  sync-playback bench-seek <MVフォルダ> [--n 5]       (頭出しの速さ。音は出ない)
  sync-playback live [汎用素材フォルダ] [オプション]    (本番用。標準入力から照合の結果を読む。005)
  sync-playback ctl <ポート> [台本ファイル] [--for 10] [--every 1] [--preview <ポート>]
                                                     (008 の確認用:制御の口に接続して hello と state を表示し、台本のコマンドを送る。
                                                      台本は 1 行に「秒 JSON」。state は --every 秒ごとに 1 つ表示)
  sync-playback feed <作業フォルダ> <MVフォルダ> --mode A --cond clean [--inject-errors]
                                                     (results/*.jsonl を live の入力の形にして実時間で標準出力に流す)

live:
  --window              窓で出す(既定はフルスクリーン・枠なし)
  --display N           出すディスプレイの番号(起動時に一覧が出る)
  --list-displays       ディスプレイの一覧を出して終わる
  --status              状態の文字を最初から出す(既定は隠す。H キーで出し入れ)
  --stale-sec 3         照合の行がこの秒数来なければ汎用素材に戻す
  --from-cmd <コマンド> 照合の側を cmd.exe /c(Windows 以外では /bin/sh -c)で起動し、その標準出力を読む(PowerShell のパイプは使えない。README)
  --exit-after 秒       この秒数で自動的に閉じる
  --latency-ms 0        遅延補正
  --control-port N      UI との制御の口(127.0.0.1。0 なら空きを選び CONTROL_PORT=<番号> を標準エラーに書く。008)
  --preview-port N      出力プレビューの口(幅 320 の RGBA8 を 1 秒に約 10 回。接続した側が fps を書いた JSON の行を送ると頻度を変える)
  --gpu high|low|<名前の一部>  使う GPU(既定 high = 高性能な GPU。low = 省電力(内蔵 GPU)。起動時に一覧が出る。011)
  --priority above|high|normal  エンジンと ffmpeg の優先度(既定 above = CPU・GPU の優先度を通常より上にし、省電力の調整を切る。normal = 何もしない。011)
  --offscreen           合成を一度オフスクリーンに描いてから画面に出す(011 より前の描き方。比べる用)
  --test-bpm 128        照合の行に tempo がないとき、決まった BPM の解析値が届いたことにする(試し用。128,140@20 = 20 秒から 140。012)
  --test-bpm-force      照合の行の tempo を使わず、いつも --test-bpm の値を使う(計測用)
  --test-bpm-jitter 0   --test-bpm の拍の頭の時刻を ±この ms ばらつかせる(BPM も少し)
  --tempo-min-conf 0.3  これより低い確信度のテンポの解析値は使わない(012)
  --tempo-log           テンポの解析値が届くたびに、使った値と拍の頭のずれを標準エラーに書く
  --tempo-hold-sec 2    テンポの解析値がこの秒数来なければ hold(最後のテンポのまま進める)
  (計測:10 秒ごとに標準エラーへ「計測(直近10秒)」の行。state.output にも frame_ms_p95 などを足す)
  (live の既定:--theta 8 --lose-theta 5 --lose-cands-sec 3 --settle-n 5 --reanalysis-n 5 --interval 15 --absorb-sec 2)

共通:
  --method ABC          照合の方式(results/<mode>__<cond>__<method>.jsonl)
  --theta 8             確信度のしきい値
  --persist-sec 1.5     持続条件(結果 0.5 秒ごと → 3 時点)
  --settle-sec 5        ロックから速度を更新し続ける時間
  --lose-sec 6          照合の行に follow が来ているロックで、支え(hits が --lose-hits 以上)が途絶えて黒に戻すまで(ADR 0006)
  --lose-zero-sec 3     follow が来ているロックで、hits が 1 以上のものが途絶えて黒に戻すまで
  --lose-hits 2         支えとみなす hits
  --lose-hold-sec 4     別の曲が第 1 候補に出ている間、外すのを待つ最大の秒数(0 = 待たない)
  --lose-hold-theta 6   その第 1 候補の確信度
  --lose-cands-sec 2    follow が一度も来ていないロックで、支持が途絶えて黒に戻すまで
  --lose-theta θ        候補で支持とみなす確信度(既定は --theta と同じ)
  --absorb-sec 1.0      補正の差を吸収する時間(0 = 飛ばす)
  --absorb-max-ms 300   吸収する差の上限(越えたら飛ばす)
  --reanalysis-n 1      再解析に使う結果の数(1 = その時点の結果。N = 直近 N 個の中央値)
  --settle-n 1          ロック直後の速度更新に使う結果の数(1 = その時点の第 1 候補。N = 直近 N 個の中央値)
  --fade-sec 0.5        フェードイン・アウト
  --size 1280x720       デコードする絵の大きさ
  --queue 12            デコーダーの先読み枚数
score:
  --intervals off,15,30 再解析の間隔(並べて全部走らせる)
  --fast                時刻を決め打ちし、デコードを待つ(位置の採点だけ。処理時間は参考にならない)
  --out-fps 60          出力のフレームレート
  --tag 名前            出力ファイル名に付ける
  --dump                ティックごとの CSV も書く
play:
  --mute                音のデバイスを開かない(音は出ない。壁時計で進む)
  --gain-db -20         音量(dB)。既定は -20 dB。0 より大きくはできない
  --start 秒            テスト音声のこの時刻から始める
  --exit-after 秒       この秒数で自動的に閉じる
  --interval off|15|30  再解析の間隔(キー 1/2/3 でも変えられる)
  --latency-ms 0        遅延補正(映像を何 ms 前倒しするか)
  --fullscreen
";

struct Args {
    pos: Vec<String>,
    kv: Vec<(String, Option<String>)>,
}

const FLAGS: [&str; 13] = ["--fast", "--dump", "--mute", "--fullscreen", "--help", "--window", "--list-displays", "--status", "--inject-errors", "--version", "--offscreen", "--test-bpm-force", "--tempo-log"];

impl Args {
    fn parse(v: Vec<String>) -> Args {
        let mut pos = Vec::new();
        let mut kv = Vec::new();
        let mut i = 0;
        while i < v.len() {
            let a = &v[i];
            if a.starts_with("--") {
                if FLAGS.contains(&a.as_str()) {
                    kv.push((a.clone(), None));
                } else {
                    kv.push((a.clone(), v.get(i + 1).cloned()));
                    i += 1;
                }
            } else {
                pos.push(a.clone());
            }
            i += 1;
        }
        Args { pos, kv }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.kv.iter().rev().find(|(a, _)| a == k).and_then(|(_, v)| v.as_deref())
    }
    fn has(&self, k: &str) -> bool {
        self.kv.iter().any(|(a, _)| a == k)
    }
    fn f(&self, k: &str, d: f64) -> Result<f64, String> {
        match self.get(k) {
            None => Ok(d),
            Some(s) => s.parse().map_err(|_| format!("{k} の値が数でない: {s}")),
        }
    }
    fn check(&self, known: &[&str]) -> Result<(), String> {
        for (k, _) in &self.kv {
            if !known.contains(&k.as_str()) {
                return Err(format!("知らないオプション: {k}"));
            }
        }
        Ok(())
    }
}

fn parse_iv(s: &str) -> Result<Option<f64>, String> {
    if s == "off" {
        Ok(None)
    } else {
        s.parse::<f64>().map(Some).map_err(|_| format!("再解析の間隔が読めない: {s}"))
    }
}

fn common(a: &Args) -> Result<(Params, PlayerCfg), String> {
    let chunk = 0.5;
    let p = Params {
        theta: a.f("--theta", 8.0)?,
        persist_n: ((a.f("--persist-sec", 1.5)? / chunk).round() as usize).max(1),
        settle_sec: a.f("--settle-sec", 5.0)?,
        lose_sec: a.f("--lose-sec", 6.0)?,
        lose_cands_sec: a.f("--lose-cands-sec", 2.0)?,
        lose_hits: a.f("--lose-hits", 2.0)? as u32,
        lose_zero_sec: a.f("--lose-zero-sec", 3.0)?,
        lose_hold_sec: a.f("--lose-hold-sec", 4.0)?,
        lose_hold_theta: a.f("--lose-hold-theta", 6.0)?,
        absorb_sec: a.f("--absorb-sec", 1.0)?,
        absorb_max: a.f("--absorb-max-ms", 300.0)? / 1000.0,
        lose_theta: a.f("--lose-theta", a.f("--theta", 8.0)?)?,
        reanalysis_n: (a.f("--reanalysis-n", 1.0)? as usize).max(1),
        settle_n: (a.f("--settle-n", 1.0)? as usize).max(1),
        ..Default::default()
    };
    let size = a.get("--size").unwrap_or("1280x720");
    let (w, h) = size.split_once('x').ok_or("--size は 1280x720 の形")?;
    let w: u32 = w.parse().map_err(|_| "--size")?;
    let h: u32 = h.parse().map_err(|_| "--size")?;
    let cfg = PlayerCfg {
        w,
        h,
        cap: a.f("--queue", 12.0)? as usize,
        fade_sec: a.f("--fade-sec", 0.5)?,
        back_tol: 0.25,
        ahead_tol: 1.0,
        blocking: false,
    };
    Ok((p, cfg))
}

const COMMON: [&str; 21] = [
    "--settle-n",
    "--lose-theta",
    "--lose-cands-sec", "--lose-hits", "--lose-zero-sec", "--lose-hold-sec", "--lose-hold-theta",
    "--reanalysis-n",
    "--mode", "--cond", "--method", "--theta", "--persist-sec", "--settle-sec", "--lose-sec", "--absorb-sec", "--absorb-max-ms", "--fade-sec", "--size",
    "--queue", "--help",
];

fn header(p: &Params, c: &PlayerCfg, method: &str) -> String {
    format!(
        "方式 {method}、しきい値 {}、持続 {} 時点、ロック直後の速度更新 {} 秒、外す(follow あり)支え {} 秒・hits {}・hits 1 以上 {} 秒・候補待ち {} 秒(確信度 {})、外す(follow なし){} 秒・確信度 {}、再解析に使う結果 {} 個、ロック直後に使う結果 {} 個、吸収 {} 秒・上限 {} ms、フェード {} 秒、デコード {}x{}、先読み {} 枚",
        p.theta,
        p.persist_n,
        p.settle_sec,
        p.lose_sec,
        p.lose_hits,
        p.lose_zero_sec,
        p.lose_hold_sec,
        p.lose_hold_theta,
        p.lose_cands_sec,
        p.lose_theta,
        p.reanalysis_n,
        p.settle_n,
        p.absorb_sec,
        p.absorb_max * 1000.0,
        c.fade_sec,
        c.w,
        c.h,
        c.cap
    )
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("エラー: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = Args::parse(argv);
    if a.pos.is_empty() || a.has("--help") {
        eprint!("{USAGE}");
        return Ok(());
    }
    match a.pos[0].as_str() {
        "score" | "play" => {
            let cmd = a.pos[0].clone();
            if a.pos.len() < 3 {
                return Err(format!("作業フォルダと MV フォルダを指定する\n{USAGE}"));
            }
            let work = PathBuf::from(&a.pos[1]);
            let mvdir = PathBuf::from(&a.pos[2]);
            let mode = a.get("--mode").unwrap_or("A");
            let cond = a.get("--cond").ok_or("--cond を指定する")?;
            let method = a.get("--method").unwrap_or("ABC");
            let (params, pcfg) = common(&a)?;
            let mut known = COMMON.to_vec();
            if cmd == "score" {
                known.extend(["--intervals", "--fast", "--out-fps", "--tag", "--dump"]);
            } else {
                known.extend(["--mute", "--gain-db", "--start", "--exit-after", "--interval", "--latency-ms", "--fullscreen"]);
            }
            a.check(&known)?;
            let inp = data::load(&work, &mvdir, mode, cond, method)?;
            for n in &inp.notes {
                eprintln!("注: {n}");
            }
            eprintln!("結果 {} 件({})、区間 {}", inp.recs.len(), inp.results_path.display(), inp.truth.segments.len());
            if cmd == "score" {
                let intervals = a.get("--intervals").unwrap_or("off,15,30").split(',').map(parse_iv).collect::<Result<Vec<_>, _>>()?;
                let realtime = !a.has("--fast");
                let cfg = score::ScoreCfg {
                    out_fps: a.f("--out-fps", 60.0)?,
                    realtime,
                    intervals,
                    tag: a.get("--tag").unwrap_or(if realtime { "rt" } else { "fast" }).to_string(),
                    dump: a.has("--dump"),
                };
                let mut pcfg = pcfg;
                pcfg.blocking = !realtime;
                let out_dir = work.join("sync");
                std::fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
                let h = header(&params, &pcfg, method);
                let md = score::run(&inp, params, pcfg, &cfg, &out_dir, &h)?;
                println!("{md}");
            } else {
                let mut params = params;
                params.interval = parse_iv(a.get("--interval").unwrap_or("off"))?;
                let pc = play::PlayCfg {
                    mute: a.has("--mute"),
                    gain_db: a.f("--gain-db", -20.0)?,
                    start: a.f("--start", 0.0)?,
                    exit_after: a.get("--exit-after").map(|s| s.parse::<f64>()).transpose().map_err(|_| "--exit-after")?,
                    latency_ms: a.f("--latency-ms", 0.0)?,
                    nudge_ms: 0.0,
                    fullscreen: a.has("--fullscreen"),
                };
                if pc.gain_db > 0.0 {
                    return Err("--gain-db は 0 以下にする(音を大きくしない)".into());
                }
                eprintln!("{}", header(&params, &pcfg, method));
                play::run(inp, params, pcfg, pc)?;
            }
        }
        "live" => {
            let mut known = COMMON.to_vec();
            known.extend(["--window", "--display", "--list-displays", "--status", "--stale-sec", "--exit-after", "--latency-ms", "--interval", "--from-cmd", "--control-port", "--preview-port", "--gpu", "--priority", "--offscreen"]);
            known.extend(["--test-bpm", "--tempo-log", "--test-bpm-force", "--test-bpm-jitter", "--tempo-min-conf", "--tempo-hold-sec"]);
            a.check(&known)?;
            // 003 の数値で推した設定を live の既定にする(引数で上書きできる)
            let d = |k: &str, v: f64| a.f(k, v);
            let (mut params, pcfg) = common(&a)?;
            params.lose_theta = d("--lose-theta", 5.0)?;
            params.lose_cands_sec = d("--lose-cands-sec", 3.0)?;
            params.settle_n = (d("--settle-n", 5.0)? as usize).max(1);
            params.reanalysis_n = (d("--reanalysis-n", 5.0)? as usize).max(1);
            params.absorb_sec = d("--absorb-sec", 2.0)?;
            params.interval = parse_iv(a.get("--interval").unwrap_or("15"))?;
            let cfg = live::LiveCfg {
                generic_dir: a.pos.get(1).map(PathBuf::from),
                window: a.has("--window"),
                display: a.get("--display").map(|s| s.parse::<usize>()).transpose().map_err(|_| "--display は番号")?,
                list_displays: a.has("--list-displays"),
                exit_after: a.get("--exit-after").map(|s| s.parse::<f64>()).transpose().map_err(|_| "--exit-after")?,
                latency_ms: a.f("--latency-ms", 0.0)?,
                show_status: a.has("--status"),
                stale_sec: a.f("--stale-sec", 3.0)?,
                from_cmd: a.get("--from-cmd").map(|s| s.to_string()),
                control_port: a.get("--control-port").map(|s| s.parse::<u16>()).transpose().map_err(|_| "--control-port は番号")?,
                preview_port: a.get("--preview-port").map(|s| s.parse::<u16>()).transpose().map_err(|_| "--preview-port は番号")?,
                gpu: a.get("--gpu").unwrap_or("high").to_string(),
                priority: a.get("--priority").unwrap_or("above").to_string(),
                offscreen: a.has("--offscreen"),
                test_bpm: a.get("--test-bpm").map(|s| s.to_string()),
                test_bpm_jitter_ms: a.f("--test-bpm-jitter", 0.0)?,
                test_bpm_force: a.has("--test-bpm-force"),
                tempo_log: a.has("--tempo-log"),
                tempo_min_conf: a.f("--tempo-min-conf", 0.3)?,
                tempo_hold_sec: a.f("--tempo-hold-sec", 2.0)?,
            };
            eprintln!("{}", header(&params, &pcfg, "-"));
            live::run(params, pcfg, cfg)?;
        }
        "feed" => {
            a.check(&["--mode", "--cond", "--method", "--inject-errors", "--start"])?;
            if a.pos.len() < 3 {
                return Err(format!("作業フォルダと MV フォルダを指定する\n{USAGE}"));
            }
            let inp = data::load(&PathBuf::from(&a.pos[1]), &PathBuf::from(&a.pos[2]), a.get("--mode").unwrap_or("A"), a.get("--cond").ok_or("--cond を指定する")?, a.get("--method").unwrap_or("ABC"))?;
            feed(&inp, a.has("--inject-errors"), a.f("--start", 0.0)?);
        }
        "ctl" => {
            a.check(&["--for", "--every", "--preview"])?;
            if let Some(pp) = a.get("--preview") {
                let pp: u16 = pp.parse().map_err(|_| "--preview はポート番号")?;
                std::thread::spawn(move || preview_reader(pp));
            }
            let port: u16 = a.pos.get(1).ok_or("ポートを指定する")?.parse().map_err(|_| "ポートは番号")?;
            ctl(port, a.pos.get(2).map(PathBuf::from), a.f("--for", 10.0)?, a.f("--every", 1.0)?)?;
        }
        "bench-seek" => {
            a.check(&["--n", "--size"])?;
            let dir = PathBuf::from(a.pos.get(1).ok_or("MV フォルダを指定する")?);
            let n = a.f("--n", 5.0)? as usize;
            let (_, pcfg) = common(&a)?;
            bench_seek(&dir, n, pcfg.w, pcfg.h)?;
        }
        other => return Err(format!("知らないコマンド: {other}\n{USAGE}")),
    }
    Ok(())
}

/// 頭出しの速さ: MV ごとに、曲の中のいくつかの位置から起動して最初のフレームが届くまでと、
/// その後 2 秒分のデコードに実時間で何秒かかるかを測る
fn bench_seek(dir: &std::path::Path, n: usize, w: u32, h: u32) -> Result<(), String> {
    let mut vids: Vec<_> = data::find_videos(dir)?.into_iter().collect();
    vids.sort();
    println!("| MV | 頭出しの位置 秒 | 最初のフレームまで ms | 最初のフレームの時刻 − 頭出し ms | 続く 2 秒分のデコード ms |");
    println!("|---|---|---|---|---|");
    for (name, path) in vids {
        for i in 0..n {
            let pos = 5.0 + 150.0 * i as f64 / n.max(1) as f64 + 0.37;
            let d = decoder::Decoder::spawn(&path, pos, w, h, 200, 1)?;
            let t0 = d.spawned;
            d.wait_until(|st| !st.q.is_empty(), std::time::Duration::from_secs(20));
            let first = t0.elapsed().as_secs_f64();
            let first_pts = d.with(|st| st.q.front().map(|f| f.pts)).unwrap_or(f64::NAN);
            d.wait_until(|st| st.q.back().map(|f| f.pts >= first_pts + 2.0).unwrap_or(false), std::time::Duration::from_secs(20));
            let two = t0.elapsed().as_secs_f64() - first;
            let short: String = name.chars().take(20).collect();
            println!("| {} | {:.2} | {:.0} | {:.1} | {:.0} |", short, pos, first * 1000.0, (first_pts - pos) * 1000.0, two * 1000.0);
        }
    }
    Ok(())
}

/// results/*.jsonl を live の入力の形(epoch と file つき)にして、実時間の速さで標準出力に流す。
/// --inject-errors:壊れた行(約 20 秒ごと)、存在しないファイルの曲(100〜103 秒)、6 秒の途絶(200〜206 秒)を混ぜる
fn feed(inp: &data::Inputs, inject: bool, start: f64) {
    use std::io::Write;
    let t_first = start;
    let e0 = live::epoch_now();
    let w0 = std::time::Instant::now();
    let out = std::io::stdout();
    let mut out = out.lock();
    let mut n = 0u64;
    for r in inp.recs.iter().filter(|r| r.t >= start) {
        let wait = (r.t - t_first) - w0.elapsed().as_secs_f64();
        if wait > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(wait));
        }
        n += 1;
        if inject && (200.0..206.0).contains(&r.t) {
            continue;
        }
        let epoch = e0 + (r.t - t_first);
        let mut cands: Vec<serde_json::Value> = r
            .cands
            .iter()
            .map(|c| {
                let name = inp.song_name(c.song).unwrap_or("?").to_string();
                let file = inp.mv.get(&name).map(|p| p.display().to_string()).unwrap_or_default();
                serde_json::json!({"song": name, "file": file, "pos": c.pos, "speed": c.speed, "conf": c.conf})
            })
            .collect();
        if inject && (100.0..103.5).contains(&r.t) {
            cands.insert(0, serde_json::json!({"song": "missing", "file": "C:\\nonexistent\\missing.mp4", "pos": 10.0 + (r.t - 100.0), "speed": 1.0, "conf": 99.0}));
        }
        let line = serde_json::json!({"t": r.t, "epoch": epoch, "cands": cands}).to_string();
        let ok = if inject && n % 40 == 0 {
            writeln!(out, "{{\"t\": {}, \"epoch\": broken", r.t).and_then(|_| writeln!(out, "{line}"))
        } else {
            writeln!(out, "{line}")
        };
        if ok.and_then(|_| out.flush()).is_err() {
            return; // 受け手が終わった
        }
    }
}

/// 008 の確認用の道具:制御の口に接続し、届いたものを表示し、台本(1 行に「接続からの秒 JSON」)のコマンドを送る
fn ctl(port: u16, script: Option<PathBuf>, dur: f64, every: f64) -> Result<(), String> {
    use std::io::{BufRead, Write};
    let s = std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("接続できない: {e}"))?;
    let t0 = std::time::Instant::now();
    let rd = s.try_clone().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let mut last = -1e9f64;
        let mut n = 0u64;
        for line in std::io::BufReader::new(rd).lines() {
            let Ok(line) = line else { break };
            let t = t0.elapsed().as_secs_f64();
            let is_state = line.contains("\"type\":\"state\"");
            if is_state {
                n += 1;
                if t - last < every {
                    continue;
                }
                last = t;
            }
            println!("[{t:6.2}s] {}{line}", if is_state { format!("(state #{n}) ") } else { String::new() });
        }
        println!("[{:6.2}s] 接続が切れた", t0.elapsed().as_secs_f64());
    });
    let mut cmds: Vec<(f64, String)> = Vec::new();
    if let Some(p) = script {
        let txt = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        for l in txt.lines() {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if let Some((t, j)) = l.split_once(' ') {
                cmds.push((t.parse().map_err(|_| format!("台本の時刻が読めない: {l}"))?, j.trim().to_string()));
            }
        }
    }
    let mut w = s;
    for (t, j) in cmds {
        let wait = t - t0.elapsed().as_secs_f64();
        if wait > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(wait));
        }
        println!("[{:6.2}s] 送る: {j}", t0.elapsed().as_secs_f64());
        if w.write_all(j.as_bytes()).and_then(|_| w.write_all(b"\n")).is_err() {
            break;
        }
    }
    let wait = dur - t0.elapsed().as_secs_f64();
    if wait > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(wait));
    }
    Ok(())
}

/// 出力プレビューの口から 1 枚ずつ読み、大きさと明るさの平均を 1 秒ごとに表示する
fn preview_reader(port: u16) {
    use std::io::Read;
    let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
        println!("プレビュー: 接続できない");
        return;
    };
    let t0 = std::time::Instant::now();
    let mut n = 0u64;
    let mut last = -1.0f64;
    loop {
        let mut hd = [0u8; 8];
        if s.read_exact(&mut hd).is_err() {
            break;
        }
        let w = u32::from_le_bytes(hd[0..4].try_into().unwrap());
        let h = u32::from_le_bytes(hd[4..8].try_into().unwrap());
        let mut px = vec![0u8; (w * h * 4) as usize];
        if s.read_exact(&mut px).is_err() {
            break;
        }
        n += 1;
        let t = t0.elapsed().as_secs_f64();
        if t - last >= 1.0 {
            last = t;
            let mean = px.chunks_exact(4).map(|p| (p[0] as u64 + p[1] as u64 + p[2] as u64) / 3).sum::<u64>() as f64 / (w * h).max(1) as f64;
            println!("[{t:6.2}s] プレビュー #{n}: {w}x{h} 明るさの平均 {mean:.1}");
        }
    }
    println!("プレビュー: 切れた({n} 枚)");
}
