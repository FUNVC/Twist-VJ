//! 照合データを 1 つ使って照合し続ける。照合データのフォルダが差し替えられたら、照合を止めずに新しいものへ移る。
//!
//! 照合器は直近 FIT_WIN 秒の一致から位置と速度を出すので、新しい照合器を空のまま使い始めると、数秒のあいだ候補が出ず、
//! 出ている MV が外れる。裏のスレッドで新しい照合データを読み、直近の音を入れて追いつかせてから入れ替える。

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crate::follow::{Follow, Follower, PairSource};
use crate::library::{Library, PairsFile};
use crate::matcher::{Estimate, Method, StreamingMatcher, FIT_WIN};
use crate::peaks::{HashKind, SR};

/// 差し替えを確かめる間隔
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// 起動時に照合データを読めないとき、差し替えの途中とみて読み直し続ける時間
const OPEN_RETRY: Duration = Duration::from_secs(3);

/// 1 つの照合データと、それを使う照合器
struct Tracker {
    lib: Arc<Library>,
    matcher: StreamingMatcher,
    /// Err は、曲の直線を追わない理由
    follower: Result<Follower, String>,
}

impl Tracker {
    fn open(dir: &Path, method: Method) -> io::Result<Self> {
        let lib = Arc::new(Library::load(dir)?);
        let follower = match lib.kind {
            HashKind::Pair20 => Ok(Follower::new(PairSource::Library(lib.clone()))),
            HashKind::Triplet32 => match PairsFile::open(dir, lib.n_songs()) {
                Ok(Some(f)) => Ok(Follower::new(PairSource::File(f))),
                Ok(None) => Err("照合データに pairs.bin がない".into()),
                Err(e) => Err(format!("pairs.bin を読めない: {e}")),
            },
        };
        Ok(Self { matcher: StreamingMatcher::new(lib.clone(), method), lib, follower })
    }

    fn push(&mut self, x: &[f32]) -> Step {
        let est = self.matcher.push(x);
        let m = &self.matcher;
        let follow = self.follower.as_mut().ok().map(|f| f.update(&est, |h| m.hyps[h].alpha, m.recent_peaks(), m.now_frame()));
        Step { est, follow }
    }
}

pub struct Step {
    /// 確信度の高い順
    pub est: Vec<Estimate>,
    /// Follower::update の戻り値。None は曲の直線を追っていない
    pub follow: Option<(Vec<Follow>, Option<io::Error>)>,
}

/// songs.json の (更新時刻, 大きさ)。照合データを差し替えると変わる
type Stamp = (SystemTime, u64);

