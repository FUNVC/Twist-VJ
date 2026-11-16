//! 008:UI との制御の口(docs/architecture/control-protocol.md)と、出力プレビューの口。
//! 読み書きは別スレッド。描画のスレッドは最新の状態を置くだけで、待たない(詰まったら古い状態は捨てられる)。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

struct Out {
    /// (通し番号, 最新の state の行)
    state: (u64, String),
    /// 送る順に貯めた行(error など)。多すぎたら古いものから捨てる
    extra: VecDeque<String>,
    hello: String,
}

struct Shared {
    m: Mutex<Out>,
    cv: Condvar,
    session: AtomicU64,
    connected: AtomicBool,
}

pub struct Control {
    pub port: u16,
    pub rx: Receiver<serde_json::Value>,
    sh: Arc<Shared>,
}

fn bind(port: u16, what: &str) -> Result<TcpListener, String> {
    let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("{what}のポート {port} を開けない: {e}"))?;
    Ok(l)
}

impl Control {
    /// 127.0.0.1:port で待つ。0 なら空きを選び、標準エラーに CONTROL_PORT=<番号> と書く
    pub fn start(port: u16) -> Result<Control, String> {
        let l = bind(port, "制御")?;
        let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
        eprintln!("CONTROL_PORT={port}");
        let sh = Arc::new(Shared {
            m: Mutex::new(Out { state: (0, String::new()), extra: VecDeque::new(), hello: String::new() }),
            cv: Condvar::new(),
            session: AtomicU64::new(0),
            connected: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let sh2 = sh.clone();
        thread::spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { continue };
                // 新しい接続が来たら古い接続はやめる(接続は 1 本)
                let id = sh2.session.fetch_add(1, Ordering::SeqCst) + 1;
                sh2.cv.notify_all();
                eprintln!("制御: 接続された({})", s.peer_addr().map(|a| a.to_string()).unwrap_or_default());
                session(s, id, sh2.clone(), tx.clone());
            }
        });
        Ok(Control { port, rx, sh })
    }

    pub fn connected(&self) -> bool {
        self.sh.connected.load(Ordering::SeqCst)
    }

    pub fn set_hello(&self, s: String) {
        self.sh.m.lock().unwrap().hello = s;
    }

    /// 最新の state を置く(前のものがまだ送られていなければ捨てる)
    pub fn publish(&self, s: String) {
        let mut o = self.sh.m.lock().unwrap();
        o.state.0 += 1;
        o.state.1 = s;
        drop(o);
        self.sh.cv.notify_all();
    }

    /// error などを送る(接続がなければ捨てる)
    pub fn send(&self, s: String) {
        if !self.connected() {
            return;
        }
        let mut o = self.sh.m.lock().unwrap();
        o.extra.push_back(s);
        while o.extra.len() > 50 {
            o.extra.pop_front();
        }
        drop(o);
        self.sh.cv.notify_all();
    }
}

fn session(s: TcpStream, id: u64, sh: Arc<Shared>, tx: Sender<serde_json::Value>) {
    let _ = s.set_nodelay(true);
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let Ok(rs) = s.try_clone() else { return };
    // 受け:1 行ずつ JSON。壊れた行は捨てる
    let sh_r = sh.clone();
    let s_r = s.try_clone().ok();
    thread::spawn(move || {
        let mut rd = BufReader::new(rs);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match rd.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if sh_r.session.load(Ordering::SeqCst) != id {
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            // 012:受け取った時刻(タップ・拍の頭の合わせ直しは、描画のフレームを待たずにこの時刻で数える)
            let recv = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            match serde_json::from_str::<serde_json::Value>(line) {
                Ok(mut v) if v.is_object() => {
                    v["_recv_epoch"] = serde_json::json!(recv);
                    if tx.send(v).is_err() {
                        break;
                    }
                }
                _ => eprintln!("制御: 読めない行を捨てた: {}", line.chars().take(200).collect::<String>()),
            }
        }
        if let Some(s) = s_r {
            let _ = s.shutdown(Shutdown::Both);
        }
        if sh_r.session.load(Ordering::SeqCst) == id {
            sh_r.connected.store(false, Ordering::SeqCst);
            eprintln!("制御: 接続が切れた(出力は続ける。次の接続を待つ)");
        }
        sh_r.cv.notify_all();
    });
    // 送り:hello のあと、新しい state が置かれるたびに送る
    sh.connected.store(true, Ordering::SeqCst);
    thread::spawn(move || {
        let mut w = s;
        let hello = sh.m.lock().unwrap().hello.clone();
        if w.write_all(hello.as_bytes()).and_then(|_| w.write_all(b"\n")).is_err() {
            return;
        }
        let mut last = 0u64;
        loop {
            let (lines, alive) = {
                let mut o = sh.m.lock().unwrap();
                loop {
                    let alive = sh.session.load(Ordering::SeqCst) == id && sh.connected.load(Ordering::SeqCst);
                    if !alive || o.state.0 != last || !o.extra.is_empty() {
                        break;
                    }
                    o = sh.cv.wait_timeout(o, Duration::from_millis(500)).unwrap().0;
                }
                let alive = sh.session.load(Ordering::SeqCst) == id && sh.connected.load(Ordering::SeqCst);
                let mut lines: Vec<String> = o.extra.drain(..).collect();
                if o.state.0 != last && !o.state.1.is_empty() {
                    last = o.state.0;
                    lines.push(o.state.1.clone());
                }
                (lines, alive)
            };
            if !alive {
                let _ = w.shutdown(Shutdown::Both);
                return;
            }
            let mut buf = String::new();
            for l in lines {
                buf.push_str(&l);
                buf.push('\n');
            }
            if !buf.is_empty() && w.write_all(buf.as_bytes()).is_err() {
                let _ = w.shutdown(Shutdown::Both);
                if sh.session.load(Ordering::SeqCst) == id {
                    sh.connected.store(false, Ordering::SeqCst);
                }
                return;
            }
        }
    });
}

