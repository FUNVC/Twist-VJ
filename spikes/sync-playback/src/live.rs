//! 005 B:本番用。標準入力から照合の結果(JSON 1 行ずつ)を読み、MV を出す。当たらないときは汎用素材をループで流す。
//! 基準時計はシステムの時刻(UNIX 秒)。照合の側が付けた `epoch`(最後のサンプルがマイクに入った時刻)をアンカーの input_time にする。
//!
//! 最優先は「落ちない・黒画面にならない」:壊れた行は読み飛ばし、MV が出せなければ汎用素材に戻し、
//! 入力が 3 秒来なければ汎用素材に戻して状態を出す。入力が終わっても窓は閉じない。

use crate::data::{Cand, Rec};
use crate::decoder::{Decoder, Frame};
use crate::play::{draw_text, Gfx, OV_LINES, OV_SCALE};
use crate::player::{Player, PlayerCfg};
use crate::sync::Params;
use serde::Deserialize;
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
    /// 照合の側をこのコマンドラインで起動し(cmd.exe /c)、その標準出力を読む。PowerShell のパイプを使わないため
    pub from_cmd: Option<String>,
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
    cands: Vec<LineCand>,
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

// ------------------------------------------------------------------ 汎用素材

struct Generic {
    files: Vec<PathBuf>,
    idx: usize,
    dec: Option<Decoder>,
    t0: Option<f64>,
    cur: Option<Frame>,
    fails: usize,
    retry_at: f64,
    w: u32,
    h: u32,
    gen: u64,
}

impl Generic {
    fn new(dir: Option<&PathBuf>, w: u32, h: u32) -> Generic {
        let mut files: Vec<PathBuf> = dir.and_then(|d| crate::data::find_videos(d).ok()).map(|m| m.into_values().collect()).unwrap_or_default();
        files.sort();
        Generic { files, idx: 0, dec: None, t0: None, cur: None, fails: 0, retry_at: 0.0, w, h, gen: 1_000_000 }
    }

    fn name(&self) -> String {
        self.files.get(self.idx).and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "(none)".into())
    }

    /// 戻り値: 出すフレームが変わった
    fn tick(&mut self, now: f64) -> bool {
        if self.files.is_empty() {
            return false;
        }
        if self.dec.is_none() {
            if now < self.retry_at {
                return false;
            }
            self.gen += 1;
            match Decoder::spawn(&self.files[self.idx], 0.0, self.w, self.h, 8, self.gen) {
                Ok(d) => {
                    self.dec = Some(d);
                    self.t0 = None;
                }
                Err(e) => {
                    eprintln!("汎用素材: {e}");
                    self.next(now, true);
                    return false;
                }
            }
        }
        let dec = self.dec.as_ref().unwrap();
        let t0 = self.t0;
        let (taken, eof_empty, any) = dec.with(|st| {
            let t0v = match t0 {
                Some(v) => v,
                None => match st.q.front() {
                    Some(f) => now - f.pts,
                    None => return (None, st.eof, st.first_frame_at.is_some()),
                },
            };
            let pos = now - t0v;
            // pos 以前で最も新しいフレーム
            let mut j = None;
            for (i, f) in st.q.iter().enumerate() {
                if f.pts <= pos + 0.008 {
                    j = Some(i);
                } else {
                    break;
                }
            }
            (j.map(|j| (st.take_upto(j), t0v)), st.eof && st.q.is_empty(), st.first_frame_at.is_some())
        });
        let mut changed = false;
        if let Some((f, t0v)) = taken {
            self.t0 = Some(t0v);
            if let Some(old) = self.cur.replace(f) {
                dec.recycle(old.data);
            }
            self.fails = 0;
            changed = true;
        }
        if eof_empty {
            self.next(now, !any);
        }
        changed
    }

    fn next(&mut self, now: f64, failed: bool) {
        self.dec = None;
        if failed {
            self.fails += 1;
            eprintln!("汎用素材を再生できない: {}", self.name());
            if self.fails >= self.files.len() {
                // 全部だめ:5 秒おいてやり直す(起動を繰り返して CPU を使い切らない)
                self.retry_at = now + 5.0;
                self.fails = 0;
            }
        }
        self.idx = (self.idx + 1) % self.files.len();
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
    generic: Generic,
    gfx: Option<Gfx>,
    w: u32,
    h: u32,
    ov: Vec<u8>,
    mods: ModifiersState,
    nudge_ms: f64,
    wall0: Instant,
    last_line: Option<Instant>,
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
    /// 描画したフレームの内訳:MV / 汎用素材 / 混ざっている / 黒(汎用素材の絵もない)
    n_mv: u64,
    n_gen: u64,
    n_mix: u64,
    n_black: u64,
}

