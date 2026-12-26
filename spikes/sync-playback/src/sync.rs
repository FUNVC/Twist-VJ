//! ADR 0001 のアンカーと、ロックの流れ(持続条件・ロック直後の速度更新・再解析・曲の差し替え・外れ)。
//!
//! 位置はフレームごとにアンカーから計算する(前のフレームの位置に足していかない):
//!   video_pos(now) = track_pos + (now - input_time + latency + nudge) × rate
//! アンカーを置き換えたときの位置の差 d は、吸収の間だけ「d × 残りの割合」を引くことで、
//! 一時的な速度の変化として吸収する(これもアンカーと時刻だけから計算する)。

use crate::data::Rec;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub input_time: f64,
    pub track_pos: f64,
    pub rate: f64,
}

impl Anchor {
    /// offset = latency + nudge(秒)
    pub fn pos(&self, now: f64, offset: f64) -> f64 {
        self.track_pos + (now - self.input_time + offset) * self.rate
    }
}

/// アンカー+吸収中の残差
#[derive(Clone, Copy, Debug)]
pub struct Mapping {
    pub anchor: Anchor,
    resid: f64,
    t0: f64,
    dur: f64,
}

impl Mapping {
    pub fn new(anchor: Anchor) -> Self {
        Mapping { anchor, resid: 0.0, t0: 0.0, dur: 0.0 }
    }
    fn remain(&self, now: f64) -> f64 {
        if self.dur <= 0.0 || self.resid == 0.0 {
            return 0.0;
        }
        (1.0 - (now - self.t0) / self.dur).clamp(0.0, 1.0)
    }
    pub fn pos(&self, now: f64, offset: f64) -> f64 {
        self.anchor.pos(now, offset) - self.resid * self.remain(now)
    }
    /// いまの見かけの速度(MV 秒 / 秒)
    pub fn speed(&self, now: f64) -> f64 {
        let r = self.remain(now);
        if r > 0.0 && r < 1.0 + 1e-12 && self.dur > 0.0 && now >= self.t0 {
            self.anchor.rate + self.resid / self.dur
        } else {
            self.anchor.rate
        }
    }
    pub fn absorbing(&self, now: f64) -> bool {
        self.remain(now) > 0.0
    }
}

