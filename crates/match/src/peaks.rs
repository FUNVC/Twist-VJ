//! スペクトルのピーク抽出、ピーク対、ハッシュ(spikes/audio-match/common.py の移植)。
//!
//! - 照合用の音声は 16 kHz モノラル。STFT は n_fft=1024, hop=128(8 ms)。
//! - ピークは (フレーム番号, 対数周波数[1/3 半音単位, 実数])。周波数は放物線補間でビン以下の精度を出す。
//! - ハッシュは (アンカーの周波数, 相手との周波数差, 時間差) のピーク対。照合時の仮説(テンポ α 倍、
//!   音の高さ k ずれ)はハッシュを作る直前に当てる(照合データは 1 通りで済む)。

use std::collections::VecDeque;

use crate::dsp::{hanning, Fft};

pub const SR: u32 = 16000;
pub const N_FFT: usize = 1024;
pub const HOP: usize = 128;
pub const FRAME_SEC: f64 = HOP as f64 / SR as f64;
pub const FMIN: f64 = 120.0;
pub const FMAX: f64 = 5000.0;
/// 対数周波数の刻み(1 オクターブあたり)。36 = 1/3 半音
pub const BPO: f64 = 36.0;
/// 対数周波数の原点 [Hz]
pub const LOGF_REF: f64 = 100.0;

/// 時間方向の近傍 ±6 フレーム(±48 ms)
pub const PEAK_T: i64 = 6;
/// 周波数方向の近傍 ±8 ビン
pub const PEAK_F: usize = 8;
/// フレームの中央値より何 dB 上ならピーク候補にするか
pub const PEAK_SAL_DB: f32 = 12.0;
/// 1 フレームあたりの最大ピーク数
pub const PEAK_PER_FRAME: usize = 3;
pub const SILENCE_DB: f32 = -70.0;

/// ライブラリ側の時間差の上限 [フレーム]
pub const DT_MAX_LIB: i64 = 63;
/// 周波数差の上限 [1/3 半音]
pub const DQ_MAX: i64 = 31;
/// 想定するテンポ倍率の上限。入力側の時間差上限を DT_MAX_LIB / MAX_ALPHA にする
pub const MAX_ALPHA: f64 = 1.09;
/// int(63 / 1.09) = 57
pub const DT_MAX_QUERY: i64 = 57;
/// ハッシュのビット数(001 と同じ。q1 8 ビット + dq 6 ビット + dt 6 ビット)
pub const HASH_BITS: u32 = 20;

/// floor(FMIN * N_FFT / SR) = 7
pub const K_LO: usize = 7;
/// ceil(FMAX * N_FFT / SR) = 320
pub const K_HI: usize = 320;
/// ピーク判定に使うビンの数(K_LO..=K_HI)
const NB: usize = K_HI - K_LO + 1;
/// 保存するスペクトルの列数(前後 1 ビンずつ余分に持つ)
const NCOL: usize = NB + 2;

/// フレーム番号 → そのフレームの中心時刻 [s]
pub fn frame_to_sec(f: f64) -> f64 {
    (f * HOP as f64 + N_FFT as f64 / 2.0) / SR as f64
}

