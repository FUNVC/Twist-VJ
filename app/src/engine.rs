//! エンジン(別プロセス)の起動・接続・再接続・起動し直し。すべて裏のスレッドで行い、画面を止めない。
use crate::bg::{self, Bg, Conn};
use crate::protocol;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct Opts {
    /// 偽のエンジンのポート(Some なら本物を起動しない)
    pub fake_port: Option<u16>,
    pub player: PathBuf,
    pub matcher: PathBuf,
    pub ffmpeg: PathBuf,
    pub library: PathBuf,
    pub generic_dir: PathBuf,
    pub device: String,
    pub display: usize,
    pub fullscreen: bool,
    pub latency_ms: i32,
    pub reanalysis_sec: u32,
    /// 前回のポート(生きていればつなぎ直す)。0 なら空きを選ぶ
    pub port: u16,
    /// 起動しない(照合データがないなど)
    pub hold: bool,
}

pub enum Ctl {
    Send(Value),
    /// 設定を変えて起動し直す(動いているエンジンは止める)
    Restart(Opts),
    /// 照合データができた。hold で待っているときと、照合の側が終了しているときだけ起動し直す
    /// (動いている照合の側は、差し替えを自分で見つけて読み直す)
    LibraryReady(Opts),
    /// エンジンを止め、勝手に起動し直さない
    Stop,
    /// 止めて、終わったら知らせる(確かめる用)
    StopAndNotify(Sender<()>),
}

static CTL: OnceLock<Sender<Ctl>> = OnceLock::new();
/// 出力プレビューの口(エンジンを起動したときに決める)
pub static PREVIEW_PORT: AtomicU16 = AtomicU16::new(0);

pub fn send(v: Value) {
    if let Some(tx) = CTL.get() {
        let _ = tx.send(Ctl::Send(v));
    }
}

pub fn control(c: Ctl) {
    if let Some(tx) = CTL.get() {
        let _ = tx.send(c);
    }
}

pub fn start(opts: Opts) {
    let (tx, rx) = channel();
    let _ = CTL.set(tx);
    std::thread::Builder::new()
        .name("engine-supervisor".into())
        .spawn(move || Supervisor::new(opts).run(rx))
        .expect("thread");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(47811)
}

fn tail(path: &PathBuf, n: usize) -> String {
    let s = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join(" / ")
}

struct Supervisor {
    opts: Opts,
    child: Option<Child>,
    child_started: Instant,
    stream: Option<TcpStream>,
    gen: u64,
    last_rx: Arc<AtomicU64>,
    /// 照合の側が終了している(いまの接続の state の matcher.ended)
    matcher_ended: Arc<AtomicBool>,
    epoch: Instant,
    rd_tx: Sender<u64>,
    rd_rx: Receiver<u64>,
    fail_since: Option<Instant>,
    next_try: Instant,
    quick_exits: u32,
    hold_until: Instant,
    stopped: bool,
    status: Option<Conn>,
}

impl Supervisor {
    fn new(opts: Opts) -> Self {
        let (rd_tx, rd_rx) = channel();
        let now = Instant::now();
        Self {
            stopped: opts.hold,
            opts,
            child: None,
            child_started: now,
            stream: None,
            gen: 0,
            last_rx: Arc::new(AtomicU64::new(0)),
            matcher_ended: Arc::default(),
            epoch: now,
            rd_tx,
            rd_rx,
            fail_since: None,
            next_try: now,
            quick_exits: 0,
            hold_until: now,
            status: None,
        }
    }

    fn set_status(&mut self, c: Conn) {
        if self.status.as_ref() != Some(&c) {
            self.status = Some(c.clone());
            bg::send(Bg::Conn(c));
        }
    }

    fn port(&self) -> u16 {
        self.opts.fake_port.unwrap_or(self.opts.port)
    }

    fn run(mut self, rx: Receiver<Ctl>) {
        if self.stopped {
            self.set_status(Conn::Stopped);
        }
        let mut last_tick = Instant::now();
        let mut last_ui_tick = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(c) => self.handle(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            // 接続の見張りは 100 ms ごと。画面への時計(Bg::Tick)は操作画面の状態に合わせた間隔で(011:描き直しを減らす)
            if last_tick.elapsed() >= Duration::from_millis(100) {
                last_tick = Instant::now();
                self.poll();
            }
            if last_ui_tick.elapsed() >= crate::pace::tick_interval() {
                last_ui_tick = Instant::now();
                bg::send(Bg::Tick);
            }
        }
    }

