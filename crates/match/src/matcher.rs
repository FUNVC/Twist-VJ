//! ストリーミング照合(spikes/audio-match/matcher.py の StreamingMatcher の移植)。
//!
//! 1 ステップ = 入力の小さな塊ごと
//! 1. 塊をピーク抽出に渡し、確定したピークを得る
//! 2. 新しく確定したアンカーからピーク対を作る(入力側の時間差は DT_MAX_QUERY まで)
//! 3. 仮説 (テンポ倍率 alpha, 音の高さのずれ shift) ごとにハッシュを作って照合データを引く
//!    - 方式 A  : alpha のみ(shift=0)
//!    - 方式 AB : alpha × shift(±3 半音まで 1 半音刻み)
//!    - 方式 ABC: AB に、テンポと音の高さが一緒にずれる線(shift = 36*log2(alpha))を足す
//! 4. 一致 (曲, 原曲フレーム, 入力フレーム) を貯め、直近 DET_WIN 秒について
//!    (仮説, 曲, 切片 = 原曲フレーム - alpha*入力フレーム) の度数を数える。
//!    Python は毎回数え直していたが、ここでは窓に入った一致を足し、出た一致を引く(差分で更新)
//! 5. 度数の多い候補について、直近 FIT_WIN 秒の一致に直線を当て直す(傾き = 速度、切片 = 位置)
//! 6. 曲ごとに最良の候補を残し、確信度の高い順に返す
//!    確信度 = 直近 DET_WIN 秒で直線に乗った一致の数(入力側アンカー時刻の重複は数えない)を、
//!    時定数 CONF_TAU 秒で新しいものほど重く数えた値

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::library::Library;
use crate::peaks::{
    frame_to_sec, hash_pair, hash_triplet, make_pairs, make_triplets, sec_to_frame, HashKind, HashParams, Pair, Peak,
    PeakExtractor, Triplet, BPO, DT_MAX_QUERY, FRAME_SEC, SR,
};

pub const DET_WIN: f64 = 6.0;
pub const FIT_WIN: f64 = 15.0;
/// 切片の度数を数える幅 [フレーム]
pub const OBIN: f64 = 8.0;
pub const TOPK: usize = 24;
pub const CONF_TAU: f64 = 2.0;

/// 1 半音 = 3 ビン
pub const SEMI: f64 = BPO / 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    A,
    AB,
    ABC,
}