pub fn sec_to_frame(s: f64) -> f64 {
    (s * SR as f64 - N_FFT as f64 / 2.0) / HOP as f64
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Peak {
    /// フレーム番号
    pub t: i64,
    /// 対数周波数(BPO 刻み、LOGF_REF 基準)
    pub logf: f32,
    /// 顕著さ [dB]
    pub sal: f32,
}

struct Row {
    /// dB(K_LO-1 ..= K_HI+1)
    db: [f32; NCOL],
    /// 周波数方向 ±PEAK_F の最大(K_LO ..= K_HI)
    bmax: [f32; NB],
    /// K_LO..=K_HI の中央値
    med: f32,
}

/// 音声を小さな塊で受け取り、確定したピークを返す。未来の音は使わない
/// (ピークの確定には PEAK_T フレーム = 48 ms の遅れが出る)。
pub struct PeakExtractor {
    buf: Vec<f32>,
    buf_start: i64,
    next_frame: i64,
    spec: VecDeque<Box<Row>>,
    spec_start: i64,
    /// このフレーム未満はピーク判定済み
    pub decided: i64,
    /// 受け取ったサンプルの総数
    pub samples_in: i64,
    fft: Fft,
    win: Vec<f32>,
    frame: Vec<f32>,
    mag: Vec<f32>,
}

impl Default for PeakExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl PeakExtractor {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            buf_start: 0,
            next_frame: 0,
            spec: VecDeque::new(),
            spec_start: 0,
            decided: 0,
            samples_in: 0,
            fft: Fft::new(N_FFT),
            win: hanning(N_FFT),
            frame: vec![0.0; N_FFT],
            mag: vec![0.0; N_FFT / 2 + 1],
        }
    }

    fn compute_row(&mut self, idx0: usize) -> Box<Row> {
        for i in 0..N_FFT {
            self.frame[i] = self.buf[idx0 + i] * self.win[i];
        }
        self.fft.magnitude(&self.frame, &mut self.mag);
        let mut row = Box::new(Row { db: [0.0; NCOL], bmax: [0.0; NB], med: 0.0 });
        for c in 0..NCOL {
            row.db[c] = 20.0f32 * (self.mag[K_LO - 1 + c] + 1e-7f32).log10();
        }
        let core = &row.db[1..NCOL - 1];
        // 周波数方向の最大(端は範囲を切る = scipy の mode="constant", cval=-1e9 と同じ)
        let mut bmax = [0.0f32; NB];
        for k in 0..NB {
            let lo = k.saturating_sub(PEAK_F);
            let hi = (k + PEAK_F).min(NB - 1);
            let mut m = f32::NEG_INFINITY;
            for &v in &core[lo..=hi] {
                if v > m {
                    m = v;
                }
            }
            bmax[k] = m;
        }
        let mut tmp: Vec<f32> = core.to_vec();
        let mid = NB / 2;
        // NB は偶数(314): 中央の 2 つの平均(np.median と同じ)
        let (_, b, _) = tmp.select_nth_unstable_by(mid, |a, b| a.partial_cmp(b).unwrap());
        let b = *b;
        let a = tmp[..mid].iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        row.med = if NB % 2 == 0 { (a + b) / 2.0 } else { b };
        row.bmax = bmax;
        row
    }

    /// 塊を足し、新しく確定したピークを返す(時刻順、同じフレームは顕著な順)。
    /// final_ = true なら末尾まで確定させる(ファイル全体を一度に処理するとき)。
    pub fn push(&mut self, x: &[f32], final_: bool) -> Vec<Peak> {
        self.samples_in += x.len() as i64;
        self.buf.extend_from_slice(x);
        let n_avail = (self.buf_start + self.buf.len() as i64 - N_FFT as i64).div_euclid(HOP as i64) + 1;
        if n_avail > self.next_frame {
            for f in self.next_frame..n_avail {
                let idx0 = (f * HOP as i64 - self.buf_start) as usize;
                let row = self.compute_row(idx0);
                self.spec.push_back(row);
            }
            self.next_frame = n_avail;
            let keep_from = (self.next_frame * HOP as i64 - self.buf_start) as usize;
            self.buf.drain(..keep_from.min(self.buf.len()));
            self.buf_start += keep_from as i64;
        }
        let n_spec_end = self.spec_start + self.spec.len() as i64;
        let last_ready = if final_ { n_spec_end } else { n_spec_end - PEAK_T };
        let peaks = self.pick(self.decided, last_ready);
        self.decided = self.decided.max(last_ready);
        let drop = (self.decided - PEAK_T) - self.spec_start;
        if drop > 0 {
            let d = (drop as usize).min(self.spec.len());
            self.spec.drain(..d);
            self.spec_start += d as i64;
        }
        peaks
    }

    fn pick(&self, f0: i64, f1: i64) -> Vec<Peak> {
        let mut out = Vec::new();
        if f1 <= f0 {
            return out;
        }
        let s0 = self.spec_start;
        let s1 = s0 + self.spec.len() as i64;
        let mut mx = [0.0f32; NB];
        let mut cand: Vec<(usize, f32)> = Vec::new();
        for t in f0.max(s0)..f1.min(s1) {
            let lo = (t - PEAK_T).max(s0);
            let hi = (t + PEAK_T).min(s1 - 1);
            mx.copy_from_slice(&self.spec[(lo - s0) as usize].bmax);
            for r in lo + 1..=hi {
                let bm = &self.spec[(r - s0) as usize].bmax;
                for k in 0..NB {
                    if bm[k] > mx[k] {
                        mx[k] = bm[k];
                    }
                }
            }
            let row = &self.spec[(t - s0) as usize];
            cand.clear();
            for k in 0..NB {
                let core = row.db[k + 1];
                let sal = core - row.med;
                if core >= mx[k] && sal > PEAK_SAL_DB && core > SILENCE_DB {
                    cand.push((k, sal));
                }
            }
            // 顕著な順(同点は周波数の低い順のまま)に PEAK_PER_FRAME 個まで
            cand.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
            for &(k, sal) in cand.iter().take(PEAK_PER_FRAME) {
                // 周波数の放物線補間
                let (ym, y0, yp) = (row.db[k], row.db[k + 1], row.db[k + 2]);
                let den = ym - 2.0f32 * y0 + yp;
                let mut delta = if den.abs() > 1e-9 { 0.5f32 * (ym - yp) / den } else { 0.0 };
                delta = delta.clamp(-0.5, 0.5);
                let kf = (k + K_LO) as f64 + delta as f64;
                let hz = kf * SR as f64 / N_FFT as f64;
                let logf = (BPO * (hz / LOGF_REF).log2()) as f32;
                out.push(Peak { t, logf, sal });
            }
        }
        out
    }
}

