//! Eagle のライブラリ(〜.library)をファイルから直接読む。Eagle が起動していなくても使える。ライブラリには書き込まない。
//!
//! - `<ライブラリ>/metadata.json`:フォルダの木
//! - `<ライブラリ>/images/<ID>.info/metadata.json`:素材ごとの情報(入っているフォルダの ID の一覧を含む)。本体は同じ場所の `<name>.<ext>`
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 照合データに入れられる曲の数(crates/match/src/library.rs の MAX_SONGS)
pub const MAX_VIDEOS: usize = 4096;

/// 選んだフォルダ(設定に保存する)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub library: PathBuf,
    pub folder: String,
    /// 画面に出す名前(ライブラリを読む前にも出せるように持つ)
    pub label: String,
    pub subfolders: bool,
}

#[derive(Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// 親をたどった名前(「動画 / MV」)
    pub path: String,
    pub depth: usize,
    /// 子孫の終わり(folders の中で自分の次から end の手前までが子孫)
    end: usize,
    /// 直接入っている動画(videos の番号)
    direct: Vec<usize>,
    /// 子孫も含めた動画。複数のフォルダに入っているものは 1 つに数える
    all: Vec<usize>,
}

impl Folder {
    pub fn count(&self, subfolders: bool) -> usize {
        self.pick(subfolders).len()
    }

    fn pick(&self, subfolders: bool) -> &[usize] {
        if subfolders { &self.all } else { &self.direct }
    }
}

#[derive(Debug)]
pub struct Index {
    pub library: PathBuf,
    /// Eagle の並び順(親のすぐ後ろに子孫)
    pub folders: Vec<Folder>,
    videos: Vec<PathBuf>,
}

impl Index {
    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn files(&self, f: &Folder, subfolders: bool) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = f.pick(subfolders).iter().map(|i| self.videos[*i].clone()).collect();
        v.sort();
        v
    }
}

#[derive(Deserialize)]
struct RawFolder {
    id: String,
    name: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    children: Vec<RawFolder>,
}

#[derive(Deserialize)]
struct RawLibrary {
    folders: Vec<RawFolder>,
}

#[derive(Deserialize)]
struct RawItem {
    name: String,
    ext: String,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default, rename = "isDeleted")]
    deleted: bool,
}

/// Eagle で開いたことのあるライブラリ(いまも見つかるものだけ)
pub fn libraries() -> Vec<PathBuf> {
    #[derive(Deserialize)]
    struct Settings {
        #[serde(default, rename = "libraryHistory")]
        history: Vec<PathBuf>,
    }
    let base = if cfg!(target_os = "macos") {
        std::env::home_dir().map(|h| h.join("Library/Application Support"))
    } else {
        std::env::var_os("APPDATA").map(PathBuf::from)
    };
    let Some(s) = base.and_then(|b| std::fs::read_to_string(b.join("Eagle/Settings")).ok()) else { return vec![] };
    let list = serde_json::from_str::<Settings>(&s).map(|s| s.history).unwrap_or_default();
    list.into_iter().filter(|p| p.join("metadata.json").is_file()).collect()
}

pub fn read(library: &Path) -> Result<Index, String> {
    let fail = |e: String| format!("Eagle のライブラリを読めません({}): {e}", library.display());
    let s = std::fs::read_to_string(library.join("metadata.json")).map_err(|e| fail(e.to_string()))?;
    let raw: RawLibrary = serde_json::from_str(&s).map_err(|e| fail(e.to_string()))?;
    let items: Vec<PathBuf> = std::fs::read_dir(library.join("images")).map_err(|e| fail(e.to_string()))?.flatten().map(|e| e.path()).collect();

    // 素材ごとに小さなファイルを開くので、数万件でも待たせないよう手分けする
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    let found: Vec<(PathBuf, Vec<String>)> = std::thread::scope(|sc| {
        let workers: Vec<_> = items.chunks(items.len().div_ceil(n).max(1)).map(|c| sc.spawn(move || c.iter().filter_map(|d| read_video(d)).collect::<Vec<_>>())).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });

    let mut by_folder: HashMap<String, Vec<usize>> = HashMap::new();
    let mut videos = Vec::with_capacity(found.len());
    for (i, (path, folders)) in found.into_iter().enumerate() {
        videos.push(path);
        for f in folders {
            by_folder.entry(f).or_default().push(i);
        }
    }
    let mut folders = Vec::new();
    flatten(raw.folders, "", 0, &mut by_folder, &mut folders);
    for i in 0..folders.len() {
        let mut seen = HashSet::new();
        let all = folders[i..folders[i].end].iter().flat_map(|f| f.direct.iter().copied()).filter(|v| seen.insert(*v)).collect();
        folders[i].all = all;
    }
    Ok(Index { library: library.to_path_buf(), folders, videos })
}