impl std::str::FromStr for Method {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "A" => Ok(Method::A),
            "AB" => Ok(Method::AB),
            "ABC" => Ok(Method::ABC),
            _ => Err(format!("方式は A / AB / ABC: {s}")),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hypothesis {
    pub alpha: f64,
    /// [ビン]
    pub shift: f64,
    /// 'A' = テンポのみ、'B' = 音の高さのずれ、'C' = テンポと音の高さが一緒
    pub kind: char,
    pub(crate) hp: HashParams,
}

/// 格子点を ±0% や ±3% などテスト速度そのものに置かない(半刻みずらす)。0.915 .. 1.085 の 18 点
pub fn alpha_grid() -> Vec<f64> {
    let (step, lo, hi) = (0.01f64, 0.915f64, 1.085f64);
    let n = ((hi - lo) / step).round() as usize + 1;
    (0..n).map(|i| lo + step * i as f64).collect()
}

pub fn hypotheses(method: Method) -> Vec<Hypothesis> {
    let al = alpha_grid();
    let mk = |alpha: f64, shift: f64, kind: char, shift_f32: bool| Hypothesis {
        alpha,
        shift,
        kind,
        hp: HashParams { alpha, shift, shift_f32 },
    };
    let mut hyps = Vec::new();
    match method {
        Method::A => hyps.extend(al.iter().map(|&a| mk(a, 0.0, 'A', true))),
        Method::AB | Method::ABC => {
            for k in -3i32..=3 {
                hyps.extend(al.iter().map(|&a| mk(a, k as f64 * SEMI, if k == 0 { 'A' } else { 'B' }, true)));
            }
            if method == Method::ABC {
                hyps.extend(al.iter().map(|&a| mk(a, BPO * a.log2(), 'C', false)));
            }
        }
    }
    hyps
}

#[derive(Clone, Copy, Debug)]
pub struct Estimate {
    /// 照合データの曲番号
    pub song: usize,
    /// 現在時刻(push に渡した最後のサンプル)での原曲上の位置 [s]
    pub pos: f64,
    /// 速度(原曲の秒 / 入力の秒)
    pub speed: f64,
    pub conf: f64,
    /// 仮説の番号
    pub hyp: usize,
    /// 直線 原曲フレーム = a + b × 入力フレーム
    pub a: f64,
    pub b: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub extract: f64,
    pub lookup: f64,
    pub analyze: f64,
    /// analyze のうち、候補ごとの直線当て(refine)
    pub refine: f64,
}

/// u64 のキー用の軽いハッシュ関数(標準の SipHash は一致の数が多いと重い)
#[derive(Default, Clone, Copy)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    #[inline]
    fn write_u64(&mut self, k: u64) {
        let x = (k ^ (k >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        self.0 = x ^ (x >> 32);
    }
}

type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<KeyHasher>>;
type FastSet<K> = HashSet<K, BuildHasherDefault<KeyHasher>>;

/// 度数の表の 1 項目: 切片のビンが続く 16 個(キー >> 4 が同じもの)の一致の数。
/// 隣のビン(キー ±1)を足した数 c2 を、たいてい 1 回の表引きで出せるようにまとめて持つ
type Bucket = [u32; 16];
const ZERO_BUCKET: Bucket = [0; 16];

/// 照合データがこれより大きいときは、仮説ごとの処理を複数のスレッドに分ける。小さいうちは分ける手間のほうが目立つ
const PARALLEL_MIN_ENTRIES: usize = 5_000_000;

/// 仮説 1 つ分の一致。キーに仮説の番号が入るので仮説どうしは影響し合わず、別々のスレッドで更新できる
struct Shard {
    hyp: usize,
    /// DET_WIN 秒の窓に入っている一致 (入力フレーム, キー)。入力フレームの順
    det: VecDeque<(i32, u64)>,
    /// 度数(det にある一致のキーごと。16 個ずつまとめる)
    counts: FastMap<u64, Bucket>,
    /// c > 0 かつ c2 >= thr のキー(候補になりうるもの)
    hot: FastSet<u64>,
    /// hot に入れる c2 の下限(3 以上)。候補の上位 TOPK 個が必ず hot に入るように、上位 TOPK 番目の c2 - 4 まで上げる。
    /// hot が TOPK 個を切ったら全部を数え直して下げる
    thr: u32,
    /// 曲ごとの FIT_WIN 秒の窓の一致 (入力フレーム, 原曲フレーム)。入力フレームの順
    groups: Vec<VecDeque<(i32, i32)>>,
    n_fit: usize,
    n_matches_total: u64,
    n_rebuild: u64,
    /// 候補の上位 TOPK 個 (c2, キー)
    top: Vec<(u32, u64)>,
}

/// 度数の多い順(同点はキーの小さい順)
fn by_count(a: &(u32, u64), b: &(u32, u64)) -> std::cmp::Ordering {
    b.0.cmp(&a.0).then(a.1.cmp(&b.1))
}

pub struct StreamingMatcher {
    lib: Arc<Library>,
    pub hyps: Vec<Hypothesis>,
    ex: PeakExtractor,
    peaks: Vec<Peak>,
    /// 直近 DET_WIN 秒の確定したピーク(照合には使わない。直線を追う側が読む)
    recent: Vec<Peak>,
    hashed_until: i64,
    /// hyps と同じ順
    shards: Vec<Shard>,
    /// 仮説ごとの処理を分けるスレッドの数(1 なら分けない)
    workers: usize,
    n_songs: usize,
    pub timing: Timing,
    pairs: Vec<Pair>,
    triplets: Vec<Triplet>,
}

impl StreamingMatcher {
    pub fn new(lib: Arc<Library>, method: Method) -> Self {
        // 映像の出力とデコードのために、コアの半分は空けておく
        let workers = if lib.n_entries() < PARALLEL_MIN_ENTRIES { 1 } else { std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1)) };
        Self::with_workers(lib, method, workers)
    }

    fn with_workers(lib: Arc<Library>, method: Method, workers: usize) -> Self {
        let hyps = hypotheses(method);
        let n_songs = lib.n_songs();
        Self {
            lib,
            shards: (0..hyps.len()).map(|h| Shard::new(h, n_songs)).collect(),
            hyps,
            ex: PeakExtractor::new(),
            peaks: Vec::new(),
            recent: Vec::new(),
            hashed_until: 0,
            workers,
            n_songs,
            timing: Timing::default(),
            pairs: Vec::new(),
            triplets: Vec::new(),
        }
    }