#[derive(Clone, Debug)]
pub struct Params {
    pub theta: f64,
    /// 持続条件の時点数(0.5 秒ごとの結果で 1.5 秒 = 3 時点。002 の「持続 3 時点(1.5 秒)」と同じ数え方)
    pub persist_n: usize,
    /// 持続の判定で「同じ位置」とみなす差(秒)。001 の score.py と同じ 0.2
    pub consist_tol: f64,
    /// ロック中の曲で、いまの位置からこれ以上離れた結果が持続したら、位置を取り直す(秒)
    pub relock_tol: f64,
    /// ロック直後に速度を更新し続ける時間(秒)
    pub settle_sec: f64,
    /// 再解析の間隔(None = オフ)
    pub interval: Option<f64>,
    /// 再解析で、いまの位置の前後この範囲の結果だけを使う(秒)。001 の再解析(事前推定 ±1.5 秒)に合わせた
    pub reanalysis_tol: f64,
    /// follow が来ているロックで、支えがこの時間来なければ外す(秒。ADR 0006 の 7)
    pub lose_sec: f64,
    /// follow が一度も来ていないロックで、支持がこの時間来なければ外す(秒)。
    /// follow を書かない照合の側では、ADR 0006 より前と同じ時点で外すために lose_sec と分けている。仕様にない値(報告に書いた)
    pub lose_cands_sec: f64,
    /// follow で支えとみなす hits
    pub lose_hits: u32,
    /// follow が来ているロックで、hits が 1 以上のものがこの時間来なければ外す(秒)
    pub lose_zero_sec: f64,
    /// 候補待ちで外すのを待つ最大の秒数(ADR 0006 の 8)。0 なら待たない
    pub lose_hold_sec: f64,
    /// 候補待ちで見る、別の曲の第 1 候補の確信度
    pub lose_hold_theta: f64,
    /// 再解析で使う結果の数。1 = その時点の結果をそのまま使う。N > 1 = 直近 N 個の結果の中央値
    /// (照合の再解析を Rust に移していないので、001 の再解析(窓 8 秒)の代わりに直近の結果を束ねる)
    pub reanalysis_n: usize,
    /// ロック直後の速度更新で使う結果の数(1 = その時点の第 1 候補。N = ロック後の直近 N 個の中央値)
    pub settle_n: usize,
    /// 支持とみなす確信度(外すときのしきい値。theta より低くするとヒステリシスになる)
    pub lose_theta: f64,
    /// 吸収にかける時間(秒)。0 なら飛ばす
    pub absorb_sec: f64,
    /// 吸収する差の上限(秒)。これより大きい差は飛ばす
    pub absorb_max: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            theta: 8.0,
            persist_n: 3,
            consist_tol: 0.2,
            relock_tol: 1.0,
            settle_sec: 5.0,
            interval: None,
            reanalysis_tol: 1.5,
            reanalysis_n: 1,
            settle_n: 1,
            lose_theta: 8.0,
            lose_sec: 6.0,
            lose_cands_sec: 2.0,
            lose_hits: 2,
            lose_zero_sec: 3.0,
            lose_hold_sec: 4.0,
            lose_hold_theta: 6.0,
            absorb_sec: 1.0,
            absorb_max: 0.3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CorrKind {
    Settle,
    Reanalysis,
    Manual,
}

#[derive(Clone, Debug)]
pub struct Correction {
    pub t: f64,
    pub kind: CorrKind,
    /// 置き換えで生じた位置の差(新 − 旧、MV 秒)
    pub d: f64,
    pub jumped: bool,
    pub speed_before: f64,
    /// 吸収中の見かけの速度
    pub speed_during: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LockKind {
    /// 黒からのロック
    New,
    /// 別の曲への差し替え
    Switch,
    /// 同じ曲で位置を取り直した
    Reposition,
}

#[derive(Clone, Debug)]
pub enum Event {
    Lock { t: f64, song: i64, kind: LockKind },
    Corrected(Correction),
    ReanalysisFailed { t: f64 },
    Unlock { t: f64, song: i64, last: Mapping },
}

#[derive(Clone, Debug)]
pub struct Locked {
    pub song: i64,
    pub lock_t: f64,
    pub last_support: f64,
    /// hits が 1 以上のもの(follow にロック中の曲がない行では支持)が最後に来た時刻
    pub last_hit: f64,
    /// 第 1 候補が別の曲で確信度 lose_hold_theta 以上だった最後の時刻
    pub last_rival: f64,
    /// このロックの間に follow のある行が来た
    pub follow_seen: bool,
    pub next_reanalysis: Option<f64>,
}

/// ADR 0006 の 8・9 の「直近 1 秒」
const RECENT_SEC: f64 = 1.0;

/// 行 r がロック中の曲 song(いまの位置 pred)を支えるか(ADR 0006 の 6・10)。(支え, hits が 1 以上)
fn judge(p: &Params, r: &Rec, song: i64, pred: f64) -> (bool, bool) {
    let hits: Vec<u32> = r.follow.iter().flatten().filter(|f| f.song == song && (f.pos - pred).abs() <= p.relock_tol).map(|f| f.hits).collect();
    if hits.is_empty() {
        // follow にロック中の曲がない行は今の判定(どの順位でもよい。つなぎの間は古い曲が第 2 候補に下がるため)。
        // 支持があれば hits が 1 以上とみなす
        let s = r.cands.iter().any(|c| c.song == song && c.conf >= p.lose_theta && (c.pos - pred).abs() <= p.relock_tol);
        return (s, s);
    }
    (hits.iter().any(|&h| h >= p.lose_hits), hits.iter().any(|&h| h >= 1))
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Top {
    song: i64,
    pos: f64,
    speed: f64,
    t: f64,
}

pub struct Sync {
    pub p: Params,
    hist: VecDeque<Option<Top>>,
    pub locked: Option<Locked>,
    pub mapping: Option<Mapping>,
    force_reanalysis: bool,
    next_rec: usize,
    recent: VecDeque<Rec>,
    /// MV を下げた曲。別の曲がロックするまで、この曲にはロックしない
    pub banned: Option<i64>,
}

impl Sync {
    pub fn new(p: Params) -> Self {
        Sync { p, hist: VecDeque::new(), locked: None, mapping: None, force_reanalysis: false, next_rec: 0, recent: VecDeque::new(), banned: None }
    }

    /// 結果の配列の先頭 n 個を捨てたときに、読み出し位置を合わせる(live)
    pub fn shift_recs(&mut self, n: usize) {
        self.next_rec = self.next_rec.saturating_sub(n);
    }

    /// ロックを外す(ban = true なら、別の曲がロックするまでこの曲にはロックしない)
    pub fn release(&mut self, now: f64, ban: bool) -> Option<Event> {
        let l = self.locked.take()?;
        let m = self.mapping.take()?;
        if ban {
            self.banned = Some(l.song);
        }
        Some(Event::Unlock { t: now, song: l.song, last: m })
    }

    /// 手動の再ロック(次に届く結果で再解析する)
    pub fn request_relock(&mut self) {
        self.force_reanalysis = true;
    }

    pub fn set_interval(&mut self, iv: Option<f64>, now: f64) {
        self.p.interval = iv;
        if let Some(l) = self.locked.as_mut() {
            l.next_reanalysis = iv.map(|i| now + i);
        }
    }

    /// 結果の読み出し位置を時刻 t0 まで飛ばす(play の --start 用。それより前の結果は届かなかったことにする)
    pub fn skip_until(&mut self, recs: &[Rec], t0: f64) {
        while self.next_rec < recs.len() && recs[self.next_rec].t < t0 {
            self.next_rec += 1;
        }
    }

    /// 時刻 now までに届いた結果を時刻順に処理する。先の時刻の結果は見ない
    pub fn advance(&mut self, recs: &[Rec], now: f64, events: &mut Vec<Event>) {
        while self.next_rec < recs.len() && recs[self.next_rec].t <= now {
            let r = &recs[self.next_rec];
            self.next_rec += 1;
            self.feed(r, events);
        }
    }

    /// 持続条件を確かめている途中の曲(いまのロックと違う曲・位置が、直近の結果の第 1 候補にある)。
    /// (曲, 続いた時点数)
    pub fn checking(&self) -> Option<(i64, usize)> {
        let cur = (*self.hist.back()?)?;
        if Some(cur.song) == self.banned {
            return None;
        }
        if let (Some(l), Some(m)) = (&self.locked, &self.mapping) {
            if l.song == cur.song && (m.pos(cur.t, 0.0) - cur.pos).abs() <= self.p.relock_tol {
                return None;
            }
        }
        let mut n = 1;
        for h in self.hist.iter().rev().skip(1) {
            match h {
                Some(h) if h.song == cur.song && (h.pos + h.speed * (cur.t - h.t) - cur.pos).abs() <= self.p.consist_tol => n += 1,
                _ => break,
            }
        }
        Some((cur.song, n))
    }

    fn persisted(&self) -> Option<Top> {
        let n = self.p.persist_n.max(1);
        if self.hist.len() < n {
            return None;
        }
        let cur = (*self.hist.back()?)?;
        for h in self.hist.iter().rev().skip(1).take(n - 1) {
            let h = (*h)?;
            if h.song != cur.song || (h.pos + h.speed * (cur.t - h.t) - cur.pos).abs() > self.p.consist_tol {
                return None;
            }
        }
        Some(cur)
    }

    fn correct(&mut self, a: Anchor, now: f64, kind: CorrKind) -> Correction {
        let m = self.mapping.as_mut().expect("ロック中");
        let cur = m.pos(now, 0.0);
        let speed_before = m.speed(now);
        let d = a.pos(now, 0.0) - cur;
        let jumped = d.abs() > self.p.absorb_max || self.p.absorb_sec <= 0.0;
        let mut nm = Mapping::new(a);
        let speed_during;
        if jumped || d == 0.0 {
            speed_during = a.rate;
        } else {
            nm.resid = d;
            nm.t0 = now;
            nm.dur = self.p.absorb_sec;
            speed_during = a.rate + d / self.p.absorb_sec;
        }
        *m = nm;
        Correction { t: now, kind, d, jumped, speed_before, speed_during }
    }

    /// 直近 n 個の結果から、曲 song の、いまの位置付近(tol 以内)の候補を集め、時刻 now の位置に直して中央値を取る。
    /// 半分以上の結果に候補がなければ None
    fn estimate(&self, m: &Mapping, song: i64, now: f64, n: usize, tol: f64, only_top: bool) -> Option<Anchor> {
        let mut ps = Vec::new();
        let mut ss = Vec::new();
        for rr in self.recent.iter().rev().take(n.max(1)) {
            let pr = m.pos(rr.t, 0.0);
            let it = rr.cands.iter().take(if only_top { 1 } else { usize::MAX });
            if let Some(c) = it.filter(|c| c.song == song && c.conf >= self.p.theta && (c.pos - pr).abs() <= tol).next() {
                ps.push(c.pos + c.speed * (now - rr.t));
                ss.push(c.speed);
            }
        }
        if ps.len() < n.max(1).div_ceil(2) {
            return None;
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            v[v.len() / 2]
        };
        Some(Anchor { input_time: now, track_pos: med(&mut ps), rate: med(&mut ss) })
    }

    fn feed(&mut self, r: &Rec, ev: &mut Vec<Event>) {
        let p = self.p.clone();
        self.recent.push_back(r.clone());
        while self.recent.len() > p.reanalysis_n.max(p.settle_n).max(1) {
            self.recent.pop_front();
        }
        let top = r.cands.first().filter(|c| c.conf >= p.theta).map(|c| Top { song: c.song, pos: c.pos, speed: c.speed, t: r.t });
        self.hist.push_back(top);
        while self.hist.len() > p.persist_n.max(1) + 1 {
            self.hist.pop_front();
        }
        let now = r.t;
        // 支え。1 の位置の取り直しでも使うので、ロックし直す前に決める
        let judged = match (&self.locked, &self.mapping) {
            (Some(l), Some(m)) => Some(judge(&p, r, l.song, m.pos(now, 0.0))),
            _ => None,
        };

        // 1. 持続条件を満たした第 1 候補が、いまのロックと違えば(曲違い、または同じ曲で位置が離れている)ロックし直す。
        //    follow が来ているロックで直近 1 秒以内に支えがあれば、同じ曲の別の位置には取り直さない(ADR 0006 の 9)
        if let Some(pt) = self.persisted().filter(|pt| Some(pt.song) != self.banned) {
            let kind = match (&self.locked, &self.mapping) {
                (None, _) => Some(LockKind::New),
                (Some(l), _) if l.song != pt.song => Some(LockKind::Switch),
                (Some(l), Some(m)) if (m.pos(now, 0.0) - pt.pos).abs() > p.relock_tol => {
                    let following = l.follow_seen || r.follow.is_some();
                    let supported = judged.is_some_and(|(s, _)| s) || now - l.last_support <= RECENT_SEC;
                    (!(following && supported)).then_some(LockKind::Reposition)
                }
                _ => None,
            };
            if let Some(kind) = kind {
                self.banned = None;
                self.mapping = Some(Mapping::new(Anchor { input_time: now, track_pos: pt.pos, rate: pt.speed }));
                self.locked = Some(Locked {
                    song: pt.song,
                    lock_t: now,
                    last_support: now,
                    last_hit: now,
                    last_rival: f64::NEG_INFINITY,
                    follow_seen: r.follow.is_some(),
                    next_reanalysis: p.interval.map(|i| now + i),
                });
                ev.push(Event::Lock { t: now, song: pt.song, kind });
                return;
            }
        }

        let Some(l) = self.locked.clone() else { return };
        let m = self.mapping.expect("ロック中");
        let pred = m.pos(now, 0.0);

        // 2. 支え・hits・別の曲の第 1 候補を記録する
        let (support, hit) = judged.expect("ロック中");
        let lk = self.locked.as_mut().unwrap();
        if support {
            lk.last_support = now;
        }
        if hit {
            lk.last_hit = now;
        }
        lk.follow_seen |= r.follow.is_some();
        if r.cands.first().is_some_and(|c| c.song != l.song && c.conf >= p.lose_hold_theta) {
            lk.last_rival = now;
        }

        // 3. ロック直後は、第 1 候補が同じ曲・同じ位置なら毎回アンカーを置き換える(速度の更新)
        if now - l.lock_t <= p.settle_sec {
            let top_ok = top.map(|t| t.song == l.song && (t.pos - pred).abs() <= p.relock_tol).unwrap_or(false);
            // settle_n = 1 なら第 1 候補をそのまま。N > 1 なら、ロック後の結果だけで直近 N 個の中央値
            let n = p.settle_n.min(self.recent.iter().filter(|rr| rr.t >= l.lock_t).count()).max(1);
            if top_ok {
                if let Some(a) = self.estimate(&m, l.song, now, n, p.relock_tol, true) {
                    let c = self.correct(a, now, CorrKind::Settle);
                    ev.push(Event::Corrected(c));
                }
            }
        } else {
            // 4. 再解析(間隔ごと、または手動)。ロック中の曲の、いまの位置付近の結果だけを使う
            let due = l.next_reanalysis.map(|t| now >= t).unwrap_or(false);
            if due || self.force_reanalysis {
                let kind = if self.force_reanalysis { CorrKind::Manual } else { CorrKind::Reanalysis };
                self.force_reanalysis = false;
                let latest_ok = r.cands.iter().any(|c| c.song == l.song && c.conf >= p.theta && (c.pos - pred).abs() <= p.reanalysis_tol);
                match self.estimate(&m, l.song, now, p.reanalysis_n, p.reanalysis_tol, false).filter(|_| latest_ok) {
                    Some(a) => {
                        let c = self.correct(a, now, kind);
                        ev.push(Event::Corrected(c));
                    }
                    None => ev.push(Event::ReanalysisFailed { t: now }),
                }
                if let Some(lk) = self.locked.as_mut() {
                    lk.next_reanalysis = p.interval.map(|i| now + i);
                }
            }
        }

        // 5. 支えが途絶えたら外す(黒に戻す)。follow が一度も来ていないロックは、follow のない照合の側と同じ判定
        let l = self.locked.as_ref().unwrap();
        let lose = if l.follow_seen {
            // ADR 0006 の 7 の 2 つの条件それぞれで、秒数を越えた分の大きいほう
            let over = (now - l.last_support - p.lose_sec).max(now - l.last_hit - p.lose_zero_sec);
            // 8. 直近 1 秒以内に別の曲が第 1 候補に出ていれば、越えてから lose_hold_sec までは待つ
            let hold = now - l.last_rival <= RECENT_SEC && over <= p.lose_hold_sec;
            over > 0.0 && !hold
        } else {
            now - l.last_support > p.lose_cands_sec
        };
        if lose {
            let song = l.song;
            let last = self.mapping.take().unwrap();
            self.locked = None;
            ev.push(Event::Unlock { t: now, song, last });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_formula() {
        let a = Anchor { input_time: 10.0, track_pos: 5.0, rate: 1.06 };
        assert!((a.pos(20.0, 0.0) - 15.6).abs() < 1e-9);
        // 遅延補正 +50 ms は映像を 50 ms × rate 先に進める
        assert!((a.pos(20.0, 0.05) - (15.6 + 0.053)).abs() < 1e-9);
    }

    #[test]
    fn absorb_is_continuous() {
        let mut s = Sync::new(Params { absorb_sec: 1.0, absorb_max: 0.3, ..Default::default() });
        s.mapping = Some(Mapping::new(Anchor { input_time: 0.0, track_pos: 0.0, rate: 1.0 }));
        let before = s.mapping.unwrap().pos(10.0, 0.0);
        let c = s.correct(Anchor { input_time: 10.0, track_pos: 10.1, rate: 1.0 }, 10.0, CorrKind::Reanalysis);
        let m = s.mapping.unwrap();
        assert!(!c.jumped);
        assert!((m.pos(10.0, 0.0) - before).abs() < 1e-9, "置き換えの瞬間に位置が飛ばない");
        assert!((m.pos(10.5, 0.0) - 10.55).abs() < 1e-9);
        assert!((m.pos(11.0, 0.0) - 11.1).abs() < 1e-9, "吸収が終わると新しいアンカーに一致");
        assert!((m.speed(10.5) - 1.1).abs() < 1e-9);
        assert!((c.speed_during - 1.1).abs() < 1e-9);
    }

    use crate::data::{Cand, Follow};

    fn cand(song: i64, pos: f64, conf: f64) -> Cand {
        Cand { song, pos, speed: 1.0, conf }
    }

    /// 曲 1 を t = 0, 0.5, 1.0 の 3 時点で位置 t にロックしたあと、t = 1.5 から 0.5 秒ごとに row(t) の行を until まで渡す。
    /// 返り値は起きたイベント
    fn run(p: Params, until: f64, row: impl Fn(f64) -> (Vec<Cand>, Option<Vec<Follow>>)) -> Vec<Event> {
        let mut s = Sync::new(Params { lose_theta: 5.0, ..p });
        let mut ev = Vec::new();
        for i in 0..=((until / 0.5).round() as usize) {
            let t = i as f64 * 0.5;
            let (cands, follow) = if t <= 1.0 { (vec![cand(1, t, 10.0)], None) } else { row(t) };
            s.feed(&Rec { t, cands, follow }, &mut ev);
        }
        assert!(matches!(ev[0], Event::Lock { t, song: 1, kind: LockKind::New } if t == 1.0));
        ev
    }

    fn unlock_t(ev: &[Event]) -> Option<f64> {
        ev.iter().find_map(|e| match e {
            Event::Unlock { t, .. } => Some(*t),
            _ => None,
        })
    }

    fn fol(song: i64, pos: f64, hits: u32) -> Option<Vec<Follow>> {
        Some(vec![Follow { song, pos, hits }])
    }

    #[test]
    fn lose_without_support() {
        // 支え(hits 2)は 3.0 まで。そのあとも hits 1 は来続ける → 3.0 + 6 秒を越えた 9.5 で外れる
        let ev = run(Params::default(), 12.0, |t| (vec![], fol(1, t, if t <= 3.0 { 2 } else { 1 })));
        assert_eq!(unlock_t(&ev), Some(9.5));
        // 支えの間が 6 秒ちょうどなら外れない
        let ev = run(Params::default(), 15.0, |t| (vec![], fol(1, t, if [3.0, 9.0, 15.0].contains(&t) { 2 } else { 1 })));
        assert_eq!(unlock_t(&ev), None);
        // いまの位置から relock_tol より離れた支えは数えない
        let ev = run(Params::default(), 12.0, |t| (vec![], fol(1, if t <= 3.0 { t } else { t + 1.5 }, 2)));
        assert_eq!(unlock_t(&ev), Some(6.5));
    }

    #[test]
    fn lose_without_hits() {
        // hits 1 は 2.0 まで、そのあと 0。支え(hits 2)はロックの時刻 1.0 から来ない
        // → (b) 2.0 + 3 秒を越えた 5.5 で外れる((a) なら 7.5)
        let ev = run(Params::default(), 12.0, |t| (vec![], fol(1, t, if t <= 2.0 { 1 } else { 0 })));
        assert_eq!(unlock_t(&ev), Some(5.5));
    }

    #[test]
    fn hold_while_other_song_is_top() {
        let rows = |rival_until: f64, conf: f64| {
            move |t: f64| {
                // 確信度 7 は theta 8 より低いので、別の曲にはロックしない
                let cands = if t <= rival_until { vec![cand(2, 30.0 + t, conf)] } else { vec![] };
                (cands, fol(1, t, if t <= 2.0 { 1 } else { 0 }))
            }
        };
        // 外す条件は 5.5 から。越えた分 max(t - 7, t - 5) が 4 秒を越える 9.5 まで待つ
        assert_eq!(unlock_t(&run(Params::default(), 12.0, rows(99.0, 7.0))), Some(9.5));
        // --lose-hold-sec 0 では待たない
        assert_eq!(unlock_t(&run(Params { lose_hold_sec: 0.0, ..Default::default() }, 12.0, rows(99.0, 7.0))), Some(5.5));
        // 別の曲が 6.5 を最後に出なくなれば、1 秒を越えた 8.0 で外れる
        assert_eq!(unlock_t(&run(Params::default(), 12.0, rows(6.5, 7.0))), Some(8.0));
        // 確信度 6 より低い別の曲では待たない
        assert_eq!(unlock_t(&run(Params::default(), 12.0, rows(99.0, 5.9))), Some(5.5));
    }

    #[test]
    fn no_reposition_while_supported() {
        let reposition = |ev: &[Event]| ev.iter().any(|e| matches!(e, Event::Lock { kind: LockKind::Reposition, .. }));
        // 第 1 候補が同じ曲の 10 秒先で 3.0〜4.0 に持続する
        let top = |t: f64| if t >= 3.0 { vec![cand(1, t + 10.0, 10.0)] } else { vec![] };
        // いまの位置で支えが来続けていれば取り直さない
        assert!(!reposition(&run(Params::default(), 6.0, |t| (top(t), fol(1, t, 2)))));
        // 支えが 2.0 を最後に来ていなければ(4.0 で 2 秒前)取り直す
        assert!(reposition(&run(Params::default(), 6.0, |t| (top(t), fol(1, t, if t <= 2.0 { 2 } else { 1 })))));
        // follow のない行だけなら今までどおり取り直す(その前に外れないよう lose_cands_sec を延ばす)
        assert!(reposition(&run(Params { lose_cands_sec: 5.0, ..Default::default() }, 6.0, |t| (top(t), None))));
    }

    #[test]
    fn rows_without_follow_lose_as_before() {
        // 支持は 3.0 まで。そのあと別の曲が第 1 候補に出ても、follow のない行だけなら候補待ちも (b) もなく、
        // lose_cands_sec(3 秒)を越えた 6.5 で外れる。変更前の --lose-sec 3 と同じ時点
        let p = Params { lose_cands_sec: 3.0, ..Default::default() };
        let ev = run(p, 12.0, |t| (if t <= 3.0 { vec![cand(1, t, 6.0)] } else { vec![cand(2, 30.0 + t, 7.0)] }, None));
        assert_eq!(unlock_t(&ev), Some(6.5));
        // follow が来ていて、そこにロック中の曲がない行は、今の判定を支え・hits 1 以上とみなす
        // → lose_cands_sec(既定 2 秒)ではなく (b) の 3 秒で 6.5
        let ev = run(Params::default(), 12.0, |t| (if t <= 3.0 { vec![cand(1, t, 6.0)] } else { vec![] }, Some(vec![])));
        assert_eq!(unlock_t(&ev), Some(6.5));
    }

    #[test]
    fn big_diff_jumps() {
        let mut s = Sync::new(Params { absorb_sec: 1.0, absorb_max: 0.3, ..Default::default() });
        s.mapping = Some(Mapping::new(Anchor { input_time: 0.0, track_pos: 0.0, rate: 1.0 }));
        let c = s.correct(Anchor { input_time: 10.0, track_pos: 10.5, rate: 1.0 }, 10.0, CorrKind::Reanalysis);
        assert!(c.jumped);
        assert!((s.mapping.unwrap().pos(10.0, 0.0) - 10.5).abs() < 1e-9);
    }
}
