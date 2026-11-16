//! 012 B:マスターテンポ(docs/architecture/control-protocol.md の「追加 v1.1」)。
//!
//! 時計は「音の時刻」(マイクに入った時刻 = 照合の `epoch` と同じ UNIX 秒)で持つ:beat(t) = b0 + (t - t0) * bpm / 60。
//! 出力(切り替え・state)は遅延補正をかけた beat(now + latency) を使う(映像と同じ向き)。
//!
//! - 止めない・飛ばさない:BPM を変えるときは、いまの拍の位置を保ったまま傾きだけ変える。
//!   位相の補正は少しずつかける(1 秒あたりの量に上限。拍の数は戻らない)
//! - auto:確信度が足りる解析の値に寄せる。BPM はなめらかに(時定数 `BPM_TAU`)、位相は上限つきで。
//!   いまの BPM から 4% 以上違う値が 2 回続いたら(曲が変わった)、BPM をその値にし、位相を速く(数拍で)寄せる
//! - hold:解析の値が `hold_sec` 来ない(または確信度が低い)間は、最後のテンポのまま進める
//! - manual:タップ・補正・指定。解析の値では上書きしない

/// 解析の値(照合の行の `tempo`)
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub bpm: f64,
    pub beat_epoch: f64,
    pub conf: f64,
    /// 受け取った時刻(UNIX 秒)
    pub at: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Auto,
    Hold,
    Manual,
}

impl Src {
    pub fn name(self) -> &'static str {
        match self {
            Src::Auto => "auto",
            Src::Hold => "hold",
            Src::Manual => "manual",
        }
    }
}

const BPM_MIN: f64 = 30.0;
const BPM_MAX: f64 = 300.0;
/// 解析の BPM に寄せる時定数(秒)
const BPM_TAU: f64 = 2.0;
/// これより違えば「曲が変わった」とみなす候補(相対)
const BIG_REL: f64 = 0.025;
/// 位相のずれがこれより大きい値が 2 回続いたら、速く寄せる(BPM が近い曲に変わったとき)
const BIG_PHASE: f64 = 0.2;
/// ふだんの位相の補正:時定数(秒)と、1 秒あたりの上限(拍)
const PHASE_TAU: f64 = 1.5;
const PHASE_RATE: f64 = 0.15;
/// 速く寄せるとき(曲が変わった・タップ・合わせ直し)
const FAST_TAU: f64 = 0.25;
const FAST_RATE: f64 = 1.5;
const FAST_SEC: f64 = 3.0;
/// タップ:この間隔より空いたら数え直す
const TAP_GAP: f64 = 2.0;

fn wrap(x: f64, g: f64) -> f64 {
    x - g * (x / g).round()
}

pub struct Tempo {
    t0: f64,
    b0: f64,
    pub bpm: f64,
    manual: bool,
    /// 倍・半分(auto のとき、解析の値にかける)
    pub scale: f64,
    /// まだかけていない位相の補正(拍)
    corr: f64,
    fast_until: f64,
    /// 最後に届いた解析の値(確信度に関係なく。state の detected_* 用)
    pub last: Option<Reading>,
    /// 最後に使えた解析の値を受け取った時刻
    used_at: Option<f64>,
    /// 大きく違う値の候補(BPM、続いた回数)
    big: Option<(f64, u32)>,
    /// 次の値は候補の確かめなしで使う(tempo_auto の直後・起動直後)
    trust_next: bool,
    /// 位相のずれが大きい値が続いた回数
    far_n: u32,
    taps: Vec<f64>,
    /// 拍の頭の合わせ直しでずらした量(拍)。auto の解析の拍の頭からのずれ
    user_off: f64,
    pub min_conf: f64,
    pub hold_sec: f64,
    /// 解析の値ごとに標準エラーへ 1 行(--tempo-log)
    pub log: bool,
    log_t0: f64,
}

