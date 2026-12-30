//! 照合器の候補から曲の直線を拾って追い、直線ごとに「直近の一致数」を数える(ADR 0006 の 1〜3)。
//!
//! - 追い始め: 第 1 候補が同じ曲・同じ位置(前の時点の推定を速度で進めた位置から START_TOL 秒以内)で 2 時点続いたとき。
//!   同じ曲で SAME_TOL 秒以内の直線を既に追っていれば増やさない。追うのは MAX_LINES 本まで。
//!   超えるときは、追い始める直線も含めて、いまの hits が少ない直線、同じなら hits が 1 以上だった時点が少ない直線、
//!   それも同じなら古い直線をやめる(追い始める直線がいちばん少なければ、追い始めない)
//! - 置き換え: 上位 3 候補に、同じ曲で直線のいまの位置から SAME_TOL 秒以内のものがあり、その候補の直線の hits が
//!   いまの直線の hits 以上なら、直線をその候補のものにする
//! - 数え方: 入力の直近 DET_WIN 秒のピーク対を直線の候補が出た仮説(テンポ倍率と音の高さのずれ)でハッシュにし、その曲のピーク対から引く。
//!   原曲フレームが直線から ±HIT_TOL フレーム以内なら一致。一致のあった入力側アンカー(重複は 1 つ)のうち、
//!   直近 RECENT_SEC 秒のものの数が hits
//! - やめる: hits が 0 の状態が DROP_SEC 秒続いた直線

use std::io;
use std::sync::Arc;

use crate::library::{Library, PairsFile};
use crate::matcher::{Estimate, Hypothesis, DET_WIN};
use crate::peaks::{frame_to_sec, hash_pair, make_pairs, HashParams, Pair, Peak, DT_MAX_QUERY, FRAME_SEC};

pub const START_TOL: f64 = 0.2;
pub const SAME_TOL: f64 = 1.0;
pub const MAX_LINES: usize = 2;
/// [フレーム]
pub const HIT_TOL: f64 = 2.0;
pub const RECENT_SEC: f64 = 2.0;
pub const DROP_SEC: f64 = 10.0;
/// 置き換えに使う候補の数(live が出力する数と同じ)
const N_CANDS: usize = 3;

/// 曲のピーク対の引き先
pub enum PairSource {
    /// 20 ビットの照合データ(ハッシュがピーク対そのもの)。全曲の表を引いて曲で絞る
    Library(Arc<Library>),
    /// 32 ビットの照合データの pairs.bin。追い始めた曲のぶんだけを読む
    File(PairsFile),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Follow {
    pub song: usize,
    /// 現在時刻での原曲の位置 [s]
    pub pos: f64,
    pub speed: f64,
    pub hits: usize,
}

/// 曲のピーク対((ハッシュ, 原曲フレーム) の順)
type SongPairs = Arc<Vec<(u32, u32)>>;

#[derive(Clone)]
struct Line {
    song: usize,
    /// 原曲フレーム = a + b × 入力フレーム
    a: f64,
    b: f64,
    /// 候補が出た仮説のハッシュの作り方
    hp: HashParams,
    /// File のときの曲のピーク対。同じ曲の直線どうしで共有する
    pairs: Option<SongPairs>,
    /// 最後に hits が 1 以上だった時点 [フレーム]
    last_hit: f64,
    /// いまの時点の hits
    hits: usize,
    /// hits が 1 以上だった時点の数
    n_hit: u32,
}

impl Line {
    fn pos(&self, now_frame: f64) -> f64 {
        frame_to_sec(self.a + self.b * now_frame)
    }
}

pub struct Follower {
    src: PairSource,
    /// 追い始めた順(古い順)
    lines: Vec<Line>,
    /// 前の時点の第 1 候補 (曲, 位置, 速度, その時点のフレーム)
    prev: Option<(usize, f64, f64, f64)>,
    pairs: Vec<Pair>,
}

impl Follower {
    pub fn new(src: PairSource) -> Self {
        Self { src, lines: Vec::new(), prev: None, pairs: Vec::new() }
    }