fn ascii(s: &str, n: usize) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_control() { c } else { '?' }).take(n).collect()
}

impl App {
    fn ingest(&mut self, now: f64) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Line(l) => {
                    self.lines += 1;
                    self.last_line = Some(Instant::now());
                    let mut cands = Vec::new();
                    for c in l.cands {
                        let key = match &c.song {
                            serde_json::Value::String(s) => s.clone(),
                            v => v.to_string(),
                        };
                        let key = format!("{key}\u{0}{}", c.file);
                        let next = self.song_ids.len() as i64;
                        let id = *self.song_ids.entry(key).or_insert(next);
                        if id == next {
                            let path = PathBuf::from(&c.file);
                            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            self.song_names.insert(id, name);
                            self.player.add_song(id, path);
                        }
                        cands.push(Cand { song: id, pos: c.pos, speed: c.speed, conf: c.conf });
                    }
                    // 時刻が戻る・未来の行は、届いた時刻に寄せる(先の時刻のまま貯めると読まれないため)
                    let last = self.recs.last().map(|r| r.t).unwrap_or(f64::MIN);
                    let t = l.epoch.min(now).max(last);
                    self.recs.push(Rec { t, cands });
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
                "1" => self.player.sync.set_interval(None, now),
                "2" => self.player.sync.set_interval(Some(15.0), now),
                "3" => self.player.sync.set_interval(Some(30.0), now),
                "h" | "H" | "s" | "S" => self.cfg.show_status = !self.cfg.show_status,
                "f" | "F" => {
                    if let Some(g) = &self.gfx {
                        let fs = if g.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(g.window.current_monitor())) };
                        g.window.set_fullscreen(fs);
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

    fn frame(&mut self, el: &ActiveEventLoop) {
        if let Some(x) = self.cfg.exit_after {
            if self.wall0.elapsed().as_secs_f64() >= x {
                el.exit();
                return;
            }
        }
        let t_start = Instant::now();
        let now = epoch_now();
        let dt = (now - self.last_now).clamp(0.0, 0.2);
        self.last_now = now;
        self.ingest(now);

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
        if out.failed {
            if let Some(l) = &self.player.sync.locked {
                let name = self.song_names.get(&l.song).cloned().unwrap_or_default();
                self.msg = format!("MV failed: {}", ascii(&name, 50));
                eprintln!("MV を出せない(ファイルがない・読めない): {name}。別の曲が当たるまで汎用素材");
            }
            self.player.release(now, true);
        }
        let gfx = self.gfx.as_mut().unwrap();
        let shown = self.player.shown().is_some();
        if out.changed {
            if let Some((f, _)) = self.player.shown() {
                gfx.upload(&gfx.vtex, &f.data, self.w, self.h);
            }
        }
        // MV の混ぜ具合:絵があって、尺が終わっていないときだけ。急に変えない
        let target = if shown && !out.past_end && !out.failed { out.fade } else { 0.0 };
        let rate = dt / self.player.cfg.fade_sec.max(0.05);
        self.alpha = if target > self.alpha { (self.alpha + rate).min(target) } else { (self.alpha - rate).max(target) };

        if self.generic.tick(now) {
            if let Some(f) = &self.generic.cur {
                gfx.upload(&gfx.gtex, &f.data, self.w, self.h);
            }
        }

        // 文字
        let mut lines: Vec<String> = Vec::new();
        if self.cfg.show_status {
            let state = match &self.player.sync.locked {
                Some(l) => format!("LOCK {}", ascii(self.song_names.get(&l.song).map(|s| s.as_str()).unwrap_or(""), 48)),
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
            lines.push(format!("nudge {:+.0}ms  latency {:+.0}ms  reanalysis {iv}", self.nudge_ms, self.cfg.latency_ms));
            lines.push(format!("generic {}  ({} files)", ascii(&self.generic.name(), 50), self.generic.files.len()));
            lines.push(self.msg.clone());
            lines.push("<- -> nudge  up/down latency  D drop MV  R relock  1/2/3 reanalysis  H status  F fullscreen  Esc x2 quit".into());
        } else if stale || self.eof {
            lines.push(if self.eof { "MATCHER INPUT ENDED - generic".into() } else { "MATCHER STOPPED - generic".into() });
        } else if self.esc_at.map(|t| t.elapsed().as_secs_f64() < 2.0).unwrap_or(false) {
            lines.push(self.msg.clone());
        }
        let show_ov = !lines.is_empty();
        if show_ov {
            draw_text(&mut self.ov, self.w, gfx.ov_h, &lines);
            gfx.upload(&gfx.otex, &self.ov, self.w, gfx.ov_h);
        }
        let ov_frac = gfx.ov_h as f32 / self.h as f32;
        self.proc_ms_max = self.proc_ms_max.max(t_start.elapsed().as_secs_f64() * 1000.0);
        gfx.render(self.alpha as f32, ov_frac, show_ov);
        self.frames += 1;
        if self.alpha >= 0.999 {
            self.n_mv += 1;
        } else if self.alpha <= 0.001 {
            if self.generic.cur.is_some() {
                self.n_gen += 1;
            } else {
                self.n_black += 1;
            }
        } else {
            self.n_mix += 1;
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let monitors: Vec<_> = el.available_monitors().collect();
        for (i, m) in monitors.iter().enumerate() {
            let s = m.size();
            eprintln!("ディスプレイ {i}: {} {}x{}", m.name().unwrap_or_default(), s.width, s.height);
        }
        if self.cfg.list_displays {
            el.exit();
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("sync-playback live")
            .with_inner_size(winit::dpi::LogicalSize::new(self.w as f64 / 1.5, self.h as f64 / 1.5));
        if !self.cfg.window {
            let mon = match self.cfg.display {
                Some(i) => monitors.get(i).cloned().or_else(|| {
                    eprintln!("ディスプレイ {i} がない。既定のディスプレイに出す");
                    None
                }),
                None => None,
            };
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(mon.or_else(|| el.primary_monitor()))));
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
            window.set_cursor_visible(false);
        }
        match Gfx::new(window, self.w, self.h) {
            Ok(g) => self.gfx = Some(g),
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
                if let Some(g) = self.gfx.as_mut() {
                    g.resize(s.width, s.height);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed && !event.repeat {
                    self.key(el, &event.logical_key);
                }
            }
            WindowEvent::RedrawRequested => {
                if self.gfx.is_some() {
                    self.frame(el);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}

pub fn run(params: Params, mut pcfg: PlayerCfg, cfg: LiveCfg) -> Result<(), String> {
    pcfg.blocking = false;
    let (w, h) = (pcfg.w, pcfg.h);
    let generic = Generic::new(cfg.generic_dir.as_ref(), w, h);
    match &cfg.generic_dir {
        Some(d) => eprintln!("汎用素材: {} 本({})", generic.files.len(), d.display()),
        None => eprintln!("汎用素材のフォルダの指定なし(当たらないときは黒)"),
    }
    if cfg.generic_dir.is_some() && generic.files.is_empty() {
        eprintln!("汎用素材のフォルダに動画がない(当たらないときは黒)");
    }
    let player = Player::with_paths(HashMap::new(), params, pcfg);
    let el = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    el.set_control_flow(ControlFlow::Poll);
    let mut child = None;
    let rx = if cfg.list_displays {
        mpsc::channel().1
    } else if let Some(cmdline) = &cfg.from_cmd {
        eprintln!("照合の側を起動: {cmdline}");
        let mut c = std::process::Command::new("cmd.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.arg("/c").raw_arg(cmdline);
        }
        #[cfg(not(windows))]
        c.arg("/c").arg(cmdline);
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
    let mut app = App {
        cfg,
        player,
        recs: Vec::new(),
        rx,
        song_ids: HashMap::new(),
        song_names: HashMap::new(),
        generic,
        gfx: None,
        w,
        h,
        ov: vec![0u8; (w * (OV_LINES * (8 * OV_SCALE + 4) + 8) * 4) as usize],
        mods: ModifiersState::empty(),
        nudge_ms: 0.0,
        wall0: Instant::now(),
        last_line: None,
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
        n_mv: 0,
        n_gen: 0,
        n_mix: 0,
        n_black: 0,
    };
    let r = el.run_app(&mut app).map_err(|e| format!("event loop: {e}"));
    if let Some(mut c) = child {
        // cmd.exe の子(python など)も止める
        let _ = std::process::Command::new("taskkill").args(["/PID", &c.id().to_string(), "/T", "/F"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        let _ = c.kill();
    }
    r?;
    if let Some(e) = app.err.take() {
        return Err(e);
    }
    let locks = app.player.events.iter().filter(|e| matches!(e, crate::sync::Event::Lock { .. })).count();
    println!(
        "== live のまとめ: 描画 {} フレーム、処理の最大 {:.1} ms、入力 {} 行(壊れた行 {})、ロック {} 回、最後の遅延補正 {:+.0} ms・ナッジ {:+.0} ms",
        app.frames, app.proc_ms_max, app.lines, app.bad, locks, app.cfg.latency_ms, app.nudge_ms
    );
    println!("   フレームの内訳: MV {}、汎用素材 {}、切り替え中 {}、黒 {}", app.n_mv, app.n_gen, app.n_mix, app.n_black);
    Ok(())
}
