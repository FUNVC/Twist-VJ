//! ffmpeg.exe を子プロセスで起動し、生の映像(RGBA)をパイプで受ける。
//! 各フレームの時刻は showinfo フィルターが標準エラーに書く pts_time から取る(-copyts で元の時刻のまま)。

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub struct Frame {
    /// MV 上の時刻(秒)
    pub pts: f64,
    /// このデコーダーが出した何枚目か(0 始まり)
    pub n: u64,
    /// デコーダーの世代(起動し直すたびに増える)
    pub gen: u64,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct State {
    pub q: VecDeque<Frame>,
    free: Vec<Vec<u8>>,
    pub eof: bool,
    closed: bool,
    pub first_frame_at: Option<Instant>,
    /// ffmpeg が標準エラーに書いた尺(秒)。わからなければ None
    pub duration: Option<f64>,
    child: Option<Child>,
}

impl State {
    /// キューの j 番目までを取り出し、j 番目を返す(それより前は使い回しに回す)
    pub fn take_upto(&mut self, j: usize) -> Frame {
        for _ in 0..j {
            if let Some(f) = self.q.pop_front() {
                if self.free.len() < 8 {
                    self.free.push(f.data);
                }
            }
        }
        self.q.pop_front().expect("j < len")
    }
}

struct Shared {
    m: Mutex<State>,
    cv: Condvar,
}

pub struct Decoder {
    sh: Arc<Shared>,
    pub gen: u64,
    pub start_pos: f64,
    pub spawned: Instant,
    pub frame_bytes: usize,
}

/// 011:ffmpeg を起動するときの優先度クラス(0 = 指定しない)。エンジンと同じにする
static CHILD_PRIORITY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// 011:ffmpeg の省電力の調整(EcoQoS)を切る
static CHILD_NO_THROTTLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_child_priority(class: u32, no_throttle: bool) {
    CHILD_PRIORITY.store(class, std::sync::atomic::Ordering::Relaxed);
    CHILD_NO_THROTTLE.store(no_throttle, std::sync::atomic::Ordering::Relaxed);
}

pub fn ffmpeg_exe() -> String {
    std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

impl Decoder {
    /// start_pos(秒)から先を w×h(縦横比を保って黒で埋める)の RGBA で出す。
    /// cap はキューに貯める枚数の上限(先読み)
    pub fn spawn(path: &Path, start_pos: f64, w: u32, h: u32, cap: usize, gen: u64) -> Result<Decoder, String> {
        let vf = format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bilinear,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,showinfo"
        );
        let ss = format!("{:.6}", start_pos.max(0.0));
        let mut cmd = Command::new(ffmpeg_exe());
        cmd.args(["-nostdin", "-hide_banner", "-v", "info", "-ss", &ss, "-copyts", "-i"])
            .arg(path)
            .args(["-an", "-sn", "-dn", "-vf", &vf, "-fps_mode", "passthrough", "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
        Self::run(cmd, start_pos, w, h, cap, gen)
    }

    /// 静止画を 1 枚だけ w×h の RGBA で出す(縦横比を保ち、余白は透明。透過つきの画像は透過を保つ)。
    /// 1 枚出したら ffmpeg は終わる
    pub fn spawn_still(path: &Path, w: u32, h: u32, gen: u64) -> Result<Decoder, String> {
        let vf = format!(
            "scale={w}:{h}:force_original_aspect_ratio=decrease:flags=bicubic,format=rgba,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black@0,showinfo"
        );
        let mut cmd = Command::new(ffmpeg_exe());
        // ファイル名の % を連番の指定として読まないよう、image2 の pattern_type none で開く
        cmd.args(["-nostdin", "-hide_banner", "-v", "info", "-f", "image2", "-pattern_type", "none", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-vf", &vf, "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"]);
        Self::run(cmd, 0.0, w, h, 1, gen)
    }

    fn run(mut cmd: Command, start_pos: f64, w: u32, h: u32, cap: usize, gen: u64) -> Result<Decoder, String> {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let prio = CHILD_PRIORITY.load(std::sync::atomic::Ordering::Relaxed);
            cmd.creation_flags(CREATE_NO_WINDOW | prio);
        }
        let spawned = Instant::now();
        let sh = Arc::new(Shared { m: Mutex::new(State::default()), cv: Condvar::new() });
        let frame_bytes = (w as usize) * (h as usize) * 4;
        // 標準出力: フレームを読んでキューへ
        // プロセスの起動(Windows で 10 ms 以上かかることがある)も描画のスレッドの外で行う
        let sh2 = sh.clone();
        thread::spawn(move || {
            let mut child = match cmd.spawn() {
                Ok(c) => {
                    if CHILD_NO_THROTTLE.load(std::sync::atomic::Ordering::Relaxed) {
                        crate::winproc::child(&c);
                    }
                    c
                }
                Err(e) => {
                    eprintln!("ffmpeg を起動できない({}): {e}", ffmpeg_exe());
                    let mut st = sh2.m.lock().unwrap();
                    st.eof = true;
                    sh2.cv.notify_all();
                    return;
                }
            };
            let mut stdout = child.stdout.take().unwrap();
            let stderr = child.stderr.take().unwrap();
            {
                let mut st = sh2.m.lock().unwrap();
                if st.closed {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                st.child = Some(child);
            }
            let (tx, rx) = mpsc::channel::<f64>();
            // 標準エラー: showinfo の pts_time を順に送る。尺(Duration:)も読む
            let sh3 = sh2.clone();
            thread::spawn(move || {
                let mut rd = BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match rd.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let s = String::from_utf8_lossy(&line);
                    for part in s.split('\r') {
                        if let Some(i) = part.find("Duration: ") {
                            let d: Vec<f64> = part[i + 10..].split(',').next().unwrap_or("").trim().split(':').filter_map(|x| x.parse::<f64>().ok()).collect();
                            if d.len() == 3 {
                                let mut st = sh3.m.lock().unwrap();
                                if st.duration.is_none() {
                                    st.duration = Some(d[0] * 3600.0 + d[1] * 60.0 + d[2]);
                                }
                            }
                            continue;
                        }
                        if !part.contains("showinfo") {
                            continue;
                        }
                        if let Some(i) = part.find("pts_time:") {
                            let rest = &part[i + 9..];
                            let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == 'e').collect();
                            if let Ok(v) = num.parse::<f64>() {
                                if tx.send(v).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
            });
            let mut n = 0u64;
            loop {
                let mut buf = {
                    let mut st = sh2.m.lock().unwrap();
                    st.free.pop().unwrap_or_default()
                };
                buf.resize(frame_bytes, 0);
                if stdout.read_exact(&mut buf).is_err() {
                    break;
                }
                let Ok(pts) = rx.recv() else { break };
                let mut st = sh2.m.lock().unwrap();
                while st.q.len() >= cap && !st.closed {
                    st = sh2.cv.wait(st).unwrap();
                }
                if st.closed {
                    break;
                }
                if st.first_frame_at.is_none() {
                    st.first_frame_at = Some(Instant::now());
                }
                st.q.push_back(Frame { pts, n, gen, data: buf });
                n += 1;
                sh2.cv.notify_all();
            }
            let mut st = sh2.m.lock().unwrap();
            st.eof = true;
            sh2.cv.notify_all();
        });

        Ok(Decoder { sh, gen, start_pos, spawned, frame_bytes })
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut st = self.sh.m.lock().unwrap();
        let r = f(&mut st);
        self.sh.cv.notify_all();
        r
    }

    pub fn recycle(&self, v: Vec<u8>) {
        if v.len() == self.frame_bytes {
            let mut st = self.sh.m.lock().unwrap();
            if st.free.len() < 8 {
                st.free.push(v);
            }
        }
    }

    /// 条件が満たされるか EOF になるまで待つ(窓なしの高速モード用)。待った時間を返す
    pub fn wait_until(&self, mut pred: impl FnMut(&State) -> bool, timeout: Duration) -> Duration {
        let t0 = Instant::now();
        let mut st = self.sh.m.lock().unwrap();
        while !st.eof && !pred(&st) {
            let left = timeout.saturating_sub(t0.elapsed());
            if left.is_zero() {
                break;
            }
            st = self.sh.cv.wait_timeout(st, left).unwrap().0;
        }
        t0.elapsed()
    }

    /// 起動から最初のフレームまで(秒)。まだなら None
    pub fn first_frame_latency(&self) -> Option<f64> {
        let st = self.sh.m.lock().unwrap();
        st.first_frame_at.map(|t| (t - self.spawned).as_secs_f64())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let child = {
            let mut st = self.sh.m.lock().unwrap();
            st.closed = true;
            st.q.clear();
            self.sh.cv.notify_all();
            st.child.take()
        };
        if let Some(mut c) = child {
            let _ = c.kill();
            // 終了待ちで描画を止めないよう、別スレッドで回収する
            thread::spawn(move || {
                let _ = c.wait();
            });
        }
    }
}