    /// 照合器を作り直したとき(フレーム番号が 0 からになる)
    pub fn reset(&mut self) {
        self.lines.clear();
        self.prev = None;
    }

    /// 照合器の 1 時点ごとに呼ぶ。est は確信度の高い順の推定、hyps は照合器の仮説(est の hyp で引く)、
    /// peaks は直近 DET_WIN 秒の確定したピーク(時刻順)、now_frame は現在時刻のフレーム。
    /// 戻り値は追っている直線(追い始めた順)と、pairs.bin を読めなかったときのエラー。
    /// 読めなかった曲の直線は増やさないが、追えている直線はそのまま返す
    pub fn update(
        &mut self,
        est: &[Estimate],
        hyps: &[Hypothesis],
        peaks: &[Peak],
        now_frame: f64,
    ) -> (Vec<Follow>, Option<io::Error>) {
        let det_from = (now_frame - DET_WIN / FRAME_SEC).floor() as i64;
        self.pairs.clear();
        make_pairs(peaks, DT_MAX_QUERY, Some((det_from, i64::MAX)), &mut self.pairs);

        let mut lines = std::mem::take(&mut self.lines);
        for l in lines.iter_mut() {
            l.hits = self.count(l, now_frame);
            let p = l.pos(now_frame);
            if let Some(e) = est.iter().take(N_CANDS).find(|e| e.song == l.song && (e.pos - p).abs() <= SAME_TOL) {
                // 雑音の中の候補は直線がずれていることがある。一致が減る候補には置き換えない
                let cand = Line { a: e.a, b: e.b, hp: hyps[e.hyp].hp, pairs: l.pairs.clone(), ..*l };
                let hits = self.count(&cand, now_frame);
                if hits >= l.hits {
                    *l = Line { hits, ..cand };
                }
            }
            if l.hits > 0 {
                l.last_hit = now_frame;
                l.n_hit += 1;
            }
        }
        self.lines = lines;

        let mut err = None;
        if let Some(e) = est.first() {
            let steady = self.prev.is_some_and(|(s, pos, speed, f)| {
                s == e.song && (e.pos - (pos + speed * (now_frame - f) * FRAME_SEC)).abs() <= START_TOL
            });
            let tracked = self.lines.iter().any(|l| l.song == e.song && (l.pos(now_frame) - e.pos).abs() <= SAME_TOL);
            if steady && !tracked {
                match self.song_pairs(e.song) {
                    Ok(pairs) => {
                        let mut l = Line { song: e.song, a: e.a, b: e.b, hp: hyps[e.hyp].hp, pairs, last_hit: now_frame, hits: 0, n_hit: 0 };
                        l.hits = self.count(&l, now_frame);
                        self.lines.push(l);
                        if self.lines.len() > MAX_LINES {
                            // 鳴っている曲の直線を残す: いま一致が少ないもの、同じならこれまで一致した時点が少ないもの、
                            // それも同じなら古いものをやめる。追い始める直線も比べる(一致のない候補で、一致のある直線を押し出さない)
                            let i = (0..self.lines.len()).min_by_key(|&i| (self.lines[i].hits, self.lines[i].n_hit)).unwrap();
                            self.lines.remove(i);
                        }
                    }
                    Err(x) => err = Some(x),
                }
            }
            self.prev = Some((e.song, e.pos, e.speed, now_frame));
        } else {
            self.prev = None;
        }

        self.lines.retain(|l| (now_frame - l.last_hit) * FRAME_SEC < DROP_SEC);
        let out = self.lines.iter().map(|l| Follow { song: l.song, pos: l.pos(now_frame), speed: l.b, hits: l.hits }).collect();
        (out, err)
    }

    fn song_pairs(&mut self, song: usize) -> io::Result<Option<SongPairs>> {
        match &mut self.src {
            PairSource::Library(_) => Ok(None),
            PairSource::File(f) => {
                if let Some(p) = self.lines.iter().find(|l| l.song == song).and_then(|l| l.pairs.clone()) {
                    return Ok(Some(p));
                }
                Ok(Some(Arc::new(f.read_song(song)?)))
            }
        }
    }