// ------------------------------------------------------------------ 出力プレビュー

struct PShared {
    m: Mutex<(u64, Arc<Vec<u8>>)>,
    cv: Condvar,
    session: AtomicU64,
    connected: AtomicBool,
    /// 011:接続した側が選んだ頻度(1 秒あたりの枚数。0 = 送らない)。接続ごとに既定の 10 に戻す
    fps: AtomicU32,
}

/// プレビューの既定の頻度(1 秒あたり)
const PREVIEW_FPS_DEFAULT: u32 = 10;

pub struct Preview {
    pub port: u16,
    sh: Arc<PShared>,
}

impl Preview {
    pub fn start(port: u16) -> Result<Preview, String> {
        let l = bind(port, "プレビュー")?;
        let port = l.local_addr().map(|a| a.port()).unwrap_or(port);
        eprintln!("PREVIEW_PORT={port}");
        let sh = Arc::new(PShared {
            m: Mutex::new((0, Arc::new(Vec::new()))),
            cv: Condvar::new(),
            session: AtomicU64::new(0),
            connected: AtomicBool::new(false),
            fps: AtomicU32::new(PREVIEW_FPS_DEFAULT),
        });
        let sh2 = sh.clone();
        thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let id = sh2.session.fetch_add(1, Ordering::SeqCst) + 1;
                sh2.fps.store(PREVIEW_FPS_DEFAULT, Ordering::SeqCst);
                sh2.connected.store(true, Ordering::SeqCst);
                sh2.cv.notify_all();
                let _ = s.set_nodelay(true);
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                // 011:接続した側から {"fps":N} の行が来たら頻度を変える(0〜10。知らない行は無視)
                if let Ok(rs) = s.try_clone() {
                    let shr = sh2.clone();
                    thread::spawn(move || {
                        let mut rd = BufReader::new(rs);
                        let mut buf = Vec::new();
                        loop {
                            buf.clear();
                            match rd.read_until(b'\n', &mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {}
                            }
                            if shr.session.load(Ordering::SeqCst) != id {
                                break;
                            }
                            let line = String::from_utf8_lossy(&buf);
                            if let Some(f) = serde_json::from_str::<serde_json::Value>(line.trim()).ok().and_then(|v| v.get("fps").and_then(|x| x.as_f64())) {
                                let f = f.clamp(0.0, PREVIEW_FPS_DEFAULT as f64).round() as u32;
                                shr.fps.store(f, Ordering::SeqCst);
                            }
                        }
                    });
                }
                let sh = sh2.clone();
                thread::spawn(move || {
                    let mut last = 0u64;
                    loop {
                        let frame = {
                            let mut o = sh.m.lock().unwrap();
                            while o.0 == last && sh.session.load(Ordering::SeqCst) == id {
                                o = sh.cv.wait_timeout(o, Duration::from_millis(500)).unwrap().0;
                            }
                            if sh.session.load(Ordering::SeqCst) != id {
                                let _ = s.shutdown(Shutdown::Both);
                                return;
                            }
                            last = o.0;
                            o.1.clone()
                        };
                        if s.write_all(&frame).is_err() {
                            if sh.session.load(Ordering::SeqCst) == id {
                                sh.connected.store(false, Ordering::SeqCst);
                            }
                            return;
                        }
                    }
                });
            }
        });
        Ok(Preview { port, sh })
    }

    pub fn connected(&self) -> bool {
        self.sh.connected.load(Ordering::SeqCst)
    }

    /// 011:プレビューを取る間隔(秒)。接続した側が 0 を選んだら None(取らない)
    pub fn interval(&self) -> Option<f64> {
        match self.sh.fps.load(Ordering::SeqCst) {
            0 => None,
            f => Some(1.0 / f as f64),
        }
    }

    /// 幅・高さ・画素(RGBA8)を 1 枚として置く
    pub fn publish(&self, w: u32, h: u32, px: &[u8]) {
        let mut v = Vec::with_capacity(8 + px.len());
        v.extend_from_slice(&w.to_le_bytes());
        v.extend_from_slice(&h.to_le_bytes());
        v.extend_from_slice(px);
        let mut o = self.sh.m.lock().unwrap();
        o.0 += 1;
        o.1 = Arc::new(v);
        drop(o);
        self.sh.cv.notify_all();
    }
}