/// 全体を一度に処理する。
pub fn extract_peaks(x: &[f32]) -> Vec<Peak> {
    PeakExtractor::new().push(x, true)
}

#[derive(Clone, Copy, Debug)]
pub struct Pair {
    /// アンカーのフレーム
    pub t1: i64,
    /// アンカーの対数周波数(実数)
    pub l1: f32,
    /// 相手の対数周波数(実数)
    pub l2: f32,
    /// 時間差 [フレーム]
    pub dt: i64,
}

/// アンカー(anchor_range 内)から、時間差 1..=dt_max、|周波数差| <= DQ_MAX+1 の全ピークと対を作る。
/// ピークは時刻順であること。
pub fn make_pairs(p: &[Peak], dt_max: i64, anchor_range: Option<(i64, i64)>, out: &mut Vec<Pair>) {
    let n = p.len();
    let mut j0 = 0usize; // t > t_i となる最初の添字
    for i in 0..n {
        let ti = p[i].t;
        if let Some((a, b)) = anchor_range {
            if ti < a || ti >= b {
                continue;
            }
        }
        if j0 <= i {
            j0 = i + 1;
        }
        while j0 < n && p[j0].t <= ti {
            j0 += 1;
        }
        let li = p[i].logf;
        let mut j = j0;
        while j < n && p[j].t <= ti + dt_max {
            if (p[j].logf - li).abs() <= (DQ_MAX + 1) as f32 {
                out.push(Pair { t1: ti, l1: li, l2: p[j].logf, dt: p[j].t - ti });
            }
            j += 1;
        }
    }
}

/// numpy の rint(偶数への丸め)
#[inline]
fn rint64(x: f64) -> i64 {
    x.round_ties_even() as i64
}

#[inline]
fn rint32(x: f32) -> i64 {
    x.round_ties_even() as i64
}

/// ハッシュの仮説。alpha: 入力のテンポ倍率(入力の時間差 × alpha = 原曲の時間差)、
/// shift: 入力の音の高さのずれ [BPO 単位](入力の対数周波数 - shift = 原曲の対数周波数)。
/// shift_f32: Python 側で shift が Python の float(numpy 2 では float32 のまま計算される)だったか。
#[derive(Clone, Copy, Debug)]
pub struct HashParams {
    pub alpha: f64,
    pub shift: f64,
    pub shift_f32: bool,
}

impl HashParams {
    pub const IDENTITY: HashParams = HashParams { alpha: 1.0, shift: 0.0, shift_f32: true };
}

