//! 信号処理の部品: 実数 FFT(2 のべき)、ハン窓、有理比のリサンプラ(scipy の resample_poly と同じ式)。

use std::f64::consts::PI;

/// 2 のべきの長さの複素 FFT(基数 2、繰り返し型)。実数入力の振幅を出す用途だけ。
pub struct Fft {
    n: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
    rev: Vec<usize>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Fft {
    pub fn new(n: usize) -> Self {
        assert!(n.is_power_of_two() && n >= 2);
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let cos = (0..n / 2).map(|k| (2.0 * PI * k as f64 / n as f64).cos() as f32).collect();
        let sin = (0..n / 2).map(|k| (-2.0 * PI * k as f64 / n as f64).sin() as f32).collect();
        Self { n, cos, sin, rev, re: vec![0.0; n], im: vec![0.0; n] }
    }

    /// x(長さ n)の FFT の振幅 |X[k]|(k = 0..=n/2)を out に書く。
    pub fn magnitude(&mut self, x: &[f32], out: &mut [f32]) {
        let n = self.n;
        assert_eq!(x.len(), n);
        for i in 0..n {
            self.re[self.rev[i]] = x[i];
            self.im[i] = 0.0;
        }
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            for s in (0..n).step_by(len) {
                for j in 0..half {
                    let (wr, wi) = (self.cos[j * step], self.sin[j * step]);
                    let (a, b) = (s + j, s + j + half);
                    let tr = self.re[b] * wr - self.im[b] * wi;
                    let ti = self.re[b] * wi + self.im[b] * wr;
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
            }
            len *= 2;
        }
        for k in 0..out.len().min(n / 2 + 1) {
            out[k] = self.re[k].hypot(self.im[k]);
        }
    }
}

/// numpy.hanning(n)(対称形)を f32 にしたもの。
pub fn hanning(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos()) as f32).collect()
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// 第 1 種変形ベッセル関数 I0(級数)。
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..200 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// 有理比のリサンプラ。scipy.signal.resample_poly(x, up, down)(Kaiser 窓 β=5、half_len = 10*max(up, down))と
/// 同じ式を、塊ごとに流せる形にしたもの。出力 y[m] は入力の時刻 m*down/up(入力サンプル単位)に中心が来る
/// (位相の遅れなし)。出力を出すには半フィルター長(44.1 kHz → 16 kHz で約 28 入力サンプル)だけ先の入力が要る。
pub struct Resampler {
    pub up: u64,
    pub down: u64,
    half_len: i64,
    h: Vec<f64>,
    buf: Vec<f32>,
    buf_start: i64, // buf[0] の入力サンプル番号
    n_in: i64,
    next_out: i64,
}

impl Resampler {
    pub fn new(sr_in: u32, sr_out: u32) -> Self {
        let g = gcd(sr_in as u64, sr_out as u64);
        let (up, down) = (sr_out as u64 / g, sr_in as u64 / g);
        let max_rate = up.max(down);
        let half_len = 10 * max_rate as i64;
        let n_taps = 2 * half_len as usize + 1;
        // firwin(n_taps, 1/max_rate, window=('kaiser', 5.0)) * up
        let cutoff = 1.0 / max_rate as f64;
        let alpha = (n_taps - 1) as f64 / 2.0;
        let beta = 5.0;
        let i0b = bessel_i0(beta);
        let mut h: Vec<f64> = (0..n_taps)
            .map(|i| {
                let m = i as f64 - alpha;
                let x = cutoff * m;
                let sinc = if x == 0.0 { 1.0 } else { (PI * x).sin() / (PI * x) };
                let r = 2.0 * i as f64 / (n_taps - 1) as f64 - 1.0;
                let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0b;
                cutoff * sinc * w
            })
            .collect();
        let s: f64 = h.iter().sum();
        for v in h.iter_mut() {
            *v = *v / s * up as f64;
        }
        if up == 1 && down == 1 {
            h = vec![1.0];
        }
        Self {
            up,
            down,
            half_len: if up == 1 && down == 1 { 0 } else { half_len },
            h,
            buf: Vec::new(),
            buf_start: 0,
            n_in: 0,
            next_out: 0,
        }
    }

    /// 出力 m が使う入力の範囲 [lo, hi](両端含む)
    fn range(&self, m: i64) -> (i64, i64) {
        let p = m * self.down as i64;
        let up = self.up as i64;
        ((p - self.half_len).div_euclid(up) + (((p - self.half_len).rem_euclid(up) != 0) as i64), (p + self.half_len).div_euclid(up))
    }