    fn handle(&mut self, c: Ctl) {
        match c {
            Ctl::Send(v) => {
                let ok = match self.stream.as_mut() {
                    Some(s) => writeln!(s, "{v}").and_then(|_| s.flush()).is_ok(),
                    None => true,
                };
                if !ok {
                    self.drop_stream();
                }
            }
            Ctl::LibraryReady(opts) => {
                if self.opts.hold || self.matcher_ended.load(Ordering::Relaxed) {
                    self.handle(Ctl::Restart(opts));
                }
            }
            Ctl::Restart(opts) => {
                self.shutdown_engine();
                let keep_port = self.opts.port;
                self.opts = opts;
                if self.opts.port == 0 {
                    self.opts.port = keep_port;
                }
                self.stopped = self.opts.hold;
                self.quick_exits = 0;
                self.fail_since = None;
                self.next_try = Instant::now();
                self.status = None;
                if self.stopped {
                    self.set_status(Conn::Stopped);
                }
            }
            Ctl::Stop => {
                self.shutdown_engine();
                self.stopped = true;
                self.set_status(Conn::Stopped);
            }
            Ctl::StopAndNotify(tx) => {
                self.shutdown_engine();
                self.stopped = true;
                let _ = tx.send(());
            }
        }
    }

    fn drop_stream(&mut self) {
        if let Some(s) = self.stream.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        // 前の接続の読み取りが遅れて書いても、次のエンジンに影響しないように作り直す
        self.matcher_ended = Arc::default();
        self.gen += 1;
    }

    /// quit を送り、出なければ止める
    fn shutdown_engine(&mut self) {
        if let Some(s) = self.stream.as_mut() {
            let _ = writeln!(s, "{}", protocol::cmd::quit());
            let _ = s.flush();
        }
        self.drop_stream();
        if let Some(mut c) = self.child.take() {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(3) {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn poll(&mut self) {
        let now = Instant::now();
        while let Ok(g) = self.rd_rx.try_recv() {
            if g == self.gen && self.stream.is_some() {
                self.drop_stream();
                if !self.stopped {
                    self.set_status(Conn::Connecting);
                }
            }
        }
        // エンジンが終わったか
        let mut exited = None;
        if let Some(c) = self.child.as_mut() {
            if let Ok(Some(code)) = c.try_wait() {
                exited = Some(code);
            }
        }
        if let Some(code) = exited {
            self.child = None;
            let quick = self.child_started.elapsed() < Duration::from_secs(8);
            self.quick_exits = if quick { self.quick_exits + 1 } else { 0 };
            let msg = format!("エンジンが終了しました({code})。{}", tail(&self.log_path(), 3));
            self.set_status(Conn::Exited(msg));
            self.drop_stream();
            // 続けて落ちるときは間隔を空ける
            let wait = if self.quick_exits >= 3 { 10 } else { 1 };
            self.hold_until = now + Duration::from_secs(wait);
            self.fail_since = Some(now);
        }
        if self.stopped {
            return;
        }
        // 接続が古い(状態が届かない)→ つなぎ直す
        if self.stream.is_some() {
            let last = self.last_rx.load(Ordering::Relaxed);
            let age = self.epoch.elapsed().as_millis() as u64 - last;
            if age > 5000 {
                self.drop_stream();
                self.set_status(Conn::Connecting);
            }
            return;
        }
        if now < self.next_try {
            return;
        }
        self.next_try = now + Duration::from_millis(300);
        let port = self.port();
        if port != 0 {
            let addr: SocketAddr = ([127, 0, 0, 1], port).into();
            if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                self.attach(s);
                return;
            }
        }
        let fail_since = *self.fail_since.get_or_insert(now);
        if self.opts.fake_port.is_some() {
            self.set_status(Conn::Connecting);
            return;
        }
        match self.child.as_mut() {
            None => {
                // 前回のエンジンが生きていればつながるはず。1.5 秒つながらなければ起動する
                if now.duration_since(fail_since) > Duration::from_millis(1500) && now >= self.hold_until {
                    self.spawn_engine();
                } else if !matches!(self.status, Some(Conn::Exited(_)) | Some(Conn::Failed(_))) {
                    self.set_status(Conn::Connecting);
                }
            }
            Some(c) => {
                // 起動したのに 30 秒つながらない → 止めて起動し直す
                if self.child_started.elapsed() > Duration::from_secs(30) {
                    let _ = c.kill();
                    let _ = c.wait();
                    self.child = None;
                    self.set_status(Conn::Failed("エンジンが応答しないので起動し直します".into()));
                }
            }
        }
    }

    fn attach(&mut self, s: TcpStream) {
        let _ = s.set_nodelay(true);
        let _ = s.set_write_timeout(Some(Duration::from_millis(500)));
        let Ok(r) = s.try_clone() else { return };
        self.gen += 1;
        let gen = self.gen;
        let tx = self.rd_tx.clone();
        let last = self.last_rx.clone();
        let ended = self.matcher_ended.clone();
        let epoch = self.epoch;
        last.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
        std::thread::spawn(move || {
            let mut rd = BufReader::new(r);
            let mut buf = Vec::new();
            let mut gate = StateGate::default();
            loop {
                buf.clear();
                match rd.by_ref().take(16 << 20).read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        last.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                        let line = String::from_utf8_lossy(&buf);
                        if let Some(m) = protocol::parse_line(&line) {
                            match &m {
                                protocol::Incoming::Hello { .. } => gate = StateGate::default(),
                                protocol::Incoming::State(s) => {
                                    ended.store(s.matcher.ended, Ordering::Relaxed);
                                    // 012:拍の位置は、画面に渡さない state でも覚えておく(点滅は手元で進める)
                                    crate::beat::update(s.tempo.as_ref());
                                    if !gate.pass(s) {
                                        crate::perf::STATE_SKIPPED.fetch_add(1, Ordering::Relaxed);
                                        continue;
                                    }
                                }
                                _ => {}
                            }
                            bg::send(Bg::Line(m));
                        }
                    }
                }
            }
            crate::beat::clear();
            let _ = tx.send(gen);
        });
        self.stream = Some(s);
        self.fail_since = None;
        self.set_status(Conn::Connected);
    }