impl Tempo {
    pub fn new(now: f64, bpm: f64) -> Tempo {
        Tempo {
            t0: now,
            b0: 0.0,
            bpm: bpm.clamp(BPM_MIN, BPM_MAX),
            manual: false,
            scale: 1.0,
            corr: 0.0,
            fast_until: 0.0,
            last: None,
            used_at: None,
            big: None,
            trust_next: true,
            far_n: 0,
            taps: Vec::new(),
            user_off: 0.0,
            min_conf: 0.3,
            hold_sec: 2.0,
            log: false,
            log_t0: now,
        }
    }

    /// 音の時刻 t の拍の位置(まだかけていない補正は含まない)
    pub fn beat_at(&self, t: f64) -> f64 {
        self.b0 + (t - self.t0) * self.bpm / 60.0
    }

    /// 拍の位置 b になる音の時刻
    pub fn time_of(&self, b: f64) -> f64 {
        self.t0 + (b - self.b0) * 60.0 / self.bpm
    }

    /// いまの拍の位置を保ったまま BPM を変える
    fn rebpm(&mut self, now: f64, bpm: f64) {
        self.b0 = self.beat_at(now);
        self.t0 = now;
        self.bpm = bpm.clamp(BPM_MIN, BPM_MAX);
    }

    pub fn source(&self, now: f64) -> Src {
        if self.manual {
            Src::Manual
        } else if self.used_at.is_some_and(|t| now - t <= self.hold_sec) {
            Src::Auto
        } else {
            Src::Hold
        }
    }

    /// 毎フレーム:位相の補正を少しずつかける
    pub fn tick(&mut self, now: f64, dt: f64) {
        if self.corr == 0.0 || dt <= 0.0 {
            return;
        }
        let fast = now < self.fast_until;
        let (tau, rate) = if fast { (FAST_TAU, FAST_RATE) } else { (PHASE_TAU, PHASE_RATE) };
        // 拍の数が戻らないよう、上限は拍の速さの半分まで
        let cap = (rate * dt).min(0.5 * self.bpm / 60.0 * dt);
        let mut step = self.corr * (dt / tau).min(1.0);
        step = step.clamp(-cap, cap);
        if (self.corr - step).abs() < 1e-6 {
            step = self.corr;
        }
        self.b0 += step;
        self.corr -= step;
    }

    /// 解析の値が届いた
    pub fn reading(&mut self, r: Reading, now: f64) {
        if !(r.bpm.is_finite() && r.beat_epoch.is_finite() && r.conf.is_finite()) || r.bpm < 20.0 || r.bpm > 400.0 {
            return;
        }
        self.last = Some(r);
        if self.manual || r.conf < self.min_conf {
            return;
        }
        self.used_at = Some(now);
        let target = (r.bpm * self.scale).clamp(BPM_MIN, BPM_MAX);
        let rel = (target - self.bpm).abs() / self.bpm;
        if rel > BIG_REL && !self.trust_next {
            // 曲が変わったかもしれない:同じくらいの値が 2 回続いたら移る(1 回だけの外れ値では動かない)
            let n = match self.big {
                Some((b, n)) if (b - target).abs() / target < 0.03 => n + 1,
                _ => 1,
            };
            self.big = Some((target, n));
            if n < 2 {
                return;
            }
        }
        let jump = rel > BIG_REL || self.trust_next;
        self.trust_next = false;
        self.big = None;
        if jump {
            self.rebpm(now, target);
            self.user_off = 0.0;
            self.fast_until = now + FAST_SEC;
        } else {
            // なめらかに寄せる(届く間隔に合わせた割合)
            let gap = self.last_gap(now);
            let k = 1.0 - (-gap / BPM_TAU).exp();
            self.rebpm(now, self.bpm + (target - self.bpm) * k);
        }
        // 位相:解析の拍の頭が整数(scale < 1 なら解析の拍の格子 = scale 拍ごと)になるように
        let g = self.scale.min(1.0);
        let e = self.beat_at(r.beat_epoch) - self.user_off;
        self.corr = -wrap(e, g);
        if self.corr.abs() > BIG_PHASE {
            self.far_n += 1;
            if self.far_n >= 2 {
                self.fast_until = self.fast_until.max(now + 1.0);
            }
        } else {
            self.far_n = 0;
        }
        if self.log {
            eprintln!(
                "テンポ [{:7.2}s] 解析 {:.2} BPM(確信度 {:.2}) → {:.3} BPM{}・拍の頭のずれ {:+.3} 拍({:+.1} ms)",
                now - self.log_t0,
                r.bpm,
                r.conf,
                self.bpm,
                if jump { "(移った)" } else if now < self.fast_until { "(速く寄せる)" } else { "" },
                -self.corr,
                -self.corr * 60000.0 / self.bpm
            );
        }
    }