    fn out_one(&self, m: i64) -> f32 {
        let (lo, hi) = self.range(m);
        let p = m * self.down as i64;
        let up = self.up as i64;
        let mut acc = 0.0f64;
        for k in lo.max(0)..=hi.min(self.n_in - 1) {
            let j = (self.half_len + p - k * up) as usize;
            acc += self.buf[(k - self.buf_start) as usize] as f64 * self.h[j];
        }
        acc as f32
    }

    /// 入力を足し、出せるだけ出力する。final_ = true なら残りを(入力の後ろを 0 として)出し切る。
    /// 出し切った後の出力の総数は ceil(入力の総数 * up / down)。
    pub fn process(&mut self, x: &[f32], final_: bool, out: &mut Vec<f32>) {
        self.buf.extend_from_slice(x);
        self.n_in += x.len() as i64;
        let n_out_total = if final_ {
            (self.n_in * self.up as i64 + self.down as i64 - 1) / self.down as i64
        } else {
            i64::MAX
        };
        loop {
            let m = self.next_out;
            if m >= n_out_total {
                break;
            }
            let (_, hi) = self.range(m);
            if !final_ && hi >= self.n_in {
                break;
            }
            out.push(self.out_one(m));
            self.next_out += 1;
        }
        // 次の出力が使わない入力を捨てる
        let (lo, _) = self.range(self.next_out);
        let drop = (lo - self.buf_start).clamp(0, self.buf.len() as i64);
        if drop > 4096 {
            self.buf.drain(..drop as usize);
            self.buf_start += drop;
        }
    }

    /// 出力サンプル m(16 kHz 側)の中心が来る入力サンプル番号(実数)
    pub fn out_to_in(&self, m: f64) -> f64 {
        m * self.down as f64 / self.up as f64
    }
}

/// 一度に全部を変換する(resample_poly と同じ長さの出力)。
pub fn resample(x: &[f32], sr_in: u32, sr_out: u32) -> Vec<f32> {
    if sr_in == sr_out {
        return x.to_vec();
    }
    let mut r = Resampler::new(sr_in, sr_out);
    let mut out = Vec::with_capacity((x.len() as u64 * r.up / r.down + 1) as usize);
    r.process(x, true, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_sine_peak() {
        let n = 1024;
        let mut f = Fft::new(n);
        let x: Vec<f32> = (0..n).map(|i| (2.0 * PI * 50.0 * i as f64 / n as f64).sin() as f32).collect();
        let mut out = vec![0.0; n / 2 + 1];
        f.magnitude(&x, &mut out);
        let (kmax, _) = out.iter().enumerate().fold((0, 0.0f32), |a, (k, &v)| if v > a.1 { (k, v) } else { a });
        assert_eq!(kmax, 50);
        assert!((out[50] - 512.0).abs() < 0.1);
        assert!(out[10] < 1e-2);
    }

    #[test]
    fn resample_length_and_tone() {
        let sr_in = 44100;
        let n = 44100;
        let x: Vec<f32> = (0..n).map(|i| (2.0 * PI * 1000.0 * i as f64 / sr_in as f64).sin() as f32).collect();
        let y = resample(&x, sr_in, 16000);
        assert_eq!(y.len(), 16000);
        // 位相の遅れがないこと: y[m] ≈ sin(2π·1000·m/16000)
        for m in 1000..15000 {
            let e = (2.0 * PI * 1000.0 * m as f64 / 16000.0).sin() as f32;
            assert!((y[m] - e).abs() < 3e-3, "m={m} {} {}", y[m], e);
        }
        // 塊で流しても同じ
        let mut r = Resampler::new(sr_in, 16000);
        let mut z = Vec::new();
        for c in x.chunks(441) {
            r.process(c, false, &mut z);
        }
        r.process(&[], true, &mut z);
        assert_eq!(z.len(), y.len());
        for (a, b) in y.iter().zip(&z) {
            assert!((a - b).abs() < 1e-6);
        }
        // 11 kHz は落ちる
        let x2: Vec<f32> = (0..n).map(|i| (2.0 * PI * 11000.0 * i as f64 / sr_in as f64).sin() as f32).collect();
        let y2 = resample(&x2, sr_in, 16000);
        let p: f32 = y2[1000..15000].iter().map(|v| v * v).sum::<f32>() / 14000.0;
        assert!(p < 1e-4, "{p}");
    }
}