    /// 受け取ったサンプルの総数
    pub fn samples_in(&self) -> i64 {
        self.ex.samples_in
    }

    /// 現在時刻(push に渡した最後のサンプル)のフレーム番号
    pub fn now_frame(&self) -> f64 {
        sec_to_frame(self.ex.samples_in as f64 / SR as f64)
    }

    /// 直近 DET_WIN 秒(と 2 フレーム)の確定したピーク。時刻順
    pub fn recent_peaks(&self) -> &[Peak] {
        &self.recent
    }

    /// 照合データを引いて得た一致の総数
    pub fn n_matches_total(&self) -> u64 {
        self.shards.iter().map(|s| s.n_matches_total).sum()
    }

    /// FIT_WIN 秒の窓にある一致の数
    pub fn window_matches(&self) -> usize {
        self.shards.iter().map(|s| s.n_fit).sum()
    }

    /// 候補になりうるキーの数
    pub fn hot_keys(&self) -> usize {
        self.shards.iter().map(|s| s.hot.len()).sum()
    }

    /// hot を全部数え直した回数
    pub fn n_rebuild(&self) -> u64 {
        self.shards.iter().map(|s| s.n_rebuild).sum()
    }

    /// 16 kHz モノラルの塊を渡し、その塊の最後のサンプルの時点の推定を返す(確信度の高い順)。
    pub fn push(&mut self, x16: &[f32]) -> Vec<Estimate> {
        let t0 = Instant::now();
        let p = self.ex.push(x16, false);
        self.recent.extend_from_slice(&p);
        let recent_from = (self.now_frame() - DET_WIN / FRAME_SEC) as i64 - 2;
        let n_old = self.recent.partition_point(|q| q.t < recent_from);
        self.recent.drain(..n_old);
        self.peaks.extend(p);
        // 古いピークを捨てる
        let keep_from = self.hashed_until - 2;
        let n_old = self.peaks.partition_point(|q| q.t < keep_from);
        if n_old > 0 {
            self.peaks.drain(..n_old);
        }
        let ready = self.ex.decided - DT_MAX_QUERY;
        let t1 = Instant::now();
        if ready > self.hashed_until {
            let mut pairs = std::mem::take(&mut self.pairs);
            pairs.clear();
            match self.lib.kind {
                HashKind::Pair20 => {
                    make_pairs(&self.peaks, DT_MAX_QUERY, Some((self.hashed_until, ready)), &mut pairs);
                    if !pairs.is_empty() {
                        self.lookup(&pairs, |pr: &Pair, hp| (pr.t1, hash_pair(pr, hp)));
                    }
                }
                HashKind::Triplet32 => {
                    let mut tr = std::mem::take(&mut self.triplets);
                    tr.clear();
                    make_triplets(&self.peaks, DT_MAX_QUERY, Some((self.hashed_until, ready)), &mut tr);
                    if !tr.is_empty() {
                        self.lookup(&tr, |x: &Triplet, hp| (x.t1, hash_triplet(x, hp)));
                    }
                    self.triplets = tr;
                }
            }
            self.hashed_until = ready;
            self.pairs = pairs;
        }
        let t2 = Instant::now();
        let est = self.analyze(self.now_frame());
        let t3 = Instant::now();
        self.timing.extract += (t1 - t0).as_secs_f64();
        self.timing.lookup += (t2 - t1).as_secs_f64();
        self.timing.analyze += (t3 - t2).as_secs_f64();
        est
    }

    fn each_shard(&mut self, f: impl Fn(&mut Shard) + Sync) {
        if self.workers <= 1 {
            self.shards.iter_mut().for_each(f);
            return;
        }
        let rest = Mutex::new(self.shards.iter_mut());
        std::thread::scope(|sc| {
            for _ in 0..self.workers {
                sc.spawn(|| loop {
                    let next = rest.lock().unwrap().next();
                    let Some(s) = next else { break };
                    f(s);
                });
            }
        });
    }

    /// ピーク対(または 3 点)をアンカーの順(= 入力フレームの順)に、仮説ごとにハッシュにして引く
    fn lookup<T: Sync>(&mut self, items: &[T], hash: impl Fn(&T, &HashParams) -> (i64, Option<u32>) + Sync) {
        let lib = self.lib.clone();
        let hyps = self.hyps.clone();
        self.each_shard(|s| s.lookup(&lib, &hyps[s.hyp], items, &hash));
    }

