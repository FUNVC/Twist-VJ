//! テンポの解析: 16 kHz モノラルの音を塊で受け取り、BPM・拍の頭の位置・確信度を出す。先の音は覗かない。
//!
//! 方式(軽さと値の安定を優先した、古典的な作り)
//! 1. 立ち上がりの強さ: 512 点のハン窓・10 ms 刻みの FFT の振幅を対数で縮め、前のフレームから増えた分の和
//!    (スペクトルフラックス)。直近 1 秒の平均を引いて、ゆっくりした音量の変化を消す。
//! 2. 自己相関: 1 の値の自己相関を、時定数 4 秒で古い分を忘れながら 1 フレームごとに足し込む(遅れ 0〜4.2 秒)。
//! 3. BPM の候補: 70〜180 BPM の各値について、1〜4 拍ぶんの遅れの自己相関の和に、120 BPM 付近を好む重み
//!    (対数で正規分布)をかけた点数。いまの BPM の近く(±4%)は細かく探し直して追い、遠い値(倍・半分も含む)は
//!    いまの値よりはっきり強い状態が 1.5 秒続いたときだけ乗り換える(拍ごとの映像が飛ばないように)。
//! 4. 拍の頭: いまの周期の櫛(直近 4 秒、新しいほど重い)を立ち上がりの強さに当て、最も合う位相を測る。
//!    その測定に、これまでの拍の列を少しずつ寄せる(位相のふらつきを抑える)。
//! 5. 確信度: 自己相関の山の高さ(いまの BPM の点数 ÷ 遅れ 0 の値)。無音、乗り換えの途中では下げる。
//!
//! 位置はすべて「push した通しのサンプル番号」(f64)で返す。呼ぶ側が自分の時計(epoch)に直す。

use crate::dsp::{hanning, Fft};
use crate::peaks::SR;

const WIN: usize = 512;
const HOP: usize = 160; // 10 ms
const FPS: f64 = SR as f64 / HOP as f64; // 100
/// 使う帯域の上限のビン(128 = 4 kHz。それより上はハイハットが強く、拍の頭が裏に寄りやすかったので使わない)
const NBIN: usize = 128;
/// 低域の帯域の上限のビン(6 = 190 Hz)
const LOW_BINS: usize = 6;
const NB: usize = 2;
/// 低域(キック)・中域(190 Hz〜4 kHz)の重み。拍の頭をキックに寄せ、話し声の影響を減らす。
/// 中域を重くすると確信度の高い行は増えるが、2/3 倍・倍の取り違えも増えた(テスト音声 3 本で比べて決めた)
const BAND_W: [f64; NB] = [1.0, 0.5];
const MAXLAG: usize = 420; // 4.2 秒
const ACF_TAU: f64 = 4.0; // 自己相関の忘れ方の時定数 [s]
const MEAN_FRAMES: usize = 100; // 引く平均の長さ(1 秒)
const COMB_SEC: f64 = 4.0;
const BPM_MIN: f64 = 70.0;
const BPM_MAX: f64 = 180.0;
const PRIOR_CENTER: f64 = 120.0;
const PRIOR_SIGMA_OCT: f64 = 0.6;
/// 新しい BPM に決める・乗り換えるのに要る周期性の強さ(自己相関の山 ÷ 遅れ 0)
const Q_SWITCH: f64 = 0.06;
/// これより弱いときは BPM を動かさず、確信度 0
const Q_FOLLOW: f64 = 0.03;
/// 拍の頭の測定が、いまの拍の列からこれ以内(周期に対する比)なら少しずつ寄せる
const PHASE_NEAR: f64 = 0.12;
/// それより遠い測定が、同じずれで何回続いたら移るか(0.5 秒ごとの推定で 3 秒)
const PHASE_VOTES: u32 = 6;
/// フレームの中心から、実際の打撃の時刻までのずれ [フレーム](合成した打楽器の音で合わせた)
const ONSET_OFFSET_FRAMES: f64 = 0.0;

/// ある時点の解析の結果
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempoEstimate {
    /// BPM(70〜180)
    pub bpm: f64,
    /// 拍の頭の 1 つの位置(通しのサンプル番号。push した最後のサンプル以前で、最も新しいもの)
    pub beat_sample: f64,
    /// 0〜1
    pub conf: f64,
}