    /// 直線 l の hits(make_pairs の結果は self.pairs にある)
    fn count(&self, l: &Line, now_frame: f64) -> usize {
        let mut hit: Vec<i64> = Vec::new();
        for pr in &self.pairs {
            // make_pairs はアンカーの順に出すので、同じアンカーは続いて並ぶ
            if hit.last() == Some(&pr.t1) {
                continue;
            }
            let Some(h) = hash_pair(pr, &l.hp) else { continue };
            let want = l.a + l.b * pr.t1 as f64;
            let ok = match (&l.pairs, &self.src) {
                (Some(v), _) => {
                    let lo = v.partition_point(|x| x.0 < h);
                    v[lo..].iter().take_while(|x| x.0 == h).any(|x| (x.1 as f64 - want).abs() <= HIT_TOL)
                }
                (None, PairSource::Library(lib)) => lib
                    .lookup(h)
                    .iter()
                    .any(|&e| Library::entry_song(e) == l.song && (Library::entry_t(e) as f64 - want).abs() <= HIT_TOL),
                (None, PairSource::File(_)) => unreachable!("File の直線は追い始めにピーク対を読んである"),
            };
            if ok {
                hit.push(pr.t1);
            }
        }
        hit.iter().filter(|&&u| (now_frame - u as f64) * FRAME_SEC <= RECENT_SEC).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{song_pairs, PairsWriter, SongHashes, SongInfo};
    use crate::matcher::{Method, StreamingMatcher, SEMI};
    use crate::peaks::tests::synth;
    use crate::peaks::{extract_peaks, sec_to_frame, HashKind, SR};

    /// 1 秒 = 125 フレーム
    const SEC: f64 = 1.0 / FRAME_SEC;

    fn info(i: usize) -> SongInfo {
        SongInfo { id: i, name: format!("s{i}"), path: String::new(), duration: 0.0, n_peaks: 0, n_hashes: 0, size: 0, mtime: 0 }
    }

    /// 曲ごとの (ハッシュ, 原曲フレーム) から 20 ビットの照合データを作る
    fn lib_of(songs: &[Vec<(u32, u32)>]) -> Arc<Library> {
        let hs: Vec<SongHashes> = songs
            .iter()
            .map(|v| SongHashes { hashes: v.iter().map(|x| x.0).collect(), t: v.iter().map(|x| x.1).collect(), n_peaks: 0 })
            .collect();
        Arc::new(Library::from_songs((0..songs.len()).map(info).collect(), &hs, HashKind::Pair20))
    }

    /// アンカー t ごとに、t と t+5 にピークを置く(アンカーどうしは 60 フレーム以上離すこと)
    fn peaks_at(anchors: &[i64]) -> Vec<Peak> {
        let mut v = Vec::new();
        for &t in anchors {
            v.push(Peak { t, logf: 50.0, sal: 20.0 });
            v.push(Peak { t: t + 5, logf: 55.0, sal: 20.0 });
        }
        v
    }

    /// peaks_at のアンカーのピーク対(t, t+5)のハッシュ
    fn anchor_hash() -> u32 {
        hash_pair(&Pair { t1: 0, l1: 50.0, l2: 55.0, dt: 5 }, &HashParams::IDENTITY).unwrap()
    }

    /// 曲 song の直線 原曲フレーム = a + 入力フレーム(速度 1)の推定
    fn est(song: usize, a: f64, now_frame: f64) -> Estimate {
        Estimate { song, pos: frame_to_sec(a + now_frame), speed: 1.0, conf: 10.0, hyp: 0, a, b: 1.0 }
    }

    /// 仮説 0 はそのまま、仮説 1 は入力の音の高さが 1 半音高い
    fn hyps() -> Vec<Hypothesis> {
        let mk = |shift: f64, kind: char| Hypothesis { alpha: 1.0, shift, kind, hp: HashParams { alpha: 1.0, shift, shift_f32: true } };
        vec![mk(0.0, 'A'), mk(SEMI, 'B')]
    }

    fn step(f: &mut Follower, est: &[Estimate], peaks: &[Peak], now_frame: f64) -> Vec<Follow> {
        let (fl, err) = f.update(est, &hyps(), peaks, now_frame);
        assert!(err.is_none());
        fl
    }

    /// 2 時点続けて同じ直線を第 1 候補にして、追い始めさせる
    fn start(f: &mut Follower, song: usize, a: f64, now_frame: f64) -> Vec<Follow> {
        step(f, &[est(song, a, now_frame - 0.5 * SEC)], &[], now_frame - 0.5 * SEC);
        step(f, &[est(song, a, now_frame)], &[], now_frame)
    }

    #[test]
    fn hits_within_two_frames_in_last_two_seconds() {
        let now = 2000.0;
        let a = 1000.0;
        let h = anchor_hash();
        let anchors = [1600, 1700, 1760, 1820, 1880, 1940];
        // 直線からのずれ: 1600 は窓の 6 秒に入るが直近 2 秒より前。1760 は直近 2 秒の端(2000 - 249 = 1751 より後)
        let off = [0i64, 2, -2, 3, -3, 0];
        let mut song: Vec<(u32, u32)> = anchors.iter().zip(off).map(|(&t, d)| (h, (a as i64 + t + d) as u32)).collect();
        song.sort_unstable();
        // 別の曲に、ずれのない一致を置く(数えない)
        let other: Vec<(u32, u32)> = anchors.iter().map(|&t| (h, (a as i64 + t + 1) as u32)).collect();
        let lib = lib_of(&[song, other]);
        let mut f = Follower::new(PairSource::Library(lib));
        let fl = start(&mut f, 0, a, now);
        // 1700(+2) は直近 2 秒より前((2000 - 1700) × 8 ms = 2.4 秒)、1760(-2) と 1940(0) が一致。1820(+3) と 1880(-3) は外れ
        assert_eq!(fl.len(), 1);
        assert_eq!(fl[0].hits, 0, "追い始めの時点ではピークを渡していない");
        let fl = step(&mut f, &[], &peaks_at(&anchors), now);
        assert_eq!(fl[0].hits, 2);
        // 2 秒の境目: 1760 は 1.92 秒前、1749 にずらすと 2.008 秒前
        let mut song: Vec<(u32, u32)> = vec![(h, (a as i64 + 1749) as u32), (h, (a as i64 + 1760) as u32)];
        song.sort_unstable();
        let mut f = Follower::new(PairSource::Library(lib_of(&[song])));
        start(&mut f, 0, a, now);
        assert_eq!(step(&mut f, &[], &peaks_at(&[1749, 1760 + 60]), now)[0].hits, 0);
        assert_eq!(step(&mut f, &[], &peaks_at(&[1660, 1760]), now)[0].hits, 1);
    }

    #[test]
    fn counts_hits_with_the_pitch_shift_of_the_hypothesis() {
        let h = anchor_hash();
        let (a, now) = (1000.0, 2000.0);
        let anchors = [1800i64, 1900];
        let song: Vec<(u32, u32)> = anchors.iter().map(|&t| (h, (a as i64 + t) as u32)).collect();
        // 入力は 1 半音高い
        let mut peaks = peaks_at(&anchors);
        for p in peaks.iter_mut() {
            p.logf += SEMI as f32;
        }
        for (hyp, want) in [(1, 2), (0, 0)] {
            let mut f = Follower::new(PairSource::Library(lib_of(&[song.clone()])));
            let e = Estimate { hyp, ..est(0, a, now) };
            step(&mut f, &[e], &[], now);
            assert_eq!(step(&mut f, &[e], &peaks, now)[0].hits, want, "仮説 {hyp}");
        }
    }

    #[test]
    fn starts_after_two_steady_steps() {
        let lib = lib_of(&[vec![], vec![]]);
        let mut f = Follower::new(PairSource::Library(lib));
        let t0 = 1000.0;
        assert!(step(&mut f, &[est(0, 500.0, t0)], &[], t0).is_empty(), "1 時点では追わない");
        // 0.2 秒を超えて位置が飛んだら続いたことにならない
        let t1 = t0 + 0.5 * SEC;
        assert!(step(&mut f, &[est(0, 500.0 + 0.21 * SEC, t1)], &[], t1).is_empty());
        // 0.2 秒以内なら追い始める
        let t2 = t1 + 0.5 * SEC;
        let fl = step(&mut f, &[est(0, 500.0 + 0.4 * SEC, t2)], &[], t2);
        assert_eq!(fl.len(), 1);
        assert_eq!(fl[0].song, 0);
        assert!((fl[0].pos - frame_to_sec(500.0 + 0.4 * SEC + t2)).abs() < 1e-9);
        // 間に候補なしの時点があれば、続いたことにならない
        let t3 = t2 + 0.5 * SEC;
        step(&mut f, &[], &[], t3);
        let t4 = t3 + 0.5 * SEC;
        assert_eq!(step(&mut f, &[est(1, 0.0, t4)], &[], t4).len(), 1);
        // 曲が変われば続いたことにならない
        let mut f = Follower::new(PairSource::Library(lib_of(&[vec![], vec![]])));
        step(&mut f, &[est(0, 0.0, t0)], &[], t0);
        assert!(step(&mut f, &[est(1, 0.0, t1)], &[], t1).is_empty());
    }

    #[test]
    fn keeps_two_newest_lines_and_no_duplicates() {
        let lib = lib_of(&[vec![], vec![]]);
        let mut f = Follower::new(PairSource::Library(lib));
        let t = 1000.0;
        start(&mut f, 0, 0.0, t);
        // 同じ曲で 1 秒以内の直線は増やさない
        let fl = start(&mut f, 0, 0.9 * SEC, t + 2.0 * SEC);
        assert_eq!(fl.len(), 1);
        // 同じ曲でも 1 秒より離れていれば別の直線
        let fl = start(&mut f, 0, 30.0 * SEC, t + 4.0 * SEC);
        assert_eq!(fl.len(), 2);
        // 3 本目を追い始めると、いちばん古い直線をやめる
        let t5 = t + 6.0 * SEC;
        let fl = start(&mut f, 1, 0.0, t5);
        assert_eq!(fl.len(), 2);
        assert_eq!(fl[0].song, 0);
        assert!((fl[0].pos - frame_to_sec(30.0 * SEC + t5)).abs() < 1e-9);
        assert_eq!(fl[1].song, 1);
    }

    #[test]
    fn replaces_line_with_near_candidate() {
        let lib = lib_of(&[vec![], vec![]]);
        let mut f = Follower::new(PairSource::Library(lib));
        let t = 1000.0;
        start(&mut f, 0, 0.0, t);
        let t1 = t + 0.5 * SEC;
        // 3 番目の候補で、直線から 1 秒以内 → 置き換える(速度も)
        let mut near = est(0, 0.8 * SEC, t1);
        near.b = 1.02;
        near.a = 0.8 * SEC - 0.02 * t1;
        let fl = step(&mut f, &[est(1, 0.0, t1), est(1, 99.0, t1), near], &[], t1);
        assert!((fl[0].pos - near.pos).abs() < 1e-9);
        assert_eq!(fl[0].speed, 1.02);
        // 4 番目の候補や、1 秒より離れた候補では置き換えない
        let t2 = t1 + 0.5 * SEC;
        let mut fourth = vec![est(1, 0.0, t2), est(1, 99.0, t2), est(1, 199.0, t2), est(0, near.a + 0.02 * t2 + 0.1 * SEC, t2)];
        fourth[3].b = 1.0;
        let fl = step(&mut f, &fourth, &[], t2);
        assert_eq!(fl[0].speed, 1.02);
        let t3 = t2 + 0.5 * SEC;
        let far = est(0, near.a + 0.02 * t3 + 1.1 * SEC, t3);
        let fl = step(&mut f, &[far], &[], t3);
        assert_eq!(fl[0].speed, 1.02);
    }

    #[test]
    fn keeps_the_line_with_hits_and_the_better_candidate() {
        let h = anchor_hash();
        let (a, now) = (1000.0, 2000.0);
        let anchors = [1800, 1900];
        let song: Vec<(u32, u32)> = anchors.iter().map(|&t| (h, (a as i64 + t) as u32)).collect();
        let mut f = Follower::new(PairSource::Library(lib_of(&[song, vec![], vec![], vec![]])));
        start(&mut f, 0, a, now);
        assert_eq!(step(&mut f, &[], &peaks_at(&anchors), now)[0].hits, 2);
        // 0.1 秒ずれた候補は一致が 0 になるので、置き換えない
        let fl = step(&mut f, &[est(0, a + 0.1 * SEC, now)], &peaks_at(&anchors), now);
        assert!((fl[0].pos - frame_to_sec(a + now)).abs() < 1e-9);
        assert_eq!(fl[0].hits, 2);
        // 一致のない直線を 2 本追い始めても、一致のある古い直線は残る
        for song in [1, 2, 3] {
            step(&mut f, &[est(song, 0.0, now)], &peaks_at(&anchors), now);
            step(&mut f, &[est(song, 0.0, now)], &peaks_at(&anchors), now);
        }
        let fl = step(&mut f, &[], &peaks_at(&anchors), now);
        assert_eq!(fl.iter().map(|x| x.song).collect::<Vec<_>>(), vec![0, 3]);
    }

    #[test]
    fn does_not_start_a_line_with_fewer_hits_than_both() {
        let h = anchor_hash();
        let (a0, a1, now) = (1000.0, 5000.0, 2000.0);
        let anchors = [1800, 1900];
        let s0: Vec<(u32, u32)> = anchors.iter().map(|&t| (h, (a0 as i64 + t) as u32)).collect();
        let s1 = vec![(h, (a1 as i64 + 1900) as u32)];
        let mut f = Follower::new(PairSource::Library(lib_of(&[s0, s1, vec![]])));
        start(&mut f, 0, a0, now);
        start(&mut f, 1, a1, now);
        // 一致のない曲が第 1 候補で 2 時点続いても、一致のある 2 本(2 と 1)はどちらも残る
        step(&mut f, &[est(2, 0.0, now)], &peaks_at(&anchors), now);
        let fl = step(&mut f, &[est(2, 0.0, now)], &peaks_at(&anchors), now);
        assert_eq!(fl.iter().map(|x| (x.song, x.hits)).collect::<Vec<_>>(), vec![(0, 2), (1, 1)]);
    }

    #[test]
    fn returns_followed_lines_when_another_song_cannot_be_read() {
        let h = anchor_hash();
        let (a, now) = (1000.0, 2000.0);
        let dir = std::env::temp_dir().join(format!("follow-test-err-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pairs.bin");
        let mut w = PairsWriter::create(&path).unwrap();
        w.push(&[(h, (a as i64 + 1900) as u32)]).unwrap();
        w.push(&[]).unwrap();
        w.finish().unwrap();
        let mut f = Follower::new(PairSource::File(PairsFile::open(&dir, 2).unwrap().unwrap()));
        start(&mut f, 0, a, now);
        // 曲 0 を読んだあとで、ファイルを索引ごと切り詰める
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(16).unwrap();
        f.update(&[est(1, 0.0, now)], &hyps(), &peaks_at(&[1900]), now);
        let (fl, err) = f.update(&[est(1, 0.0, now)], &hyps(), &peaks_at(&[1900]), now);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.is_some());
        assert_eq!(fl.iter().map(|x| (x.song, x.hits)).collect::<Vec<_>>(), vec![(0, 1)]);
    }

    #[test]
    fn drops_line_after_ten_seconds_without_hits() {
        let h = anchor_hash();
        let a = 1000.0;
        let t0 = 2000.0;
        // t0 + 5 秒あたりで 1 回だけ一致する
        let hit_at = (t0 + 5.0 * SEC) as i64 - 20;
        let lib = lib_of(&[vec![(h, (a as i64 + hit_at) as u32)]]);
        let mut f = Follower::new(PairSource::Library(lib));
        start(&mut f, 0, a, t0);
        assert_eq!(step(&mut f, &[], &[], t0 + 9.9 * SEC).len(), 1);
        assert!(step(&mut f, &[], &[], t0 + 10.0 * SEC).is_empty(), "一致がないまま 10 秒で追うのをやめる");

        let mut f = Follower::new(PairSource::Library(lib_of(&[vec![(h, (a as i64 + hit_at) as u32)]])));
        start(&mut f, 0, a, t0);
        let fl = step(&mut f, &[], &peaks_at(&[hit_at]), t0 + 5.0 * SEC);
        assert_eq!(fl[0].hits, 1);
        // 最後の一致から数えて 10 秒
        assert_eq!(step(&mut f, &[], &[], t0 + 14.9 * SEC).len(), 1);
        assert!(step(&mut f, &[], &[], t0 + 15.0 * SEC).is_empty());
    }

    /// 合成した曲を照合器に流す。曲が鳴っている間は hits が 2 以上、無音になって 10 秒で追うのをやめる。
    /// pairs.bin から読んでも、20 ビットの照合データから引いても同じ数になる
    #[test]
    fn follows_playing_song_from_library_and_pairs_file() {
        let xs: Vec<Vec<f32>> = (0..3).map(|i| synth(30.0, 100 + i)).collect();
        let peaks: Vec<Vec<Peak>> = xs.iter().map(|x| extract_peaks(x)).collect();
        let lib = lib_of(&peaks.iter().map(|p| song_pairs(p)).collect::<Vec<_>>());
        let dir = std::env::temp_dir().join(format!("follow-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = PairsWriter::create(&dir.join("pairs.bin")).unwrap();
        for p in &peaks {
            w.push(&song_pairs(p)).unwrap();
        }
        w.finish().unwrap();
        let file = PairsFile::open(&dir, 3).unwrap().unwrap();

        let mut q = xs[1][5 * SR as usize..25 * SR as usize].to_vec();
        q.extend(vec![0.0f32; 12 * SR as usize]);
        let mut m = StreamingMatcher::new(lib.clone(), Method::A);
        let mut by_lib = Follower::new(PairSource::Library(lib));
        let mut by_file = Follower::new(PairSource::File(file));
        let mut rows = Vec::new();
        for c in q.chunks(SR as usize / 2) {
            let est = m.push(c);
            let now = m.now_frame();
            let (a, _) = by_lib.update(&est, &m.hyps, m.recent_peaks(), now);
            let (b, err) = by_file.update(&est, &m.hyps, m.recent_peaks(), now);
            assert!(err.is_none());
            assert_eq!(a, b);
            rows.push((m.samples_in() as f64 / SR as f64, a));
        }
        let _ = std::fs::remove_dir_all(&dir);
        let first = rows.iter().position(|r| !r.1.is_empty()).expect("追い始める");
        assert!(rows[first].0 < 4.0, "{}", rows[first].0);
        for (t, fl) in &rows[first..] {
            if *t <= 20.0 {
                assert_eq!(fl.len(), 1, "t={t}");
                assert_eq!(fl[0].song, 1);
                assert!(fl[0].hits >= 2, "t={t} {fl:?}");
                assert!((fl[0].pos - (5.0 + t)).abs() < 0.05, "t={t} {fl:?}");
            }
        }
        let gone = rows.iter().position(|r| r.0 > 20.0 && r.1.is_empty()).expect("無音で追うのをやめる");
        let t_gone = rows[gone].0;
        assert!((30.0..=33.0).contains(&t_gone), "{t_gone}");
        assert!(sec_to_frame(t_gone) > 0.0);
    }
}