/// 動画でないもの、ゴミ箱にあるもの、本体のファイルがないものは None
fn read_video(dir: &Path) -> Option<(PathBuf, Vec<String>)> {
    let s = std::fs::read_to_string(dir.join("metadata.json")).ok()?;
    let it: RawItem = serde_json::from_str(&s).ok()?;
    let name = format!("{}.{}", it.name, it.ext);
    let file = dir.join(&name);
    // 人からもらったライブラリでも、素材のフォルダの外を指す名前や、パスの一覧(1 行に 1 つ)を崩す改行を通さない
    if Path::new(&name).file_name() != Some(name.as_ref()) || file.to_string_lossy().contains(['\n', '\r']) {
        return None;
    }
    (!it.deleted && crate::config::is_video(&file) && file.is_file()).then_some((file, it.folders))
}

fn flatten(raw: Vec<RawFolder>, parent: &str, depth: usize, by_folder: &mut HashMap<String, Vec<usize>>, out: &mut Vec<Folder>) {
    for r in raw {
        if !r.password.is_empty() {
            continue;
        }
        let path = if parent.is_empty() { r.name.clone() } else { format!("{parent} / {}", r.name) };
        let i = out.len();
        out.push(Folder { direct: by_folder.remove(&r.id).unwrap_or_default(), id: r.id, name: r.name, path: path.clone(), depth, end: 0, all: vec![] });
        flatten(r.children, &path, depth + 1, by_folder, out);
        out[i].end = out.len();
    }
}

/// 裏で読み、終わったら Bg::Eagle で知らせる
pub fn load(library: PathBuf) {
    std::thread::spawn(move || {
        let r = read(&library).map(Arc::new);
        crate::bg::send(crate::bg::Bg::Eagle(library, r));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(lib: &Path, id: &str, name: &str, ext: &str, folders: &str, deleted: bool, body: bool) {
        let d = lib.join("images").join(format!("{id}.info"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("metadata.json"), format!(r#"{{"id":"{id}","name":"{name}","ext":"{ext}","folders":{folders},"isDeleted":{deleted}}}"#)).unwrap();
        if body {
            std::fs::write(d.join(format!("{name}.{ext}")), "").unwrap();
        }
    }

    fn names(ix: &Index, id: &str, sub: bool) -> Vec<String> {
        let f = ix.folder(id).unwrap();
        let v: Vec<String> = ix.files(f, sub).iter().map(|p| crate::file_stem(&p.to_string_lossy())).collect();
        assert_eq!(v.len(), f.count(sub));
        v
    }

    #[test]
    fn reads_folders_and_videos() {
        let lib = std::env::temp_dir().join(format!("eagle-test-{}.library", std::process::id()));
        std::fs::create_dir_all(lib.join("images")).unwrap();
        std::fs::write(
            lib.join("metadata.json"),
            r#"{"folders":[{"id":"mv","name":"MV","children":[{"id":"a","name":"A","children":[]},{"id":"lock","name":"L","password":"x","children":[{"id":"in","name":"I","children":[]}]}]},{"id":"z","name":"Z","children":[]}]}"#,
        )
        .unwrap();
        item(&lib, "1", "one", "mp4", r#"["mv"]"#, false, true);
        item(&lib, "2", "two", "MP4", r#"["mv","a"]"#, false, true);
        item(&lib, "3", "three", "webm", r#"["a"]"#, false, true);
        item(&lib, "4", "image", "png", r#"["a"]"#, false, true);
        item(&lib, "5", "trashed", "mp4", r#"["a"]"#, true, true);
        item(&lib, "6", "nobody", "mp4", r#"["a"]"#, false, false);
        item(&lib, "7", "locked", "mp4", r#"["in"]"#, false, true);
        std::fs::write(lib.join("images/outside.mp4"), "").unwrap();
        item(&lib, "8", "../outside", "mp4", r#"["a"]"#, false, false);
        std::fs::write(lib.join("images/.DS_Store"), "").unwrap();
        let ix = read(&lib);
        std::fs::remove_dir_all(&lib).unwrap();
        let ix = ix.unwrap();

        assert_eq!(ix.folders.iter().map(|f| (f.path.as_str(), f.depth)).collect::<Vec<_>>(), [("MV", 0), ("MV / A", 1), ("Z", 0)]);
        let mut direct = names(&ix, "mv", false);
        direct.sort();
        assert_eq!(direct, ["one", "two"]);
        let mut all = names(&ix, "mv", true);
        all.sort();
        assert_eq!(all, ["one", "three", "two"], "両方のフォルダに入っている two は 1 つに数える");
        assert!(names(&ix, "z", true).is_empty());
    }

    #[test]
    fn missing_library_is_error() {
        assert!(read(Path::new("/nonexistent.library")).is_err());
    }
}