/// ピーク対をハッシュにする(20 ビット)。範囲外なら None。
#[inline]
pub fn hash_pair(pr: &Pair, hp: &HashParams) -> Option<u32> {
    let (q1, q2) = if hp.shift_f32 {
        let s = hp.shift as f32;
        (rint32(pr.l1 - s), rint32(pr.l2 - s))
    } else {
        (rint64(pr.l1 as f64 - hp.shift), rint64(pr.l2 as f64 - hp.shift))
    };
    let dq = q2 - q1;
    let dt = rint64(pr.dt as f64 * hp.alpha);
    if (0..256).contains(&q1) && dq.abs() <= DQ_MAX && (1..=DT_MAX_LIB).contains(&dt) {
        Some(((q1 << 12) | ((dq + 32) << 6) | dt) as u32)
    } else {
        None
    }
}

/// ハッシュの種類(やること 5 の拡張の切り替え)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashKind {
    /// 001 と同じ。ピーク対 (q1 8 + dq 6 + dt 6) = 20 ビット
    Pair20,
    /// 拡張。アンカー + 相手 2 つ (q1 8 + dq2 6 + dt2 6 + dq3 6 + dt3 6) = 32 ビット。
    /// 相手はアンカーの後の対象範囲(ピーク対と同じ)にあるピークのうち、時刻の早い順に TRIPLET_FANOUT 個まで。
    /// その中の 2 つの組すべて(最大 TRIPLET_FANOUT C 2 個)
    Triplet32,
}

impl HashKind {
    pub fn bits(self) -> u32 {
        match self {
            HashKind::Pair20 => 20,
            HashKind::Triplet32 => 32,
        }
    }
}

/// 3 点ハッシュで 1 つのアンカーから使う相手の数
pub const TRIPLET_FANOUT: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Triplet {
    pub t1: i64,
    pub l1: f32,
    pub l2: f32,
    pub dt2: i64,
    pub l3: f32,
    pub dt3: i64,
}

/// アンカー(anchor_range 内)ごとに、ピーク対と同じ対象範囲の相手を時刻の早い順(同じ時刻は周波数の低い順)に
/// TRIPLET_FANOUT 個まで取り、その 2 つの組で 3 点を作る。ピークは時刻順であること
pub fn make_triplets(p: &[Peak], dt_max: i64, anchor_range: Option<(i64, i64)>, out: &mut Vec<Triplet>) {
    let n = p.len();
    let mut j0 = 0usize;
    let mut part: Vec<(i64, f32)> = Vec::new();
    for i in 0..n {
        let ti = p[i].t;
        if let Some((a, b)) = anchor_range {
            if ti < a || ti >= b {
                continue;
            }
        }
        if j0 <= i {
            j0 = i + 1;
        }
        while j0 < n && p[j0].t <= ti {
            j0 += 1;
        }
        let li = p[i].logf;
        part.clear();
        let mut j = j0;
        while j < n && p[j].t <= ti + dt_max {
            if (p[j].logf - li).abs() <= (DQ_MAX + 1) as f32 {
                part.push((p[j].t - ti, p[j].logf));
            }
            j += 1;
        }
        part.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.partial_cmp(&b.1).unwrap()));
        part.truncate(TRIPLET_FANOUT);
        for x in 0..part.len() {
            for y in x + 1..part.len() {
                out.push(Triplet { t1: ti, l1: li, l2: part[x].1, dt2: part[x].0, l3: part[y].1, dt3: part[y].0 });
            }
        }
    }
}