    fn log_path(&self) -> PathBuf {
        crate::config::data_dir().join("player.log")
    }

    fn spawn_engine(&mut self) {
        let o = &self.opts;
        if !o.player.is_file() {
            self.set_status(Conn::Failed(format!("エンジンが見つかりません: {}", o.player.display())));
            self.hold_until = Instant::now() + Duration::from_secs(5);
            return;
        }
        let port = free_port();
        self.opts.port = port;
        let pport = loop {
            let p = free_port();
            if p != port {
                break p;
            }
        };
        PREVIEW_PORT.store(pport, Ordering::Relaxed);
        bg::send(Bg::EnginePort(port, pport));
        let o = &self.opts;
        let data = crate::config::data_dir();
        // 照合の側の起動コマンドはファイルに書く(空白や日本語を含むパスの引用符が崩れないように)
        let cmd_path = data.join(if cfg!(windows) { "run_matcher.cmd" } else { "run_matcher.sh" });
        // 音声入力は名前で、環境変数 MATCHER_DEVICE で渡す(.cmd に書くと日本語や記号が崩れることがある)
        let mut dev = String::new();
        // 確かめるとき用(例:--simulate <wav>)
        if let Ok(extra) = std::env::var("ENGINE_MATCHER_ARGS") {
            dev = format!(" {extra}");
        }
        #[cfg(not(windows))]
        let body = format!(
            "export FFMPEG={}\nexec {} {}{} 2>{}\n",
            sh_quote(&o.ffmpeg),
            sh_quote(&o.matcher),
            sh_quote(&o.library),
            dev,
            sh_quote(&data.join("matcher.log"))
        );
        #[cfg(windows)]
        let body = format!(
            "@echo off\r\nchcp 65001 >nul\r\nset FFMPEG={}\r\n\"{}\" \"{}\"{} 2>\"{}\"\r\n",
            o.ffmpeg.display(),
            o.matcher.display(),
            o.library.display(),
            dev,
            data.join("matcher.log").display()
        );
        let _ = std::fs::write(&cmd_path, body);
        let empty = data.join("empty");
        let _ = std::fs::create_dir_all(&empty);
        let gen = if o.generic_dir.as_os_str().is_empty() || !o.generic_dir.is_dir() { empty } else { o.generic_dir.clone() };
        let mut cmd = Command::new(&o.player);
        cmd.arg("live").arg(&gen).arg("--display").arg(o.display.to_string());
        #[cfg(windows)]
        cmd.arg("--from-cmd").arg(format!("\"{}\"", cmd_path.display()));
        #[cfg(not(windows))]
        cmd.arg("--from-cmd").arg(format!("exec /bin/sh {}", sh_quote(&cmd_path)));
        cmd.arg("--control-port").arg(port.to_string());
        cmd.arg("--preview-port").arg(pport.to_string());
        cmd.arg("--latency-ms").arg(o.latency_ms.to_string());
        cmd.arg("--interval").arg(if o.reanalysis_sec == 0 { "off".to_string() } else { o.reanalysis_sec.to_string() });
        if !o.fullscreen {
            cmd.arg("--window");
        }
        // 確かめるとき用(例:--priority normal --offscreen)
        if let Ok(extra) = std::env::var("ENGINE_PLAYER_ARGS") {
            cmd.args(extra.split_whitespace());
        }
        cmd.env("FFMPEG", &o.ffmpeg);
        if o.device.trim().is_empty() {
            cmd.env_remove("MATCHER_DEVICE");
        } else {
            cmd.env("MATCHER_DEVICE", o.device.trim());
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null());
        match std::fs::File::create(self.log_path()) {
            Ok(f) => cmd.stderr(f),
            Err(_) => cmd.stderr(Stdio::null()),
        };
        if let Some(dir) = o.player.parent() {
            cmd.current_dir(dir);
        }
        let res = spawn_detached(&mut cmd);
        match res {
            Ok(c) => {
                self.child = Some(c);
                self.child_started = Instant::now();
                self.fail_since = Some(Instant::now());
                self.set_status(Conn::Starting);
            }
            Err(e) => {
                self.set_status(Conn::Failed(format!("エンジンを起動できません: {e}")));
                self.hold_until = Instant::now() + Duration::from_secs(5);
            }
        }
    }
}