    fn analyze(&mut self, now_frame: f64) -> Vec<Estimate> {
        let fit_from = now_frame - FIT_WIN / FRAME_SEC;
        let det_from = now_frame - DET_WIN / FRAME_SEC;
        self.each_shard(|s| {
            s.expire(fit_from, det_from);
            s.update_top();
        });
        let mut cand: Vec<(u32, u64)> = self.shards.iter().flat_map(|s| s.top.iter().copied()).collect();
        cand.sort_by(by_count);
        cand.truncate(TOPK);
        let t_ref = Instant::now();
        let mut best: Vec<Estimate> = Vec::new();
        let (mut tq, mut tr) = (Vec::new(), Vec::new());
        for &(c2, k) in &cand {
            let hs = (k >> 24) as usize;
            let obin = (k & ((1 << 24) - 1)) as i64 - (1 << 23);
            let h = hs / self.n_songs;
            let s = hs % self.n_songs;
            let bi = best.iter().position(|e| e.song == s);
            if let Some(i) = bi {
                if best[i].conf >= c2 as f64 {
                    continue;
                }
            }
            tq.clear();
            tr.clear();
            for &(a, b) in &self.shards[h].groups[s] {
                tq.push(a as f64);
                tr.push(b as f64);
            }
            let center = (obin as f64 + 0.5) * OBIN;
            if let Some(e) = refine(self.hyps[h].alpha, h, s, center, now_frame, det_from, &tq, &tr) {
                match bi {
                    None => best.push(e),
                    Some(i) => {
                        if e.conf > best[i].conf {
                            best[i] = e;
                        }
                    }
                }
            }
        }
        self.timing.refine += t_ref.elapsed().as_secs_f64();
        // 確信度の高い順(同点は先に入った順)
        best.sort_by(|a, b| b.conf.partial_cmp(&a.conf).unwrap_or(std::cmp::Ordering::Equal));
        best
    }
}

impl Shard {
    fn new(hyp: usize, n_songs: usize) -> Self {
        Self {
            hyp,
            det: VecDeque::new(),
            counts: FastMap::default(),
            hot: FastSet::default(),
            thr: 3,
            groups: (0..n_songs).map(|_| VecDeque::new()).collect(),
            n_fit: 0,
            n_matches_total: 0,
            n_rebuild: 0,
            top: Vec::new(),
        }
    }

    /// キー k の一致の数
    #[inline]
    fn c_of(&self, k: u64) -> u32 {
        self.counts.get(&(k >> 4)).map(|b| b[(k & 15) as usize]).unwrap_or(0)
    }

    /// キー k の、隣のビンも足した数
    fn c2_of(&self, k: u64) -> u32 {
        self.c_of(k.wrapping_sub(1)) + self.c_of(k) + self.c_of(k + 1)
    }

    /// キー k の一致を 1 つ足す(d = 1)か引く(d = -1)。k-1, k, k+1 の c2 が変わるので、
    /// 候補になりうるキーの集合(c > 0 かつ c2 >= 3)を更新する
    #[inline]
    fn bump(&mut self, k: u64, d: i32) {
        let b = k >> 4;
        let i = (k & 15) as i64;
        let mid = self.counts.get(&b).copied().unwrap_or(ZERO_BUCKET);
        let prev = if i < 2 { self.counts.get(&b.wrapping_sub(1)).copied().unwrap_or(ZERO_BUCKET) } else { ZERO_BUCKET };
        let next = if i > 13 { self.counts.get(&(b + 1)).copied().unwrap_or(ZERO_BUCKET) } else { ZERO_BUCKET };
        let c_at = |o: i64| -> i64 {
            let j = i + o;
            (if j < 0 {
                prev[(j + 16) as usize]
            } else if j >= 16 {
                next[(j - 16) as usize]
            } else {
                mid[j as usize]
            }) as i64
        };
        let d64 = d as i64;
        for o in -1i64..=1 {
            let c_old = c_at(o);
            let c2_old = c_at(o - 1) + c_old + c_at(o + 1);
            let c_new = if o == 0 { c_old + d64 } else { c_old };
            let c2_new = c2_old + d64;
            let thr = self.thr as i64;
            let was = c_old > 0 && c2_old >= thr;
            let now = c_new > 0 && c2_new >= thr;
            if was != now {
                let kk = k.wrapping_add(o as u64);
                if now {
                    self.hot.insert(kk);
                } else {
                    self.hot.remove(&kk);
                }
            }
        }
        let e = self.counts.entry(b).or_insert(ZERO_BUCKET);
        e[i as usize] = (e[i as usize] as i64 + d64) as u32;
        if d < 0 && e.iter().all(|&v| v == 0) {
            self.counts.remove(&b);
        }
    }