pub struct TempoTracker {
    fft: Fft,
    window: Vec<f32>,
    /// まだフレームにしていない音(先頭が buf_start 番目のサンプル)
    buf: Vec<f32>,
    buf_start: u64,
    samples_in: u64,
    mag: Vec<f32>,
    prev_log: Vec<f32>,
    n_frames: u64,
    /// 立ち上がりの強さ(平均を引く前)の直近 MEAN_FRAMES
    raw_hist: [Vec<f32>; NB],
    raw_sum: [f64; NB],
    scale: [f64; NB],
    /// 平均を引いた値の輪(長さ RING)
    env: Vec<f32>,
    acf: Vec<f64>,
    lambda: f64,
    /// 直近 1 秒の音の二乗の和(無音の判定)
    /// 直近の塊ごとの (長さ [s], 二乗の和 / SR)(無音の判定。合わせて 1 秒ぶん)
    level: std::collections::VecDeque<(f64, f64)>,
    // 追う状態
    bpm: Option<f64>,
    beat_ref: Option<f64>,
    vote_bpm: f64,
    votes: u32,
    lock_votes: u32,
    lock_bpm: f64,
    silent_sec: f64,
    last_q: f64,
    phase_votes: u32,
    phase_vote_err: f64,
}

const RING: usize = 512; // MAXLAG と櫛の長さ(400)より長い 2 のべき

impl Default for TempoTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TempoTracker {
    pub fn new() -> Self {
        Self {
            fft: Fft::new(WIN),
            window: hanning(WIN),
            buf: Vec::new(),
            buf_start: 0,
            samples_in: 0,
            mag: vec![0.0; WIN / 2 + 1],
            prev_log: vec![0.0; NBIN],
            n_frames: 0,
            raw_hist: std::array::from_fn(|_| vec![0.0; MEAN_FRAMES]),
            raw_sum: [0.0; NB],
            scale: [0.0; NB],
            env: vec![0.0; RING],
            acf: vec![0.0; MAXLAG + 1],
            lambda: (-1.0 / (ACF_TAU * FPS)).exp(),
            level: std::collections::VecDeque::new(),
            bpm: None,
            beat_ref: None,
            vote_bpm: 0.0,
            votes: 0,
            lock_votes: 0,
            lock_bpm: 0.0,
            silent_sec: 0.0,
            last_q: 0.0,
            phase_votes: 0,
            phase_vote_err: 0.0,
        }
    }

    /// 直近の推定での、自己相関の山の高さ(確信度の元の値。調整・確認用)
    pub fn last_quality(&self) -> f64 {
        self.last_q
    }

    /// これまでに push したサンプル数
    pub fn samples_in(&self) -> u64 {
        self.samples_in
    }

    /// 音を足し、push した最後のサンプルの時点での推定を返す(まだ決まらない・長い無音のあとは None)。
    /// 塊の長さは任意だが、0.5 秒ごとを想定している(推定は呼ぶたびに 1 回。BPM の乗り換えや拍の位置の移り直しは、
    /// 呼んだ回数で「何回続いたか」を数えるので、塊が短いと早く、長いと遅く動く)。
    pub fn push(&mut self, x: &[f32]) -> Option<TempoEstimate> {
        self.buf.extend_from_slice(x);
        self.samples_in += x.len() as u64;
        // 音量
        let mut e = 0.0f64;
        for &v in x {
            e += (v as f64) * (v as f64);
        }
        let dur = x.len() as f64 / SR as f64;
        if !x.is_empty() {
            self.level.push_front((dur, e / SR as f64));
            let mut acc = 0.0;
            let mut keep = 0;
            for &(d, _) in &self.level {
                keep += 1;
                acc += d;
                if acc >= 1.0 {
                    break;
                }
            }
            self.level.truncate(keep);
        }
        // フレーム
        let mut off = 0usize;
        while off + WIN <= self.buf.len() {
            self.frame(off);
            off += HOP;
        }
        self.buf.drain(..off);
        self.buf_start += off as u64;
        self.estimate(dur)
    }