fn stamp(dir: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(dir.join("songs.json")).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// 読めるまで読み直す。フォルダの差し替えは、古いフォルダを消してから新しいものを置くので、
/// 途中ではファイルが欠けていて、読んでいる間に中身が入れ替わることもある
fn open_settled(dir: &Path, method: Method) -> io::Result<(Tracker, Option<Stamp>)> {
    let mut seen = stamp(dir);
    let mut failing: Option<Instant> = None;
    loop {
        let r = Tracker::open(dir, method);
        let now = stamp(dir);
        if now != seen {
            seen = now;
            failing = None;
            continue;
        }
        match r {
            Ok(t) => return Ok((t, seen)),
            Err(e) if failing.get_or_insert_with(Instant::now).elapsed() >= OPEN_RETRY => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

struct Loading {
    /// 読み始めたときに照合器が持っていた音と、そのあとに入った音を送る
    tx: Sender<Vec<f32>>,
    thread: JoinHandle<io::Result<(Tracker, Receiver<Vec<f32>>)>>,
    /// 送った音の頭の、時刻の基準
    t_base: f64,
}

pub enum Reload {
    /// 新しい照合データに移った(曲数)。Step の曲番号は、ここから新しい照合データのもの
    Swapped(usize),
    /// 読めなかった。前の照合データのまま続ける
    Failed(String),
}

pub struct Session {
    dir: PathBuf,
    method: Method,
    cur: Tracker,
    /// いまの照合器の最初のサンプルの時刻 [s]
    t_base: f64,
    /// 直近 FIT_WIN 秒ぶんの、照合器に入れた音
    recent: VecDeque<Vec<f32>>,
    n_recent: usize,
    /// 最後に読もうとした照合データ
    seen: Option<Stamp>,
    checked: Instant,
    loading: Option<Loading>,
}

impl Session {
    pub fn open(dir: &Path, method: Method) -> io::Result<Self> {
        let (cur, seen) = open_settled(dir, method)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            method,
            cur,
            t_base: 0.0,
            recent: VecDeque::new(),
            n_recent: 0,
            seen,
            checked: Instant::now(),
            loading: None,
        })
    }

    pub fn library(&self) -> &Library {
        &self.cur.lib
    }

    /// 曲の直線を追っていなければ、その理由
    pub fn no_follow(&self) -> Option<&str> {
        self.cur.follower.as_ref().err().map(|e| e.as_str())
    }

    /// 入れた音の終わりの時刻 [s]
    pub fn t(&self) -> f64 {
        self.t_base + self.cur.matcher.samples_in() as f64 / SR as f64
    }

    /// 測定用: 照合データを複製して曲数を増やす
    pub fn augment(&mut self, n: usize) {
        let lib = Arc::new(self.cur.lib.augmented(n));
        self.cur.matcher = StreamingMatcher::new(lib.clone(), self.method);
        self.cur.follower = match lib.kind {
            HashKind::Pair20 => Ok(Follower::new(PairSource::Library(lib.clone()))),
            HashKind::Triplet32 => Err("複製した照合データには pairs.bin がない".into()),
        };
        self.cur.lib = lib;
    }

    pub fn push(&mut self, x: &[f32]) -> Step {
        self.recent.push_back(x.to_vec());
        self.n_recent += x.len();
        while self.recent.front().is_some_and(|f| self.n_recent - f.len() >= (FIT_WIN * SR as f64) as usize) {
            self.n_recent -= self.recent.pop_front().unwrap().len();
        }
        if let Some(l) = &self.loading {
            // 読むのに失敗して受け取る側がいなくなっていたら、poll が片付ける
            let _ = l.tx.send(x.to_vec());
        }
        self.cur.push(x)
    }

    /// 時刻 t から空の照合器でやり直す(長い途切れや、照合の例外のあと)
    pub fn reset(&mut self, t: f64) {
        self.cur.matcher = StreamingMatcher::new(self.cur.lib.clone(), self.method);
        if let Ok(f) = self.cur.follower.as_mut() {
            f.reset();
        }
        self.t_base = t;
        self.recent.clear();
        self.n_recent = 0;
        // 読んでいる途中のものは途切れる前の音を持っているので捨て、次の poll で読み直す
        if self.loading.take().is_some() {
            self.seen = None;
        }
    }

    /// 照合データの差し替えを確かめ、用意ができていれば移る。push の合間に呼ぶ
    pub fn poll(&mut self) -> Option<Reload> {
        if self.loading.as_ref().is_some_and(|l| l.thread.is_finished()) {
            let l = self.loading.take().unwrap();
            return Some(match l.thread.join() {
                Ok(Ok((next, rx))) => {
                    self.cur = next;
                    self.t_base = l.t_base;
                    // 追いついてからここまでに入った音
                    for x in rx.try_iter() {
                        self.cur.push(&x);
                    }
                    Reload::Swapped(self.cur.lib.n_songs())
                }
                Ok(Err(e)) => Reload::Failed(e.to_string()),
                Err(_) => Reload::Failed("読み込みで例外".into()),
            });
        }
        if self.loading.is_none() && self.checked.elapsed() >= CHECK_EVERY {
            self.checked = Instant::now();
            // 差し替えの途中は songs.json がないので、次に確かめる
            if let Some(s) = stamp(&self.dir).filter(|s| Some(*s) != self.seen) {
                self.seen = Some(s);
                self.start_loading(s);
            }
        }
        None
    }

    fn start_loading(&mut self, want: Stamp) {
        let (tx, rx) = channel::<Vec<f32>>();
        for x in &self.recent {
            let _ = tx.send(x.clone());
        }
        let (dir, method) = (self.dir.clone(), self.method);
        let thread = std::thread::spawn(move || {
            let mut next = Tracker::open(&dir, method)?;
            if stamp(&dir) != Some(want) {
                return Err(io::Error::other("読んでいる間に差し替えられた"));
            }
            for x in rx.try_iter() {
                next.push(&x);
            }
            Ok((next, rx))
        });
        self.loading = Some(Loading { tx, thread, t_base: self.t() - self.n_recent as f64 / SR as f64 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{save_songs, song_hashes_from_peaks, song_pairs, PairsWriter, SongInfo};
    use crate::peaks::extract_peaks;
    use crate::peaks::tests::synth;

    fn write(dir: &Path, names: &[(&str, u64)], kind: HashKind) {
        let (mut songs, mut hs, mut pairs) = (vec![], vec![], vec![]);
        for (id, (name, seed)) in names.iter().enumerate() {
            let p = extract_peaks(&synth(40.0, *seed));
            let h = song_hashes_from_peaks(&p, kind);
            songs.push(SongInfo { id, name: name.to_string(), path: String::new(), duration: 40.0, n_peaks: h.n_peaks, n_hashes: h.hashes.len(), size: 0, mtime: 0 });
            hs.push(h);
            pairs.push(song_pairs(&p));
        }
        save_songs(dir, &songs, &hs, kind).unwrap();
        if kind == HashKind::Triplet32 {
            let mut w = PairsWriter::create(&dir.join("pairs.bin")).unwrap();
            pairs.iter().for_each(|p| w.push(p).unwrap());
            w.finish().unwrap();
        }
    }

    /// 読んでいる間も音を入れ続ける(5 秒ぶんまで)
    fn feed_until_reload(s: &mut Session, chunks: &mut std::slice::Chunks<f32>) -> Reload {
        s.checked = Instant::now() - CHECK_EVERY;
        let t0 = Instant::now();
        let mut n = 0;
        loop {
            if let Some(r) = s.poll() {
                return r;
            }
            assert!(t0.elapsed() < Duration::from_secs(60), "差し替えが終わらない");
            if n < 10 {
                s.push(chunks.next().unwrap());
                n += 1;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn check(kind: HashKind) {
        let root = std::env::temp_dir().join(format!("session-test-{}-{}", std::process::id(), kind.bits()));
        let (dir, new) = (root.join("library"), root.join("library.new"));
        write(&dir, &[("b", 1), ("c", 2)], kind);
        let mut s = Session::open(&dir, Method::A).unwrap();
        let x = synth(40.0, 2);
        let mut chunks = x.chunks(8000);
        for _ in 0..32 {
            s.push(chunks.next().unwrap());
        }

        // 先頭に曲が増え、鳴っている曲の番号が変わる
        write(&new, &[("a", 3), ("b", 1), ("c", 2)], kind);
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::rename(&new, &dir).unwrap();
        assert!(matches!(feed_until_reload(&mut s, &mut chunks), Reload::Swapped(3)));

        let before = s.t();
        let step = s.push(chunks.next().unwrap());
        assert!((s.t() - before - 0.5).abs() < 1e-6, "時刻が続いている");
        let e = &step.est[0];
        assert_eq!(s.library().songs[e.song].name, "c");
        assert!((e.pos - s.t()).abs() < 0.1, "位置 {} 時刻 {}", e.pos, s.t());
        let (f, err) = step.follow.unwrap();
        assert!(err.is_none());
        assert!(f.iter().any(|f| s.library().songs[f.song].name == "c" && f.hits >= 2), "差し替えた直後も曲を追っている: {f:?}");

        // 壊れた照合データに差し替えられても、前のもので続ける
        std::fs::write(dir.join("songs.json"), "[]").unwrap();
        assert!(matches!(feed_until_reload(&mut s, &mut chunks), Reload::Failed(_)));
        assert_eq!(s.library().n_songs(), 3);
        let step = s.push(chunks.next().unwrap());
        assert_eq!(s.library().songs[step.est[0].song].name, "c");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn opens_library_replaced_while_starting() {
        let root = std::env::temp_dir().join(format!("session-test-{}-open", std::process::id()));
        let (dir, new) = (root.join("library"), root.join("library.new"));
        write(&dir, &[("a", 1)], HashKind::Pair20);
        write(&new, &[("a", 1), ("b", 2)], HashKind::Pair20);
        // 古いフォルダを消している途中(songs.json だけ残っている)で起動する
        std::fs::remove_file(dir.join("fingerprints.bin")).unwrap();
        let swap = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                std::fs::remove_dir_all(&dir).unwrap();
                std::thread::sleep(Duration::from_millis(300));
                std::fs::rename(&new, &dir).unwrap();
            })
        };
        let s = Session::open(&dir, Method::A).unwrap();
        swap.join().unwrap();
        assert_eq!(s.library().n_songs(), 2);
        assert_eq!(s.seen, stamp(&dir));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn open_fails_when_library_stays_missing() {
        let dir = std::env::temp_dir().join(format!("session-test-{}-missing", std::process::id()));
        assert!(Session::open(&dir, Method::A).is_err());
    }

    #[test]
    fn swaps_library_without_losing_song() {
        check(HashKind::Pair20);
    }

    #[test]
    fn swaps_library_with_pairs_file() {
        check(HashKind::Triplet32);
    }
}