    fn last_gap(&mut self, _now: f64) -> f64 {
        // 解析の値は照合の行ごと(約 0.5 秒)。間隔は決め打ちでよい
        0.5
    }

    /// タップ(t = 受け取った時刻)
    pub fn tap(&mut self, t: f64, now: f64) -> bool {
        if self.taps.last().is_some_and(|&l| t - l > TAP_GAP || t <= l) {
            self.taps.clear();
        }
        // 間隔が前までの平均から大きく外れたら、最後の 1 つからやり直す
        if self.taps.len() >= 2 {
            let n = self.taps.len();
            let mean = (self.taps[n - 1] - self.taps[0]) / (n - 1) as f64;
            let d = t - self.taps[n - 1];
            if (d - mean).abs() > 0.35 * mean {
                let l = self.taps[n - 1];
                self.taps.clear();
                self.taps.push(l);
            }
        }
        self.taps.push(t);
        if self.taps.len() > 8 {
            self.taps.remove(0);
        }
        let n = self.taps.len();
        if n < 2 {
            return false;
        }
        // 最小二乗:t_i = a + i * p
        let nf = n as f64;
        let mi = (nf - 1.0) / 2.0;
        let mt = self.taps.iter().sum::<f64>() / nf;
        let (mut sxy, mut sxx) = (0.0, 0.0);
        for (i, &ti) in self.taps.iter().enumerate() {
            let x = i as f64 - mi;
            sxy += x * (ti - mt);
            sxx += x * x;
        }
        let p = sxy / sxx;
        if !(p > 60.0 / BPM_MAX && p < 60.0 / BPM_MIN) {
            return false;
        }
        let last_fit = mt + (nf - 1.0 - mi) * p;
        self.manual = true;
        self.big = None;
        self.rebpm(now, 60.0 / p);
        self.corr = -wrap(self.beat_at(last_fit), 1.0);
        self.fast_until = now + FAST_SEC;
        true
    }

    pub fn adjust(&mut self, now: f64, delta: f64) {
        self.manual = true;
        self.rebpm(now, self.bpm + delta);
    }

    pub fn set_bpm(&mut self, now: f64, bpm: f64) {
        self.manual = true;
        self.rebpm(now, bpm);
    }

    /// 倍・半分。auto のまま、以後の解析の値にも同じ倍率をかける(manual なら BPM だけ変える)
    pub fn scale_by(&mut self, now: f64, f: f64) {
        if !self.manual {
            let s = (self.scale * f).clamp(0.25, 4.0);
            let f2 = s / self.scale;
            self.scale = s;
            self.rebpm(now, self.bpm * f2);
        } else {
            self.rebpm(now, self.bpm * f);
        }
        self.big = None;
    }

    /// 音の時刻 t を拍の頭にする。BPM は変えない。auto なら、以後の解析の値にもこのずれを保つ
    pub fn resync(&mut self, t: f64, now: f64) {
        let eps = wrap(self.beat_at(t) + self.corr, 1.0);
        self.corr -= eps;
        // 合わせたあとの時計で、最後の解析の拍の頭がどこにあるか
        if let Some(r) = self.last {
            let g = self.scale.min(1.0);
            self.user_off = wrap(self.beat_at(r.beat_epoch) + self.corr, g);
        }
        self.fast_until = now + FAST_SEC;
    }