    fn frame(&mut self, off: usize) {
        let mut w = [0.0f32; WIN];
        for i in 0..WIN {
            w[i] = self.buf[off + i] * self.window[i];
        }
        self.fft.magnitude(&w, &mut self.mag);
        // 低域(キック。〜190 Hz)と全体の 2 つの帯域のフラックス
        let mut flux = [0.0f32; NB];
        for k in 1..NBIN {
            let l = (1.0 + 10.0 * self.mag[k]).ln();
            let d = l - self.prev_log[k];
            if d > 0.0 {
                let b = if k <= LOW_BINS { 0 } else { 1 };
                flux[b] += d;
            }
            self.prev_log[k] = l;
        }
        let i = (self.n_frames as usize) % MEAN_FRAMES;
        let filled = (self.n_frames as usize + 1).min(MEAN_FRAMES);
        let a = 1.0 / (ACF_TAU * FPS);
        let mut v = 0.0;
        for b in 0..NB {
            let raw = flux[b] as f64;
            self.raw_sum[b] += raw - self.raw_hist[b][i] as f64;
            self.raw_hist[b][i] = raw as f32;
            let d = raw - self.raw_sum[b] / filled as f64;
            // 帯域ごとに大きさをそろえる(平均絶対偏差で割る)
            self.scale[b] += a * (d.abs() - self.scale[b]);
            if self.scale[b] > 1e-9 {
                v += BAND_W[b] * d / self.scale[b];
            }
        }
        let t = self.n_frames as usize;
        self.env[t % RING] = v as f32;
        // 自己相関(最初の MAXLAG フレームは過去がないので 0 として足す)
        let lam = self.lambda;
        for l in 0..=MAXLAG.min(t) {
            self.acf[l] = lam * self.acf[l] + v * self.env[(t - l) % RING] as f64;
        }
        for a in self.acf.iter_mut().skip(t + 1) {
            *a *= lam;
        }
        self.n_frames += 1;
    }

    /// 遅れ x(フレーム、小数)の自己相関
    fn r(&self, x: f64) -> f64 {
        if x < 0.0 || x >= MAXLAG as f64 {
            return 0.0;
        }
        let i = x.floor() as usize;
        let f = x - i as f64;
        self.acf[i] * (1.0 - f) + self.acf[i + 1] * f
    }

    /// 1〜kmax 拍の遅れの自己相関の平均(遅れが MAXLAG を超える分は使わない)
    fn score(&self, bpm: f64, kmax: usize) -> f64 {
        let l = 60.0 * FPS / bpm;
        let mut s = 0.0;
        let mut n = 0;
        for k in 1..=kmax {
            let x = k as f64 * l;
            if x >= MAXLAG as f64 - 1.0 {
                break;
            }
            s += self.r(x);
            n += 1;
        }
        if n == 0 { 0.0 } else { s / n as f64 }
    }

    fn prior(bpm: f64) -> f64 {
        let o = (bpm / PRIOR_CENTER).log2() / PRIOR_SIGMA_OCT;
        (-0.5 * o * o).exp()
    }

    /// center の ±rel を細かく探して、点数が最大の BPM と点数(多くの拍で細かく)
    fn refine(&self, center: f64, rel: f64) -> (f64, f64) {
        let lo = (center * (1.0 - rel)).max(BPM_MIN * 0.97);
        let hi = (center * (1.0 + rel)).min(BPM_MAX * 1.03);
        let mut best = (center, f64::MIN);
        let mut b = lo;
        while b <= hi {
            let s = self.score(b, 16);
            if s > best.1 {
                best = (b, s);
            }
            b += 0.05;
        }
        best
    }

    /// 立ち上がりの強さ(負は 0)の、フレーム位置 x(小数)の値
    fn env_pos(&self, x: f64) -> f64 {
        let t = self.n_frames as f64 - 1.0;
        if x < 0.0 || x > t || t - x > (RING - 2) as f64 {
            return 0.0;
        }
        let i = x.floor() as usize;
        let f = x - i as f64;
        let a = self.env[i % RING].max(0.0) as f64;
        let b = self.env[(i + 1) % RING].max(0.0) as f64;
        a * (1.0 - f) + b * f
    }