/// 3 点をハッシュにする(32 ビット)。範囲外なら None
#[inline]
pub fn hash_triplet(tr: &Triplet, hp: &HashParams) -> Option<u32> {
    let (q1, q2, q3) = if hp.shift_f32 {
        let s = hp.shift as f32;
        (rint32(tr.l1 - s), rint32(tr.l2 - s), rint32(tr.l3 - s))
    } else {
        (rint64(tr.l1 as f64 - hp.shift), rint64(tr.l2 as f64 - hp.shift), rint64(tr.l3 as f64 - hp.shift))
    };
    let (dq2, dq3) = (q2 - q1, q3 - q1);
    let dt2 = rint64(tr.dt2 as f64 * hp.alpha);
    let dt3 = rint64(tr.dt3 as f64 * hp.alpha);
    let okt = |d: i64| (1..=DT_MAX_LIB).contains(&d);
    if (0..256).contains(&q1) && dq2.abs() <= DQ_MAX && dq3.abs() <= DQ_MAX && okt(dt2) && okt(dt3) {
        Some(((q1 << 24) | ((dq2 + 32) << 18) | (dt2 << 12) | ((dq3 + 32) << 6) | dt3) as u32)
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn consts() {
        assert_eq!(K_LO, (FMIN * N_FFT as f64 / SR as f64).floor() as usize);
        assert_eq!(K_HI, (FMAX * N_FFT as f64 / SR as f64).ceil() as usize);
        assert_eq!(DT_MAX_QUERY, (DT_MAX_LIB as f64 / MAX_ALPHA) as i64);
    }

    /// 合成信号: 短い音が時刻と周波数を変えて鳴る
    pub fn synth(sec: f64, seed: u64) -> Vec<f32> {
        let n = (sec * SR as f64) as usize;
        let mut x = vec![0.0f32; n];
        let mut s = seed;
        let mut rnd = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) as f64 / (1u64 << 31) as f64
        };
        let mut t = 0.0;
        while t < sec - 0.2 {
            let f = 150.0 * 2f64.powf(rnd() * 4.5);
            let len = 0.08 + 0.15 * rnd();
            let i0 = (t * SR as f64) as usize;
            for i in 0..(len * SR as f64) as usize {
                if i0 + i >= n {
                    break;
                }
                let env = (PI * i as f64 / (len * SR as f64)).sin();
                x[i0 + i] += (0.3 * env * (2.0 * PI * f * i as f64 / SR as f64).sin()) as f32;
            }
            t += 0.03 + 0.07 * rnd();
        }
        // 弱い雑音
        for v in x.iter_mut() {
            *v += (rnd() as f32 - 0.5) * 1e-3;
        }
        x
    }

    #[test]
    fn streaming_equals_whole() {
        let x = synth(6.0, 1);
        let whole = extract_peaks(&x);
        assert!(whole.len() > 50, "{}", whole.len());
        for chunk in [100usize, 1000, 8000] {
            let mut ex = PeakExtractor::new();
            let mut got = Vec::new();
            let mut i = 0;
            while i < x.len() {
                let e = (i + chunk).min(x.len());
                got.extend(ex.push(&x[i..e], e == x.len()));
                i = e;
            }
            assert_eq!(got, whole, "chunk {chunk}");
        }
    }

    #[test]
    fn sine_peak_frequency() {
        let f = 440.0;
        let x: Vec<f32> = (0..SR as usize).map(|i| (0.5 * (2.0 * PI * f * i as f64 / SR as f64).sin()) as f32).collect();
        // 純音 + ごく弱い雑音(中央値を作るため)
        let p = extract_peaks(&x);
        assert!(!p.is_empty());
        let want = BPO * (f / LOGF_REF).log2();
        for q in &p {
            assert!((q.logf as f64 - want).abs() < 0.5, "{} {}", q.logf, want);
        }
    }

    #[test]
    fn hash_layout() {
        let pr = Pair { t1: 0, l1: 10.4, l2: 12.6, dt: 5 };
        assert_eq!(hash_pair(&pr, &HashParams::IDENTITY), Some((10 << 12) | ((3 + 32) << 6) | 5));
        let hp = HashParams { alpha: 1.1, shift: 3.0, shift_f32: true };
        assert_eq!(hash_pair(&pr, &hp), Some((7 << 12) | ((3 + 32) << 6) | 6));
        // 偶数への丸め
        let pr = Pair { t1: 0, l1: 2.5, l2: 3.5, dt: 1 };
        assert_eq!(hash_pair(&pr, &HashParams::IDENTITY), Some((2 << 12) | ((2 + 32) << 6) | 1));
        let pr = Pair { t1: 0, l1: 300.0, l2: 301.0, dt: 1 };
        assert_eq!(hash_pair(&pr, &HashParams::IDENTITY), None);
    }
}