/// 011:届いた state を画面に渡すかを決める(表示が変わらないものは渡さない。渡さなければ描き直しも起きない)
#[derive(Default)]
struct StateGate {
    major: String,
    minor: String,
    sent: Option<Instant>,
}

impl StateGate {
    fn pass(&mut self, s: &protocol::State) -> bool {
        if crate::pace::disabled() {
            return true;
        }
        let (major, minor) = protocol::view_keys(s);
        let since = self.sent.map(|t| t.elapsed());
        let ok = if self.sent.is_none() || major != self.major {
            true
        } else if minor != self.minor {
            match crate::pace::state_interval() {
                Some(iv) => since.is_some_and(|d| d >= iv),
                None => since.is_some_and(|d| d >= crate::pace::STATE_KEEPALIVE),
            }
        } else {
            // 何も変わらなくても、ときどきは渡す(知らせの帯の時間など)
            since.is_some_and(|d| d >= crate::pace::STATE_KEEPALIVE)
        };
        if ok {
            self.major = major;
            self.minor = minor;
            self.sent = Some(Instant::now());
        }
        ok
    }
}

/// UI が落ちても道連れにならないように起動する(Windows:別のコンソール・ジョブから離す。それ以外:別のプロセスグループにする)
#[cfg(windows)]
pub fn spawn_detached(cmd: &mut Command) -> std::io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
    match cmd.spawn() {
        Ok(c) => Ok(c),
        Err(_) => {
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
            cmd.spawn()
        }
    }
}

#[cfg(not(windows))]
pub fn spawn_detached(cmd: &mut Command) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0).spawn()
}

#[cfg(not(windows))]
fn sh_quote(p: &std::path::Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}

/// コンソールを出さずに短い補助プロセスを起動する
pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_ready_restarts_only_when_matcher_ended() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut sup = Supervisor::new(Opts { latency_ms: 1, ..Opts::default() });
        sup.attach(TcpStream::connect(l.local_addr().unwrap()).unwrap());
        let mut engine = l.accept().unwrap().0;
        let next = || Ctl::LibraryReady(Opts { latency_ms: 2, ..Opts::default() });

        // 行が届いていないだけ(照合データを読んでいる間など)なら、起動し直さない
        writeln!(engine, r#"{{"type":"state","matcher":{{"alive":false,"ended":false}}}}"#).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        sup.handle(next());
        assert_eq!(sup.opts.latency_ms, 1);

        writeln!(engine, r#"{{"type":"state","matcher":{{"alive":false,"ended":true}}}}"#).unwrap();
        let t0 = Instant::now();
        while !sup.matcher_ended.load(Ordering::Relaxed) {
            assert!(t0.elapsed() < Duration::from_secs(5), "ended が伝わらない");
            std::thread::sleep(Duration::from_millis(10));
        }
        sup.handle(next());
        assert_eq!(sup.opts.latency_ms, 2);
        assert!(sup.stream.is_none());
        assert!(!sup.matcher_ended.load(Ordering::Relaxed), "次のエンジンに持ち越さない");
    }
}