    /// 度数を全部見直して hot と下限を作り直す(hot が TOPK 個を切ったとき)
    fn rebuild_hot(&mut self) {
        let mut all: Vec<(u32, u64)> = Vec::new();
        for (&b, bucket) in &self.counts {
            for i in 0..16u64 {
                if bucket[i as usize] == 0 {
                    continue;
                }
                let k = (b << 4) | i;
                let left = if i == 0 { self.c_of(k.wrapping_sub(1)) } else { bucket[i as usize - 1] };
                let right = if i == 15 { self.c_of(k + 1) } else { bucket[i as usize + 1] };
                let c2 = left + bucket[i as usize] + right;
                if c2 >= 3 {
                    all.push((c2, k));
                }
            }
        }
        let thr = if all.len() > TOPK {
            all.select_nth_unstable_by(TOPK - 1, by_count);
            all[TOPK - 1].0.saturating_sub(4).max(3)
        } else {
            3
        };
        self.thr = thr;
        self.hot.clear();
        self.hot.extend(all.iter().filter(|x| x.0 >= thr).map(|x| x.1));
        self.n_rebuild += 1;
    }

    fn lookup<T>(&mut self, lib: &Library, hy: &Hypothesis, items: &[T], hash: impl Fn(&T, &HashParams) -> (i64, Option<u32>)) {
        let base = self.hyp as u32 * lib.n_songs() as u32;
        let mut n = 0usize;
        for it in items {
            let (t1, h) = hash(it, &hy.hp);
            let Some(h) = h else { continue };
            let tq = t1 as i32;
            for &e in lib.lookup(h) {
                let song = Library::entry_song(e);
                let tref = Library::entry_t(e);
                let off = tref as f64 - hy.alpha * tq as f64;
                let ob = (off / OBIN).floor() as i64;
                let key = (((base + song as u32) as u64) << 24) + (ob + (1 << 23)) as u64;
                self.groups[song].push_back((tq, tref as i32));
                self.det.push_back((tq, key));
                self.bump(key, 1);
                n += 1;
            }
        }
        self.n_fit += n;
        self.n_matches_total += n as u64;
    }

    /// 窓より古い一致を捨てる(度数は差分で更新する。足すのは引いたとき)
    fn expire(&mut self, fit_from: f64, det_from: f64) {
        while let Some(&(tq, k)) = self.det.front() {
            if (tq as f64) < det_from {
                self.det.pop_front();
                self.bump(k, -1);
            } else {
                break;
            }
        }
        for g in self.groups.iter_mut() {
            while let Some(&(tq, _)) = g.front() {
                if (tq as f64) < fit_from {
                    g.pop_front();
                    self.n_fit -= 1;
                } else {
                    break;
                }
            }
        }
    }

    /// 隣の切片ビンも足した度数 c2 >= 3 の候補を、多い順に TOPK 個選ぶ
    fn update_top(&mut self) {
        if self.hot.len() < TOPK && self.thr > 3 {
            self.rebuild_hot();
        }
        let mut all: Vec<(u32, u64)> = self.hot.iter().map(|&k| (self.c2_of(k), k)).collect();
        if all.len() > TOPK {
            all.select_nth_unstable_by(TOPK - 1, by_count);
        }
        self.top.clear();
        self.top.extend(all.iter().take(TOPK));
        // hot が大きすぎたら下限を上げて減らす(上位 TOPK 番目の c2 - 4 まで)
        if all.len() > 8 * TOPK {
            let new_thr = all[TOPK - 1].0.saturating_sub(4).max(3);
            if new_thr > self.thr {
                self.thr = new_thr;
                self.hot.clear();
                self.hot.extend(all.iter().filter(|x| x.0 >= new_thr).map(|x| x.1));
            }
        }
    }
}

