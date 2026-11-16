//! 011:出力の計測。「画面の更新の速さ」(フレームの間隔・表示の待ち)と「映像が遅れているか」(デコードが間に合わず同じ絵を出した回数)を分けて数える。
//! 直近 10 秒の値から中央値・95%・最大を出し、state.output と標準エラー(10 秒ごと)に出す。

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);

struct Sample {
    at: Instant,
    /// 前のフレームの始まりからこのフレームの始まりまで
    interval_ms: f32,
    /// このフレームの処理(表示の待ちを除く)
    work_ms: f32,
    /// 表示の待ち(画面の画像の取得と present でふさがった時間)
    wait_ms: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Stat {
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

fn stat(mut v: Vec<f32>) -> Stat {
    if v.is_empty() {
        return Stat::default();
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q = |p: f64| v[(((v.len() - 1) as f64) * p).round() as usize] as f64;
    Stat { p50: q(0.5), p95: q(0.95), max: *v.last().unwrap() as f64 }
}

#[derive(Clone, Copy, Default)]
pub struct Summary {
    pub frames: usize,
    pub interval: Stat,
    pub work: Stat,
    pub wait: Stat,
    pub late: usize,
    pub stalls: usize,
    /// 画面に出せなかったフレーム(窓が最小化・隠れているなどで、画面の画像を取れなかった)
    pub unpresented: usize,
}

pub struct Perf {
    samples: VecDeque<Sample>,
    late: VecDeque<Instant>,
    stalls: VecDeque<Instant>,
    unpresented: VecDeque<Instant>,
    pub late_total: u64,
    pub stalls_total: u64,
    pub unpresented_total: u64,
    /// 画面のリフレッシュレート(Hz)。わからなければ 0(中央値の間隔から判断する)
    pub refresh_hz: f64,
    last_start: Option<Instant>,
    last_log: Instant,
    cache: (Instant, Summary),
}

impl Perf {
    pub fn new() -> Perf {
        let now = Instant::now();
        Perf {
            samples: VecDeque::new(),
            late: VecDeque::new(),
            stalls: VecDeque::new(),
            unpresented: VecDeque::new(),
            late_total: 0,
            stalls_total: 0,
            unpresented_total: 0,
            refresh_hz: 0.0,
            last_start: None,
            last_log: now,
            cache: (now - Duration::from_secs(5), Summary::default()),
        }
    }

    fn prune(&mut self, now: Instant) {
        while self.samples.front().is_some_and(|s| now.duration_since(s.at) > WINDOW) {
            self.samples.pop_front();
        }
        for q in [&mut self.late, &mut self.stalls, &mut self.unpresented] {
            while q.front().is_some_and(|t| now.duration_since(*t) > WINDOW) {
                q.pop_front();
            }
        }
    }

    /// 間に合わなかったとみなす間隔(ms)。リフレッシュの 1.5 倍
    fn late_ms(&self) -> f64 {
        if self.refresh_hz > 1.0 {
            1.5 * 1000.0 / self.refresh_hz
        } else {
            // わからなければ 60 Hz とみなす
            25.0
        }
    }

    /// フレームの終わりに呼ぶ。start = このフレームの始まり
    pub fn frame(&mut self, start: Instant, work_ms: f64, wait_ms: f64, presented: bool) {
        let interval_ms = match self.last_start {
            Some(t) => start.duration_since(t).as_secs_f64() * 1000.0,
            None => 0.0,
        };
        self.last_start = Some(start);
        let now = Instant::now();
        if interval_ms > 0.0 {
            if interval_ms > self.late_ms() {
                self.late_total += 1;
                self.late.push_back(now);
            }
            self.samples.push_back(Sample { at: now, interval_ms: interval_ms as f32, work_ms: work_ms as f32, wait_ms: wait_ms as f32 });
        }
        if !presented {
            self.unpresented_total += 1;
            self.unpresented.push_back(now);
        }
        self.prune(now);
    }

    /// デコードが間に合わず、同じ絵を出した(動画の 1 フレーム分)
    pub fn stall(&mut self) {
        self.stalls_total += 1;
        self.stalls.push_back(Instant::now());
    }

    /// 直近 10 秒のまとめ(0.5 秒ごとに計算し直す)
    pub fn summary(&mut self) -> Summary {
        let now = Instant::now();
        if now.duration_since(self.cache.0) < Duration::from_millis(500) {
            return self.cache.1;
        }
        self.prune(now);
        let s = Summary {
            frames: self.samples.len(),
            interval: stat(self.samples.iter().map(|s| s.interval_ms).collect()),
            work: stat(self.samples.iter().map(|s| s.work_ms).collect()),
            wait: stat(self.samples.iter().map(|s| s.wait_ms).collect()),
            late: self.late.len(),
            stalls: self.stalls.len(),
            unpresented: self.unpresented.len(),
        };
        self.cache = (now, s);
        s
    }

    /// state.output に足す項目(任意の項目。知らない UI は無視する)
    pub fn json(&mut self) -> Value {
        let s = self.summary();
        let r = |x: f64| (x * 100.0).round() / 100.0;
        json!({
            "frame_ms_p50": r(s.interval.p50), "frame_ms_p95": r(s.interval.p95), "frame_ms_max": r(s.interval.max),
            "work_ms_p50": r(s.work.p50), "work_ms_p95": r(s.work.p95), "work_ms_max": r(s.work.max),
            "wait_ms_p50": r(s.wait.p50), "wait_ms_p95": r(s.wait.p95),
            "late_frames": self.late_total, "late_frames_10s": s.late,
            "decode_stalls": self.stalls_total, "decode_stalls_10s": s.stalls,
            "unpresented_10s": s.unpresented,
            "refresh_hz": r(self.refresh_hz),
        })
    }

    /// 10 秒ごとに標準エラーへ 1 行
    pub fn maybe_log(&mut self, extra: &str) {
        if self.last_log.elapsed() < WINDOW {
            return;
        }
        self.last_log = Instant::now();
        self.cache.0 = Instant::now() - Duration::from_secs(5);
        let s = self.summary();
        let fps = if s.interval.p50 > 0.0 { s.frames as f64 / WINDOW.as_secs_f64() } else { 0.0 };
        eprintln!(
            "計測(直近10秒): 描画 {} 回({:.1} fps)・間隔 中央 {:.2} / 95% {:.2} / 最大 {:.1} ms・処理 中央 {:.2} / 95% {:.2} / 最大 {:.1} ms・表示の待ち 中央 {:.2} / 95% {:.2} ms・間に合わない {} 回(計 {})・デコード待ち {} 回(計 {})・画面に出せず {} 回{}",
            s.frames, fps, s.interval.p50, s.interval.p95, s.interval.max, s.work.p50, s.work.p95, s.work.max, s.wait.p50, s.wait.p95, s.late, self.late_total, s.stalls, self.stalls_total, s.unpresented, extra
        );
    }
}

/// デコードの遅れを、動画の 1 フレームごとに 1 回として数えるための印
#[derive(Default, Clone, Copy)]
pub struct StallMark {
    next_at: f64,
}

impl StallMark {
    /// behind = いま出すべき絵がまだデコードされていない。fd_wall = 動画の 1 フレームの長さ(実時間の秒)。
    /// 数えるべきなら true
    pub fn check(&mut self, behind: bool, now: f64, fd_wall: f64) -> bool {
        if !behind {
            self.next_at = 0.0;
            return false;
        }
        if now >= self.next_at {
            self.next_at = now + fd_wall.clamp(0.005, 0.5);
            return true;
        }
        false
    }
}