    /// 周期 p(フレーム)の櫛で、最新の拍の頭のフレーム位置を測る
    fn measure_phase(&self, p: f64) -> Option<f64> {
        let last = self.n_frames as f64 - 1.0;
        let nk = ((COMB_SEC * FPS) / p).floor() as usize;
        if nk < 2 || self.n_frames < (p * 2.0) as u64 {
            return None;
        }
        let mut best = (0.0, f64::MIN);
        let mut phi = 0.0;
        while phi < p {
            let mut s = 0.0;
            let mut w = 1.0;
            for k in 0..nk {
                s += w * self.env_pos(last - phi - k as f64 * p);
                w *= 0.85;
            }
            if s > best.1 {
                best = (phi, s);
            }
            phi += 0.5;
        }
        Some(last - best.0)
    }

    fn frame_to_sample(f: f64) -> f64 {
        f * HOP as f64 + WIN as f64 / 2.0 + ONSET_OFFSET_FRAMES * HOP as f64
    }

    fn estimate(&mut self, dur: f64) -> Option<TempoEstimate> {
        // 無音の判定(ならした二乗の平均が -60 dBFS 未満)
        let (ld, le) = self.level.iter().fold((0.0, 0.0), |(a, b), &(d, e)| (a + d, b + e));
        let silent = ld <= 0.0 || le / ld < 1e-6;
        if silent {
            self.silent_sec += dur;
        } else {
            self.silent_sec = 0.0;
        }
        if self.silent_sec > 10.0 {
            // 長い無音: 忘れて、次の音楽で決め直す
            self.bpm = None;
            self.beat_ref = None;
            self.lock_votes = 0;
            self.votes = 0;
        }
        if self.n_frames < (3.0 * FPS) as u64 {
            return None;
        }
        let r0 = self.acf[0].max(1e-12);
        // 範囲全体で、重みをかけた点数が最大の BPM
        let mut g = (0.0, f64::MIN, 0.0);
        let mut b = BPM_MIN;
        while b <= BPM_MAX {
            let s = self.score(b, 4);
            let w = s * Self::prior(b);
            if w > g.1 {
                g = (b, w, s);
            }
            b += 0.25;
        }
        let (gb, _) = self.refine(g.0, 0.01);
        let gs = self.score(gb, 4);
        let gw = gs * Self::prior(gb);
        // 新しい値に決める・乗り換えるのは、その値の周期性がはっきりしているときだけ(話し声や雑音で動かさない)
        let g_clear = !silent && gs / r0 >= Q_SWITCH;

        let cur = match self.bpm {
            None => {
                // 決まるまで: 同じ値(±2%)が 3 回続いたら決める
                if g_clear && self.lock_votes > 0 && (gb / self.lock_bpm - 1.0).abs() < 0.02 {
                    self.lock_votes += 1;
                } else {
                    self.lock_votes = if g_clear { 1 } else { 0 };
                }
                self.lock_bpm = gb;
                if self.lock_votes < 3 {
                    return None;
                }
                self.bpm = Some(gb);
                self.beat_ref = None;
                gb
            }
            Some(c) => c,
        };

        // いまの値の近くを追う
        let (lb, ls) = self.refine(cur, 0.04);
        let lw = self.score(lb, 4) * Self::prior(lb);
        let far = (gb / cur - 1.0).abs() > 0.04;
        let mut switching = false;
        let mut newb = cur;
        if far && gw > 1.3 * lw && g_clear {
            if self.votes > 0 && (gb / self.vote_bpm - 1.0).abs() < 0.02 {
                self.votes += 1;
            } else {
                self.votes = 1;
            }
            self.vote_bpm = gb;
            switching = true;
            if self.votes >= 3 {
                newb = gb;
                self.beat_ref = None;
                self.votes = 0;
                switching = false;
            }
        } else {
            self.votes = 0;
            // 近くの値へは、周期性の強さに応じてなめらかに寄せる(弱いときはほとんど動かさない)
            let lq = ls / r0;
            if !silent && lq > Q_FOLLOW {
                let a = 0.3 * ((lq - Q_FOLLOW) / (Q_SWITCH - Q_FOLLOW)).min(1.0);
                newb = cur + a * (lb - cur);
            }
        }
        self.bpm = Some(newb);

        // 確信度
        let q = (ls / r0).max(0.0);
        self.last_q = q;
        let mut conf = ((q - Q_FOLLOW) / 0.2).clamp(0.0, 1.0);
        if switching {
            conf *= 0.5;
        }
        if silent {
            conf = 0.0;
        }

        // 拍の頭
        let p = 60.0 * FPS / newb;
        let ps = p * HOP as f64;
        if !silent {
            if let Some(mf) = self.measure_phase(p) {
                let m = Self::frame_to_sample(mf);
                match self.beat_ref {
                    None => self.beat_ref = Some(m),
                    Some(br) => {
                        let k = ((m - br) / ps).round();
                        let pred = br + k * ps;
                        let err = (m - pred) / ps; // 周期を 1 として -0.5〜0.5
                        if err.abs() <= PHASE_NEAR {
                            // 近い: 少しずつ寄せる
                            let beta = if conf > 0.3 { 0.25 } else { 0.08 };
                            self.beat_ref = Some(pred + beta * (m - pred));
                            self.phase_votes = 0;
                        } else {
                            // 遠い(裏拍やスネアを拾った・拍の位置が本当に変わった): 同じずれが続いたときだけ移る
                            if self.phase_votes > 0 && ((err - self.phase_vote_err + 0.5).rem_euclid(1.0) - 0.5).abs() < 0.08 {
                                self.phase_votes += 1;
                            } else {
                                self.phase_votes = 1;
                            }
                            self.phase_vote_err = err;
                            if self.phase_votes >= PHASE_VOTES {
                                self.beat_ref = Some(m);
                                self.phase_votes = 0;
                            }
                        }
                    }
                }
            }
        }
        let br = self.beat_ref?;
        let end = self.samples_in as f64;
        let beat = br + ((end - br) / ps).floor() * ps;
        // 次の基準は最新の拍にしておく(周期が少しずつ変わっても外挿が短くて済む)
        self.beat_ref = Some(beat);
        Some(TempoEstimate { bpm: newb, beat_sample: beat, conf })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
        }
    }

    /// 打楽器の合成: (曲の中の時刻 [s], 種類) の列を音にする。0 = キック、1 = スネア、2 = ハイハット、3 = クリック
    fn render(hits: &[(f64, u8)], dur: f64, rng: &mut Rng) -> Vec<f32> {
        let n = (dur * SR as f64) as usize;
        let mut y = vec![0.0f32; n];
        for &(t, kind) in hits {
            let s0 = (t * SR as f64).round() as usize;
            let len = match kind {
                0 => 4000,
                1 => 3000,
                2 => 800,
                _ => 16,
            };
            for i in 0..len {
                if s0 + i >= n {
                    break;
                }
                let tt = i as f64 / SR as f64;
                let v = match kind {
                    0 => {
                        let f = 50.0 + 100.0 * (-tt * 30.0).exp();
                        (2.0 * std::f64::consts::PI * f * tt).sin() * (-tt * 12.0).exp() * 0.8
                    }
                    1 => rng.next() as f64 * (-tt * 25.0).exp() * 0.4,
                    2 => rng.next() as f64 * (-tt * 80.0).exp() * 0.15,
                    _ => 0.8,
                };
                y[s0 + i] += v as f32;
            }
        }
        y
    }

    /// 4 つ打ちのドラム(キック毎拍、スネア 2・4 拍、ハイハット 8 分の裏)。bpm_at(t) でテンポを変えられる
    fn drums(bpm_at: &dyn Fn(f64) -> f64, dur: f64, start: f64) -> Vec<(f64, u8)> {
        let mut hits = Vec::new();
        let mut t = start;
        let mut beat = 0u64;
        while t < dur {
            let p = 60.0 / bpm_at(t);
            hits.push((t, 0));
            if beat % 2 == 1 {
                hits.push((t, 1));
            }
            hits.push((t + p / 2.0, 2));
            t += p;
            beat += 1;
        }
        hits
    }

    /// 0.5 秒ずつ流して、(塊の終わりの時刻, 推定) の列
    fn run(x: &[f32]) -> Vec<(f64, Option<TempoEstimate>)> {
        let mut tr = TempoTracker::new();
        let mut out = Vec::new();
        for c in x.chunks(8000) {
            let e = tr.push(c);
            out.push((tr.samples_in() as f64 / SR as f64, e));
        }
        out
    }

    fn stats(r: &[(f64, Option<TempoEstimate>)], t0: f64, t1: f64) -> (f64, f64, f64, f64) {
        let v: Vec<f64> = r.iter().filter(|(t, _)| *t >= t0 && *t <= t1).filter_map(|(_, e)| e.map(|e| e.bpm)).collect();
        let n = v.len() as f64;
        assert!(n > 0.0, "推定がない");
        let mean = v.iter().sum::<f64>() / n;
        let mn = v.iter().cloned().fold(f64::MAX, f64::min);
        let mx = v.iter().cloned().fold(f64::MIN, f64::max);
        let cs: Vec<f64> = r.iter().filter(|(t, _)| *t >= t0 && *t <= t1).filter_map(|(_, e)| e.map(|e| e.conf)).collect();
        let c = cs.iter().sum::<f64>() / cs.len() as f64;
        (mean, mn, mx, c)
    }

    /// 拍の頭の誤差 [s](正解の拍の列との、周期で丸めた差)の最大
    fn phase_err(r: &[(f64, Option<TempoEstimate>)], t0: f64, start: f64, bpm: f64) -> f64 {
        let p = 60.0 / bpm;
        let mut worst: f64 = 0.0;
        for (t, e) in r {
            if *t < t0 {
                continue;
            }
            if let Some(e) = e {
                let bt = e.beat_sample / SR as f64;
                assert!(bt <= *t + 1e-9, "拍の頭が先の時刻");
                let d = (bt - start) / p;
                let err = (d - d.round()) * p;
                worst = worst.max(err.abs());
            }
        }
        worst
    }

    #[test]
    fn steady_drums_various_bpm() {
        for &bpm in &[95.0, 110.0, 128.0, 140.0] {
            let mut rng = Rng(12345);
            let x = render(&drums(&|_| bpm, 30.0, 0.3), 30.0, &mut rng);
            let r = run(&x);
            let (mean, mn, mx, c) = stats(&r, 10.0, 30.0);
            eprintln!("{bpm}: mean {mean:.2} min {mn:.2} max {mx:.2} conf {c:.2}");
            assert!((mean - bpm).abs() < 0.3, "{bpm}: {mean}");
            assert!(mx - mn < 0.5, "{bpm}: ふらつき {mn}〜{mx}");
            assert!(c > 0.5, "{bpm}: conf {c}");
            let pe = phase_err(&r, 10.0, 0.3, bpm);
            eprintln!("  拍の頭の誤差 最大 {:.1} ms", pe * 1000.0);
            assert!(pe < 0.025, "{bpm}: 拍の頭 {pe}");
        }
    }

    #[test]
    fn clicks_120() {
        let hits: Vec<(f64, u8)> = (0..60).map(|i| (0.25 + i as f64 * 0.5, 3)).collect();
        let x = render(&hits, 30.0, &mut Rng(1));
        let r = run(&x);
        let (mean, mn, mx, _) = stats(&r, 8.0, 30.0);
        assert!((mean - 120.0).abs() < 0.3 && mx - mn < 0.5, "{mean} {mn} {mx}");
        let pe = phase_err(&r, 8.0, 0.25, 120.0);
        eprintln!("clicks: 拍の頭の誤差 最大 {:.1} ms", pe * 1000.0);
        assert!(pe < 0.025);
    }

    #[test]
    fn tempo_step_follows() {
        // 30 秒で 120 → 127.2(+6%)。曲の変わり目と同じく、いきなり変える
        let f = |t: f64| if t < 30.0 { 120.0 } else { 127.2 };
        let x = render(&drums(&f, 60.0, 0.1), 60.0, &mut Rng(7));
        let r = run(&x);
        let (a, ..) = stats(&r, 15.0, 30.0);
        assert!((a - 120.0).abs() < 0.3, "{a}");
        // 追いつくまで(±0.5 BPM に入って、そのまま)
        let mut catch = None;
        for (t, e) in &r {
            if *t <= 30.0 {
                continue;
            }
            let ok = e.map(|e| (e.bpm - 127.2).abs() < 0.5).unwrap_or(false);
            if ok && catch.is_none() {
                catch = Some(*t);
            } else if !ok {
                catch = None;
            }
        }
        let c = catch.expect("追いつかない") - 30.0;
        eprintln!("+6%: 追いつくまで {c:.1} 秒");
        assert!(c < 8.0, "{c}");
    }

    #[test]
    fn small_tempo_step_follows() {
        let f = |t: f64| if t < 30.0 { 128.0 } else { 128.0 * 0.97 };
        let x = render(&drums(&f, 60.0, 0.1), 60.0, &mut Rng(9));
        let r = run(&x);
        let (b, mn, mx, _) = stats(&r, 40.0, 60.0);
        eprintln!("-3%: {b:.2} ({mn:.2}〜{mx:.2})");
        assert!((b - 124.16).abs() < 0.3 && mx - mn < 0.5);
    }

    #[test]
    fn noisy_drums() {
        // 白色雑音を足す(雑音の RMS がドラムの RMS と同じくらい)
        let mut rng = Rng(3);
        let mut x = render(&drums(&|_| 124.0, 40.0, 0.2), 40.0, &mut rng);
        let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt() as f32;
        for v in x.iter_mut() {
            *v += rng.next() * rms * 1.7;
        }
        let r = run(&x);
        let (m, mn, mx, c) = stats(&r, 15.0, 40.0);
        eprintln!("noisy: {m:.2} ({mn:.2}〜{mx:.2}) conf {c:.2}");
        assert!((m - 124.0).abs() < 0.4 && mx - mn < 0.6);
    }

    #[test]
    fn noise_and_silence_low_conf() {
        // 雑音だけ: 決まらないか、確信度が低い
        let mut rng = Rng(5);
        let x: Vec<f32> = (0..SR as usize * 30).map(|_| rng.next() * 0.1).collect();
        let r = run(&x);
        for (_, e) in &r {
            if let Some(e) = e {
                assert!(e.conf < 0.3, "雑音で conf {}", e.conf);
            }
        }
        // 無音: 出ない
        let r = run(&vec![0.0f32; SR as usize * 20]);
        assert!(r.iter().all(|(_, e)| e.is_none()));
        // 音楽のあとの無音: 確信度 0、BPM は保つ
        let mut x = render(&drums(&|_| 128.0, 20.0, 0.1), 20.0, &mut Rng(2));
        x.extend(vec![0.0f32; SR as usize * 5]);
        let r = run(&x);
        let last = r.last().unwrap().1.expect("無音の直後はまだ出す");
        assert_eq!(last.conf, 0.0);
        assert!((last.bpm - 128.0).abs() < 0.5);
    }

    #[test]
    fn random_hits_low_conf() {
        // 拍のない打撃(話し声の代わり): 確信度が低い
        let mut rng = Rng(11);
        let mut hits = Vec::new();
        let mut t = 0.0;
        while t < 30.0 {
            t += 0.1 + (rng.next() as f64 + 1.0) * 0.3;
            hits.push((t, 1u8));
        }
        let x = render(&hits, 30.0, &mut rng);
        let r = run(&x);
        let cs: Vec<f64> = r.iter().filter(|(t, _)| *t > 10.0).filter_map(|(_, e)| e.map(|e| e.conf)).collect();
        let m = if cs.is_empty() { 0.0 } else { cs.iter().sum::<f64>() / cs.len() as f64 };
        eprintln!("random hits: conf {m:.2}({} 個)", cs.len());
        assert!(m < 0.35, "{m}");
    }

    #[test]
    fn chunk_size_does_not_matter_much() {
        let x = render(&drums(&|_| 128.0, 20.0, 0.1), 20.0, &mut Rng(4));
        let mut tr = TempoTracker::new();
        let mut last = None;
        for c in x.chunks(1234) {
            if let Some(e) = tr.push(c) {
                last = Some(e);
            }
        }
        let e = last.unwrap();
        assert!((e.bpm - 128.0).abs() < 0.5, "{}", e.bpm);
    }
}