fn median(v: &mut [f64]) -> f64 {
    let n = v.len();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// 最小二乗の直線 y = a + b x(np.polyfit(x, y, 1) と同じ)。戻り値 (b, a)
fn polyfit1(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = x.len() as f64;
    let xm = x.iter().sum::<f64>() / n;
    let ym = y.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (&a, &b) in x.iter().zip(y) {
        sxy += (a - xm) * (b - ym);
        sxx += (a - xm) * (a - xm);
    }
    let b = sxy / sxx;
    (b, ym - b * xm)
}

#[allow(clippy::too_many_arguments)]
fn refine(
    al: f64,
    h: usize,
    s: usize,
    center: f64,
    now_frame: f64,
    det_from: f64,
    tq: &[f64],
    tr: &[f64],
) -> Option<Estimate> {
    let (mut a, mut b) = (center, al);
    let n = tq.len();
    let mut m: Vec<bool> = (0..n).map(|i| (tr[i] - (a + b * tq[i])).abs() <= 1.5 * OBIN).collect();
    let mut x = Vec::new();
    let mut y = Vec::new();
    for tol in [6.0, 3.0, 2.0] {
        x.clear();
        y.clear();
        for i in 0..n {
            if m[i] {
                x.push(tq[i]);
                y.push(tr[i]);
            }
        }
        if x.len() < 3 {
            return None;
        }
        let (mn, mx) = x.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        let span = mx - mn;
        let mut fixed = true;
        if span * FRAME_SEC >= 3.0 && x.len() >= 8 {
            let (bb, aa) = polyfit1(&x, &y);
            if 0.88 < bb && bb < 1.12 {
                b = bb;
                a = aa;
                fixed = false;
            }
        }
        if fixed {
            b = al;
            let mut d: Vec<f64> = x.iter().zip(&y).map(|(&xx, &yy)| yy - b * xx).collect();
            a = median(&mut d);
        }
        for i in 0..n {
            m[i] = (tr[i] - (a + b * tq[i])).abs() <= tol;
        }
    }
    // 確信度: 直線に乗った一致(入力側アンカー時刻の重複は数えない)を、新しいものほど重く数える
    let mut ut: Vec<f64> = (0..n).filter(|&i| m[i] && tq[i] >= det_from).map(|i| tq[i]).collect();
    ut.sort_by(|a, b| a.partial_cmp(b).unwrap());
    ut.dedup();
    if ut.len() < 3 {
        return None;
    }
    let conf: f64 = ut.iter().map(|&u| (-(now_frame - u) * FRAME_SEC / CONF_TAU).exp()).sum();
    let pos = frame_to_sec(a + b * now_frame);
    Some(Estimate { song: s, pos, speed: b, conf, hyp: h, a, b })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::resample;
    use crate::library::{build_song_hashes, SongInfo};
    use crate::peaks::tests::synth;

    impl Shard {
        /// 差分で更新した度数と候補の集合が、窓の一致から数え直したものと同じか
        fn check_counts(&self) {
            let mut full: HashMap<u64, u32> = HashMap::new();
            for &(_, k) in &self.det {
                *full.entry(k).or_insert(0) += 1;
            }
            for (&k, &c) in &full {
                assert_eq!(self.c_of(k), c);
            }
            let total: u32 = self.counts.values().map(|b| b.iter().sum::<u32>()).sum();
            assert_eq!(total as usize, self.det.len());
            let g = |k: u64| full.get(&k).copied().unwrap_or(0);
            let hot: HashSet<u64> =
                full.keys().cloned().filter(|&k| g(k.wrapping_sub(1)) + g(k) + g(k + 1) >= self.thr).collect();
            let mine: HashSet<u64> = self.hot.iter().cloned().collect();
            assert_eq!(hot, mine);
        }
    }

    fn lib3() -> Arc<Library> {
        lib3_kind(HashKind::Pair20)
    }

    fn lib3_kind(kind: HashKind) -> Arc<Library> {
        let mut songs = Vec::new();
        let mut hs = Vec::new();
        for i in 0..3 {
            let x = synth(30.0, 100 + i as u64);
            let h = build_song_hashes(&x, kind);
            songs.push(SongInfo {
                id: i,
                name: format!("s{i}"),
                path: String::new(),
                duration: 30.0,
                n_peaks: h.n_peaks,
                n_hashes: h.hashes.len(),
                size: 0,
                mtime: 0,
            });
            hs.push(h);
        }
        Arc::new(Library::from_songs(songs, &hs, kind))
    }

    fn run(m: &mut StreamingMatcher, q: &[f32], check: bool) -> Vec<Estimate> {
        let mut est = Vec::new();
        for c in q.chunks(8000) {
            est = m.push(c);
            if check {
                m.shards.iter().for_each(Shard::check_counts);
            }
        }
        est
    }

    #[test]
    fn finds_song_and_position() {
        let lib = lib3();
        let x = synth(30.0, 101);
        let q = &x[5 * 16000..17 * 16000];
        let mut m = StreamingMatcher::new(lib, Method::A);
        let est = run(&mut m, q, true);
        assert!(!est.is_empty());
        let e = est[0];
        assert_eq!(e.song, 1);
        assert!((e.pos - 17.0).abs() < 0.03, "{e:?}");
        assert!((e.speed - 1.0).abs() < 0.01, "{e:?}");
        assert!(e.conf > 10.0, "{e:?}");
    }

    #[test]
    fn workers_do_not_change_results() {
        let lib = lib3();
        let x = synth(30.0, 101);
        let mut one = StreamingMatcher::with_workers(lib.clone(), Method::ABC, 1);
        let mut many = StreamingMatcher::with_workers(lib, Method::ABC, 4);
        for c in x.chunks(8000) {
            let f = |v: Vec<Estimate>| -> Vec<_> { v.iter().map(|e| (e.song, e.hyp, e.pos.to_bits(), e.conf.to_bits())).collect() };
            assert_eq!(f(one.push(c)), f(many.push(c)));
        }
        assert!(one.n_matches_total() > 0);
    }

    #[test]
    fn finds_tempo_and_pitch_change() {
        // 3% 速く(音の高さも上がる。レコードの回転を上げたのと同じ)
        let lib = lib3();
        let x = synth(30.0, 102);
        let q = resample(&x[3 * 16000..20 * 16000], 16480, 16000);
        let mut m = StreamingMatcher::new(lib, Method::ABC);
        let est = run(&mut m, &q, false);
        let e = est[0];
        assert_eq!(e.song, 2);
        let want = 3.0 + q.len() as f64 / 16000.0 * 1.03;
        assert!((e.pos - want).abs() < 0.05, "{e:?} {want}");
        assert!((e.speed - 1.03).abs() < 0.01, "{e:?}");
    }

    #[test]
    fn triplet_hash_finds_song_and_tempo() {
        let lib = lib3_kind(HashKind::Triplet32);
        let x = synth(30.0, 101);
        let mut m = StreamingMatcher::new(lib.clone(), Method::A);
        let est = run(&mut m, &x[5 * 16000..17 * 16000], true);
        assert_eq!(est[0].song, 1);
        assert!((est[0].pos - 17.0).abs() < 0.03, "{:?}", est[0]);
        let x = synth(30.0, 102);
        let q = resample(&x[3 * 16000..20 * 16000], 16480, 16000);
        let mut m = StreamingMatcher::new(lib, Method::ABC);
        let e = run(&mut m, &q, false)[0];
        assert_eq!(e.song, 2);
        assert!((e.speed - 1.03).abs() < 0.01, "{e:?}");
    }

    #[test]
    fn library_roundtrip() {
        for kind in [HashKind::Pair20, HashKind::Triplet32] {
            let lib = lib3_kind(kind);
            let dir = std::env::temp_dir().join(format!("matcher-test-{:?}-{}", kind, std::process::id()));
            lib.save(&dir).unwrap();
            let l2 = Library::load(&dir).unwrap();
            assert_eq!(l2.kind, kind);
            assert_eq!(l2.n_entries(), lib.n_entries());
            let (a, b) = (lib.song_hashes(), l2.song_hashes());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(x.hashes, y.hashes);
                assert_eq!(x.t, y.t);
            }
            // 引いた結果も同じ
            for &h in a[1].hashes.iter().take(200) {
                assert_eq!(lib.lookup(h), l2.lookup(h));
                assert!(!lib.lookup(h).is_empty());
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn silence_gives_nothing() {
        let lib = lib3();
        let mut m = StreamingMatcher::new(lib, Method::A);
        let est = run(&mut m, &vec![0.0f32; 16000 * 5], true);
        assert!(est.is_empty());
    }
}