    /// 自動に戻す(倍率は 1 に)
    pub fn auto(&mut self, now: f64) {
        self.manual = false;
        self.scale = 1.0;
        self.user_off = 0.0;
        self.taps.clear();
        self.big = None;
        self.trust_next = true;
        // 最近の値があれば、すぐ寄せる
        if let Some(r) = self.last.filter(|r| now - r.at <= self.hold_sec) {
            self.reading(r, now);
        }
    }
}

/// --test-bpm:照合の行に tempo がないとき、決まった BPM の解析値が届いたことにする。
/// "128" または "128,140@20"(20 秒から 140)。jitter_ms で拍の頭の時刻をばらつかせる
pub struct TestTempo {
    segs: Vec<(f64, f64)>,
    t_start: f64,
    next_at: f64,
    jitter_ms: f64,
    n: u64,
}

impl TestTempo {
    pub fn parse(s: &str, jitter_ms: f64, now: f64) -> Result<TestTempo, String> {
        let mut segs = Vec::new();
        for p in s.split(',') {
            let (b, at) = match p.split_once('@') {
                Some((b, at)) => (b, at.trim().parse::<f64>().map_err(|_| format!("--test-bpm: {p}"))?),
                None => (p, 0.0),
            };
            let b: f64 = b.trim().parse().map_err(|_| format!("--test-bpm: {p}"))?;
            if !(20.0..=400.0).contains(&b) {
                return Err(format!("--test-bpm: {b}"));
            }
            segs.push((at, b));
        }
        segs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        Ok(TestTempo { segs, t_start: now, next_at: now, jitter_ms, n: 0 })
    }

    /// 0.5 秒ごとに 1 つ
    pub fn poll(&mut self, now: f64) -> Option<Reading> {
        if now < self.next_at {
            return None;
        }
        self.next_at = now + 0.5;
        self.n += 1;
        let el = now - self.t_start;
        let &(s0, bpm) = self.segs.iter().rev().find(|(a, _)| *a <= el).unwrap_or(&self.segs[0]);
        let ts = self.t_start + s0.max(0.0);
        let p = 60.0 / bpm;
        // 少し前(50 ms)までに入った最後の拍の頭
        let k = ((now - 0.05 - ts) / p).floor();
        // 決まった乱れ(再現できるように)
        let r = ((self.n.wrapping_mul(2654435761) % 1000) as f64 / 1000.0) * 2.0 - 1.0;
        let be = ts + k * p + r * self.jitter_ms / 1000.0;
        let bj = bpm * (1.0 + r * self.jitter_ms / 1000.0 * 0.05);
        Some(Reading { bpm: bj, beat_epoch: be, conf: 0.9, at: now })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &mut Tempo, from: f64, to: f64, dt: f64, mut f: impl FnMut(&mut Tempo, f64)) {
        let mut now = from;
        while now < to {
            f(t, now);
            t.tick(now, dt);
            now += dt;
        }
    }

    #[test]
    fn locks_to_reading_and_monotonic() {
        let mut t = Tempo::new(1000.0, 120.0);
        let mut last_b = f64::MIN;
        let mut next = 1000.0;
        run(&mut t, 1000.0, 1020.0, 1.0 / 165.0, |t, now| {
            if now >= next {
                next += 0.5;
                // 128 BPM、拍の頭は 1000.1 + k * p
                let p = 60.0 / 128.0;
                let k = ((now - 1000.1) / p).floor();
                t.reading(Reading { bpm: 128.0, beat_epoch: 1000.1 + k * p, conf: 0.9, at: now }, now);
            }
            let b = t.beat_at(now);
            assert!(b >= last_b - 1e-9, "拍が戻った {b} < {last_b}");
            last_b = b;
        });
        assert!((t.bpm - 128.0).abs() < 0.01, "bpm {}", t.bpm);
        let e = wrap(t.beat_at(1000.1 + 30.0 * 60.0 / 128.0), 1.0);
        assert!(e.abs() < 0.01, "位相 {e}");
        assert_eq!(t.source(1020.0), Src::Auto);
        assert_eq!(t.source(1023.0), Src::Hold);
    }

