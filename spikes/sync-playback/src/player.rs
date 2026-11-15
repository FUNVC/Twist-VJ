//! score と play で共通の再生の流れ: 照合の結果 → ロック(Sync)→ デコーダーの起動・頭出し →
//! 出すべき位置に最も近いフレームを選ぶ → フェード。

use crate::data::{Inputs, Rec};
use crate::decoder::{Decoder, Frame};
use crate::sync::{Event, LockKind, Mapping, Params, Sync};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct PlayerCfg {
    pub w: u32,
    pub h: u32,
    /// デコーダーのキューの枚数(先読み)
    pub cap: usize,
    pub fade_sec: f64,
    /// 出すべき位置が手元のフレームよりこれ以上前なら頭出しし直す(秒)
    pub back_tol: f64,
    /// 出すべき位置がデコード済みのフレームよりこれ以上先なら頭出しし直す(秒)
    pub ahead_tol: f64,
    /// true: 必要なフレームがデコードされるまで待つ(窓なしの高速モード)。false: 待たない(実時間)
    pub blocking: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct SeekRec {
    /// "start"(曲の差し替え・黒からのロック)/ "seek"(同じ曲の中の頭出し)
    pub kind: &'static str,
    pub t: f64,
    pub latency: Option<f64>,
}

#[derive(Default, Clone, Debug)]
pub struct TickOut {
    /// 計算上の位置(フレームを選ぶ前)
    pub target: Option<f64>,
    /// 出したフレームが前のティックから変わった
    pub changed: bool,
    /// 必要なフレームがまだデコードされていなかった(古いフレームを出した)
    pub late: bool,
    /// 新しいデコーダーの最初のフレーム待ち(黒)
    pub waiting_first: bool,
    /// MV の終わりを越えた(最後のフレームを出し続けた)
    pub past_end: bool,
    pub fade: f64,
    /// 高速モードでデコーダーを待った時間
    pub wait: Duration,
    /// MV を出せない(ファイルがない、ffmpeg が 1 枚も出さずに終わった)
    pub failed: bool,
}

pub struct Player {
    pub cfg: PlayerCfg,
    pub sync: Sync,
    pub events: Vec<Event>,
    /// 前に取り出してから起きた出来事(live が状態を作るために取り出す)
    pub fresh: Vec<Event>,
    song_paths: HashMap<i64, PathBuf>,
    dec: Option<Decoder>,
    dec_song: Option<i64>,
    next_gen: u64,
    pub cur: Option<Frame>,
    pub cur_song: Option<i64>,
    fade_from: f64,
    fade_to: f64,
    fade_t0: f64,
    out_map: Option<(i64, Mapping)>,
    pub seeks: Vec<SeekRec>,
    pending: Option<usize>,
    pub fd: f64,
    startup_est: f64,
    cur_lead: f64,
}

impl Player {
    pub fn new(inputs: &Inputs, params: Params, cfg: PlayerCfg) -> Self {
        let mut song_paths = HashMap::new();
        for s in &inputs.songs {
            if let Some(p) = inputs.mv.get(&s.name) {
                song_paths.insert(s.id, p.clone());
            }
        }
        Self::with_paths(song_paths, params, cfg)
    }

    pub fn with_paths(song_paths: HashMap<i64, PathBuf>, params: Params, cfg: PlayerCfg) -> Self {
        Player {
            cfg,
            sync: Sync::new(params),
            events: Vec::new(),
            fresh: Vec::new(),
            song_paths,
            dec: None,
            dec_song: None,
            next_gen: 0,
            cur: None,
            cur_song: None,
            fade_from: 0.0,
            fade_to: 0.0,
            fade_t0: 0.0,
            out_map: None,
            seeks: Vec::new(),
            pending: None,
            fd: 1.0 / 30.0,
            startup_est: 0.3,
            cur_lead: 0.0,
        }
    }

    pub fn fade(&self, now: f64) -> f64 {
        let k = if self.cfg.fade_sec <= 0.0 { 1.0 } else { ((now - self.fade_t0) / self.cfg.fade_sec).clamp(0.0, 1.0) };
        self.fade_from + (self.fade_to - self.fade_from) * k
    }

    fn stop(&mut self) {
        if let (Some(d), Some(c)) = (&self.dec, self.cur.take()) {
            d.recycle(c.data);
        }
        self.dec = None;
        self.dec_song = None;
        self.cur = None;
        self.cur_song = None;
        self.pending = None;
    }

    fn spawn(&mut self, song: i64, pos: f64, rate: f64, now: f64, kind: &'static str) -> bool {
        let Some(path) = self.song_paths.get(&song).cloned() else {
            return false;
        };
        if !path.is_file() {
            return false;
        }
        let lead = if self.cfg.blocking { 0.0 } else { self.startup_est * rate };
        let ss = (pos + lead - 1.5 * self.fd).max(0.0);
        self.cur_lead = lead;
        self.next_gen += 1;
        // 古いデコーダーは先に止める(同時に 2 本走らせない)
        self.dec = None;
        match Decoder::spawn(&path, ss, self.cfg.w, self.cfg.h, self.cfg.cap, self.next_gen) {
            Ok(d) => {
                self.dec = Some(d);
                self.dec_song = Some(song);
                self.seeks.push(SeekRec { kind, t: now, latency: None });
                self.pending = Some(self.seeks.len() - 1);
                true
            }
            Err(e) => {
                eprintln!("{e}");
                false
            }
        }
    }

    fn handle(&mut self, evs: Vec<Event>, now: f64) {
        for e in &evs {
            match e {
                Event::Lock { song, kind, .. } => match kind {
                    LockKind::New | LockKind::Switch => {
                        let resume = matches!(self.out_map, Some((s, _)) if s == *song) && self.dec_song == Some(*song);
                        if resume {
                            self.fade_from = self.fade(now);
                        } else {
                            self.stop();
                            self.fade_from = 0.0;
                        }
                        self.fade_to = 1.0;
                        self.fade_t0 = now;
                        self.out_map = None;
                    }
                    LockKind::Reposition => {}
                },
                Event::Unlock { song, last, .. } => {
                    self.out_map = Some((*song, *last));
                    self.fade_from = self.fade(now);
                    self.fade_to = 0.0;
                    self.fade_t0 = now;
                }
                _ => {}
            }
        }
        self.fresh.extend(evs.iter().cloned());
        if self.fresh.len() > 1000 {
            self.fresh.drain(..500);
        }
        self.events.extend(evs);
        // 長く動かすとき(live)に出来事の記録が増え続けないようにする
        if self.events.len() > 10000 {
            self.events.drain(..5000);
        }
    }

    /// 曲を登録する(live:照合の側が送ってきた MV のパス)
    pub fn add_song(&mut self, id: i64, path: PathBuf) {
        self.song_paths.insert(id, path);
    }

    /// いまの MV をやめる。ban = true なら、別の曲が当たるまでこの曲にはロックしない
    pub fn release(&mut self, now: f64, ban: bool) {
        if let Some(e) = self.sync.release(now, ban) {
            self.handle(vec![e], now);
        }
    }

    /// 時刻 now(基準時計)で出すフレームを決める。offset = 遅延補正 + ナッジ(秒)
    pub fn tick(&mut self, now: f64, offset: f64, recs: &[Rec]) -> TickOut {
        let mut evs = Vec::new();
        self.sync.advance(recs, now, &mut evs);
        self.handle(evs, now);

        if let (Some(i), Some(d)) = (self.pending, &self.dec) {
            if let Some(l) = d.first_frame_latency() {
                self.seeks[i].latency = Some(l);
                self.startup_est = 0.7 * self.startup_est + 0.3 * l;
                self.pending = None;
            }
        }

        let mut out = TickOut { fade: self.fade(now), ..Default::default() };
        let (song, map) = match (&self.sync.locked, self.sync.mapping) {
            (Some(l), Some(m)) => (l.song, m),
            _ => match self.out_map {
                Some((s, m)) if out.fade > 0.0 => (s, m),
                _ => {
                    self.out_map = None;
                    if self.dec.is_some() {
                        self.stop();
                    }
                    return out;
                }
            },
        };
        let p = map.pos(now, offset);
        out.target = Some(p);
        if self.dec_song != Some(song) {
            self.stop();
            if !self.spawn(song, p, map.anchor.rate, now, "start") {
                out.failed = true;
                return out;
            }
        }
        if let Some(d) = &self.dec {
            if d.with(|st| st.eof && st.first_frame_at.is_none()) {
                out.failed = true;
                return out;
            }
        }
        self.select(p, map.anchor.rate, now, &mut out);
        out
    }

    fn select(&mut self, p: f64, rate: f64, now: f64, out: &mut TickOut) {
        let fd = self.fd;
        let (gen, start_pos) = {
            let d = self.dec.as_ref().unwrap();
            (d.gen, d.start_pos)
        };
        let cur_pts = self.cur.as_ref().filter(|c| c.gen == gen).map(|c| c.pts);
        let (qfirst, qlast, eof) = self.dec.as_ref().unwrap().with(|st| (st.q.front().map(|f| f.pts), st.q.back().map(|f| f.pts), st.eof));
        let newest = qlast.or(cur_pts);
        // 頭出しの直後(この世代のフレームをまだ出していない)は、先回りした分(lead)だけ前にいてよい
        let behind = match (cur_pts, qfirst) {
            (Some(h), _) => p < h - self.cfg.back_tol,
            (None, Some(f)) => p < f - self.cfg.back_tol - self.cur_lead,
            (None, None) => p < start_pos - 2.0,
        };
        let ahead = match newest {
            Some(l) => p > l + self.cfg.ahead_tol,
            None => p > start_pos + self.cfg.ahead_tol + 3.0,
        };
        if behind || (ahead && !eof) {
            let song = self.dec_song.unwrap();
            if !self.spawn(song, p, rate, now, "seek") {
                return;
            }
            // 頭出し中は今のフレームを出し続ける(世代が違うので次に来たフレームに置き換わる)
        }
        let dec = self.dec.as_ref().unwrap();
        let gen = dec.gen;
        if self.cfg.blocking {
            out.wait = dec.wait_until(|st| st.q.back().map(|f| f.pts >= p).unwrap_or(false), Duration::from_secs(10));
        }
        let cur_pts = self.cur.as_ref().filter(|c| c.gen == gen).map(|c| c.pts);
        let song = self.dec_song;
        let (taken, late, waiting, past_end) = dec.with(|st| {
            let mut best: Option<(usize, f64)> = None;
            for (i, f) in st.q.iter().enumerate() {
                let d = (f.pts - p).abs();
                if best.map(|b| d < b.1).unwrap_or(true) {
                    best = Some((i, d));
                }
                if f.pts > p {
                    break;
                }
            }
            let newest = st.q.back().map(|f| f.pts).or(cur_pts);
            let waiting = newest.is_none() || (cur_pts.is_none() && st.q.front().map(|f| f.pts > p + fd / 2.0).unwrap_or(true));
            let late = !waiting && !st.eof && newest.map(|l| l < p - fd / 2.0).unwrap_or(false);
            let past_end = st.eof && newest.map(|l| l < p - fd).unwrap_or(false);
            let take = match (best, cur_pts) {
                (Some((j, d)), Some(c)) => {
                    if d < (c - p).abs() {
                        Some(j)
                    } else {
                        None
                    }
                }
                // この世代のフレームをまだ出していない(起動・頭出しの直後)ときは、
                // 先回りしたフレームを早く出さない。出すべき位置が半フレーム手前まで来るのを待つ
                (Some((j, _)), None) if st.q[j].pts <= p + fd / 2.0 => Some(j),
                _ => None,
            };
            (take.map(|j| st.take_upto(j)), late, waiting, past_end)
        });
        out.late = late;
        out.waiting_first = waiting;
        out.past_end = past_end;
        if let Some(f) = taken {
            if let Some(c) = &self.cur {
                if c.gen == f.gen && f.n == c.n + 1 {
                    let dt = f.pts - c.pts;
                    if dt > 0.0 && dt < 0.2 {
                        self.fd = 0.9 * self.fd + 0.1 * dt;
                    }
                }
            }
            if let Some(old) = self.cur.replace(f) {
                dec.recycle(old.data);
            }
            self.cur_song = song;
            out.changed = true;
        }
    }

    /// いま出している MV の尺(ffmpeg が書いたもの)
    pub fn mv_duration(&self) -> Option<f64> {
        self.dec.as_ref().and_then(|d| d.with(|st| st.duration))
    }

    /// 曲のファイル
    pub fn song_path(&self, song: i64) -> Option<&PathBuf> {
        self.song_paths.get(&song)
    }

    pub fn shown(&self) -> Option<(&Frame, i64)> {
        match (&self.cur, self.cur_song) {
            (Some(f), Some(s)) if Some(s) == self.dec_song => Some((f, s)),
            _ => None,
        }
    }
}
