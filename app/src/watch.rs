//! MV のフォルダ(または Eagle のフォルダ)を裏で見張り、動画の一覧が変わったら Bg::Files で知らせる。
//!
//! OS のファイル変更の通知は使わず、一定の間隔で一覧を取り直す(docs/architecture/adr/0007-watch-and-hot-swap-library.md)。
use crate::bg::{self, Bg};
use crate::eagle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const INTERVAL: Duration = Duration::from_secs(3);

/// 照合する MV のある場所
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Folder(String),
    Eagle(eagle::Source),
}

static SOURCE: Mutex<Option<Source>> = Mutex::new(None);
static RESCAN: AtomicBool = AtomicBool::new(false);

pub fn set(source: Option<Source>) {
    *SOURCE.lock().unwrap() = source;
}

/// 次に一覧を読めたとき、前と同じでも知らせる
pub fn rescan() {
    RESCAN.store(true, Ordering::Relaxed);
}

pub fn start() {
    std::thread::spawn(|| {
        let mut w: Option<Watcher> = None;
        loop {
            std::thread::sleep(INTERVAL);
            let source = SOURCE.lock().unwrap().clone();
            if w.as_ref().map(|w| &w.source) != source.as_ref() {
                w = source.map(Watcher::new);
            }
            if let Some(w) = &mut w {
                if RESCAN.swap(false, Ordering::Relaxed) {
                    w.sent = None;
                }
                if let Some(files) = w.poll() {
                    bg::send(Bg::Files(w.source.clone(), files));
                }
            }
        }
    });
}

/// パス、大きさ、更新時刻
type Listing = Vec<(PathBuf, u64, Option<SystemTime>)>;

struct Watcher {
    source: Source,
    prev: Option<Listing>,
    sent: Option<Listing>,
    eagle: EagleFiles,
}

impl Watcher {
    fn new(source: Source) -> Self {
        Self { source, prev: None, sent: None, eagle: EagleFiles::default() }
    }

    /// 前に知らせたときから変わっていて、続けて 2 回同じだった一覧を返す(コピーやダウンロードの途中のファイルは大きさか更新時刻が変わり続ける)
    fn poll(&mut self) -> Option<Vec<PathBuf>> {
        let files = match &self.source {
            Source::Folder(d) => crate::config::list_videos(d),
            Source::Eagle(s) => self.eagle.list(s)?,
        };
        let now: Listing = files
            .into_iter()
            .filter_map(|f| {
                let m = std::fs::metadata(&f).ok()?;
                Some((f, m.len(), m.modified().ok()))
            })
            .collect();
        let settled = self.prev.as_ref() == Some(&now);
        if settled && self.sent.as_ref() != Some(&now) {
            self.sent = Some(now);
            return self.sent.as_ref().map(|l| l.iter().map(|x| x.0.clone()).collect());
        }
        self.prev = Some(now);
        None
    }
}

/// 素材が数万件あると全部を読むのに時間がかかるので、Eagle が書き換えたときだけ読み直す
#[derive(Default)]
struct EagleFiles {
    stamp: Option<[Option<SystemTime>; 3]>,
    /// stamp が変わってから、変わらないまま 1 回読み直した
    settled: bool,
    files: Vec<PathBuf>,
}

impl EagleFiles {
    /// 読めなければ None(Eagle が書いている途中のことがある。次にまた読む)
    fn list(&mut self, s: &eagle::Source) -> Option<Vec<PathBuf>> {
        let stamp = Some(eagle_stamp(&s.library));
        if stamp != self.stamp || !self.settled {
            // Eagle は 1 つの操作で複数のファイルを順に書くので、書き終えたあとにもう一度読む
            self.settled = stamp == self.stamp;
            self.stamp = None;
            let ix = eagle::read(&s.library).ok()?;
            self.stamp = stamp;
            // フォルダが Eagle で削除されていれば空
            self.files = ix.folder(&s.folder).map(|f| ix.files(f, s.subfolders)).unwrap_or_default();
        }
        Some(self.files.clone())
    }
}

/// Eagle は、素材を追加すると images の更新時刻が、素材やフォルダの情報を変えると mtime.json か metadata.json が変わる
fn eagle_stamp(library: &Path) -> [Option<SystemTime>; 3] {
    ["images", "mtime.json", "metadata.json"].map(|n| std::fs::metadata(library.join(n)).and_then(|m| m.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("watch-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn folder_reports_after_file_stops_changing() {
        let d = dir("folder");
        std::fs::write(d.join("a.mp4"), "a").unwrap();
        let mut w = Watcher::new(Source::Folder(d.to_string_lossy().into_owned()));
        assert_eq!(w.poll(), None);
        assert_eq!(w.poll(), Some(vec![d.join("a.mp4")]));
        assert_eq!(w.poll(), None, "変わらなければ知らせない");

        std::fs::write(d.join("b.mp4"), "b").unwrap();
        assert_eq!(w.poll(), None);
        std::fs::write(d.join("b.mp4"), "bb").unwrap();
        assert_eq!(w.poll(), None, "書いている途中は知らせない");
        assert_eq!(w.poll(), Some(vec![d.join("a.mp4"), d.join("b.mp4")]));

        std::fs::write(d.join("memo.txt"), "").unwrap();
        assert_eq!((w.poll(), w.poll()), (None, None), "動画でないファイルは知らせない");

        std::fs::remove_file(d.join("a.mp4")).unwrap();
        assert_eq!((w.poll(), w.poll()), (None, Some(vec![d.join("b.mp4")])));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn eagle_reports_added_item() {
        let lib = dir("eagle").join("x.library");
        let item = |id: &str, folders: &str| {
            let d = lib.join("images").join(format!("{id}.info"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("{id}.mp4")), "x").unwrap();
            std::fs::write(d.join("metadata.json"), format!(r#"{{"name":"{id}","ext":"mp4","folders":{folders}}}"#)).unwrap();
            d.join(format!("{id}.mp4"))
        };
        let a = item("a", r#"["mv"]"#);
        item("other", "[]");
        std::fs::write(lib.join("metadata.json"), r#"{"folders":[{"id":"mv","name":"MV"}]}"#).unwrap();
        let src = eagle::Source { library: lib.clone(), folder: "mv".into(), label: "MV".into(), subfolders: true };
        let mut w = Watcher::new(Source::Eagle(src));
        assert_eq!((w.poll(), w.poll(), w.poll()), (None, Some(vec![a.clone()]), None));

        let b = item("b", r#"["mv"]"#);
        assert_eq!((w.poll(), w.poll(), w.poll()), (None, Some(vec![a.clone(), b.clone()]), None));

        // ドライブが外れて、同じ中身のままつなぎ直された
        let away = lib.with_extension("away");
        std::fs::rename(&lib, &away).unwrap();
        w.sent = None;
        assert_eq!((w.poll(), w.poll()), (None, None), "外れている間は知らせない");
        std::fs::rename(&away, &lib).unwrap();
        assert_eq!((w.poll(), w.poll()), (Some(vec![a.clone(), b.clone()]), None), "一覧が前と同じでも知らせる");

        // 書いている途中で読めないときは、前の一覧を消さずに待つ
        std::fs::write(lib.join("metadata.json"), "{").unwrap();
        assert_eq!((w.poll(), w.poll()), (None, None));
        std::fs::write(lib.join("metadata.json"), r#"{"folders":[]}"#).unwrap();
        assert_eq!((w.poll(), w.poll()), (None, Some(vec![])), "Eagle でフォルダが削除された");
        std::fs::remove_dir_all(lib.parent().unwrap()).unwrap();
    }
}