    #[test]
    fn single_outlier_ignored() {
        let mut t = Tempo::new(0.0, 128.0);
        t.reading(Reading { bpm: 128.0, beat_epoch: 0.0, conf: 0.9, at: 0.0 }, 0.0);
        t.reading(Reading { bpm: 150.0, beat_epoch: 0.0, conf: 0.9, at: 0.5 }, 0.5);
        assert!((t.bpm - 128.0).abs() < 0.5);
        t.reading(Reading { bpm: 128.0, beat_epoch: 0.0, conf: 0.9, at: 1.0 }, 1.0);
        t.reading(Reading { bpm: 150.0, beat_epoch: 0.0, conf: 0.9, at: 1.5 }, 1.5);
        t.reading(Reading { bpm: 150.2, beat_epoch: 0.0, conf: 0.9, at: 2.0 }, 2.0);
        assert!((t.bpm - 150.2).abs() < 0.01);
    }

    #[test]
    fn tap_sets_manual() {
        let mut t = Tempo::new(0.0, 120.0);
        for i in 0..4 {
            t.tap(10.0 + i as f64 * 0.5, 10.0 + i as f64 * 0.5);
        }
        assert!((t.bpm - 120.0).abs() < 0.01);
        assert_eq!(t.source(12.0), Src::Manual);
        t.reading(Reading { bpm: 140.0, beat_epoch: 0.0, conf: 0.9, at: 12.0 }, 12.0);
        t.reading(Reading { bpm: 140.0, beat_epoch: 0.0, conf: 0.9, at: 12.5 }, 12.5);
        assert!((t.bpm - 120.0).abs() < 0.01);
        t.auto(12.6);
        assert!((t.bpm - 140.0).abs() < 0.01);
    }

    #[test]
    fn resync_offset_kept_in_auto() {
        let mut t = Tempo::new(0.0, 128.0);
        let p = 60.0 / 128.0;
        let feed = |t: &mut Tempo, from: f64, to: f64| {
            let mut now = from;
            let mut next = from;
            while now < to {
                if now >= next {
                    next += 0.5;
                    let k = (now / p).floor();
                    t.reading(Reading { bpm: 128.0, beat_epoch: k * p, conf: 0.9, at: now }, now);
                }
                t.tick(now, 0.01);
                now += 0.01;
            }
        };
        feed(&mut t, 0.0, 5.0);
        assert!(wrap(t.beat_at(10.0 * p), 1.0).abs() < 0.01);
        // 解析の拍の頭から 0.3 拍ずれた所で合わせ直す。以後の解析の値でも戻らない
        t.resync(11.3 * p, 11.3 * p);
        feed(&mut t, 11.3 * p, 15.0);
        let e = wrap(t.beat_at(30.3 * p), 1.0);
        assert!(e.abs() < 0.02, "合わせ直しが戻った {e}");
        assert_eq!(t.source(15.0), Src::Auto);
        t.auto(15.0);
        feed(&mut t, 15.0, 22.0);
        assert!(wrap(t.beat_at(45.0 * p), 1.0).abs() < 0.02);
    }

    #[test]
    fn half_scale_does_not_flip() {
        let mut t = Tempo::new(0.0, 128.0);
        let p = 60.0 / 128.0;
        t.reading(Reading { bpm: 128.0, beat_epoch: 0.0, conf: 0.9, at: 0.0 }, 0.0);
        t.scale_by(0.0, 0.5);
        assert!((t.bpm - 64.0).abs() < 0.01);
        let mut now = 0.0;
        for i in 1..40 {
            // 解析の拍の頭は 1 拍ずつ進む(マスターでは 0.5 拍ずつ)
            let be = i as f64 * p;
            now = be + 0.02;
            t.reading(Reading { bpm: 128.0, beat_epoch: be, conf: 0.9, at: now }, now);
            assert!(t.corr.abs() < 0.05, "corr {}", t.corr);
            for _ in 0..10 {
                t.tick(now, 0.05);
            }
        }
        let _ = now;
    }
}
