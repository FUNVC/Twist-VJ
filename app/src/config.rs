//! 設定(data_dir に保存)とセット(レイヤー・クリップの並び)。
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// packaging/launch.ps1 と同じ置き場所(照合データを使い回すため)
const DATA_DIR_NAME: &str = "vj-preview";

/// 偽のエンジンのときは本物の設定を書き換えない
pub static NO_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn data_dir() -> PathBuf {
    // 確かめるとき用:APP_DATA_DIR で置き場所を変えられる
    let d = match std::env::var_os("APP_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => {
            let base = if cfg!(target_os = "macos") {
                std::env::home_dir().map(|h| h.join("Library/Application Support"))
            } else {
                std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
            };
            base.unwrap_or_else(std::env::temp_dir).join(DATA_DIR_NAME)
        }
    };
    let _ = std::fs::create_dir_all(&d);
    d
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mv_dir: String,
    /// あれば mv_dir の代わりに、Eagle のこのフォルダの動画を使う
    pub eagle: Option<crate::eagle::Source>,
    pub generic_dir: String,
    /// 音声入力の機器の名前(番号は保存しない。空 = 既定の入力)
    pub device: String,
    pub display: usize,
    pub fullscreen: bool,
    pub latency_ms: i32,
    pub reanalysis_sec: u32,
    pub mode: String,
    pub last_set: Option<PathBuf>,
    /// 最後に起動したエンジンのポート(UI を開き直したとき、生きていればつなぎ直す)
    pub engine_port: u16,
    pub preview_port: u16,
    pub library_open: bool,
    /// 011:出力プレビューの頻度(1 秒あたり。0 = オフ / 5 / 10)
    pub preview_fps: u32,
    /// 古い設定にあった番号(既定の入力として読んだことを画面に出す。保存しない)
    #[serde(skip)]
    pub legacy_device: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mv_dir: String::new(),
            eagle: None,
            generic_dir: String::new(),
            device: String::new(),
            display: 0,
            fullscreen: true,
            latency_ms: 40,
            reanalysis_sec: 15,
            mode: "auto".into(),
            last_set: None,
            engine_port: 0,
            preview_port: 0,
            library_open: true,
            preview_fps: 5,
            legacy_device: None,
        }
    }
}

fn ui_config_path() -> PathBuf {
    data_dir().join("ui-config.json")
}

impl Config {
    pub fn has_mv(&self) -> bool {
        self.eagle.is_some() || !self.mv_dir.is_empty()
    }

    pub fn mv_label(&self) -> String {
        match &self.eagle {
            Some(e) => format!("Eagle: {}{}", e.label, if e.subfolders { "(サブフォルダを含む)" } else { "" }),
            None => self.mv_dir.clone(),
        }
    }

    pub fn load() -> Self {
        let mut c = Self::load_raw();
        // 古い設定(番号だけ)は既定の入力として読む。番号は機器の抜き差しで変わり、道具ごとにも違う
        if is_device_number(&c.device) {
            c.legacy_device = Some(std::mem::take(&mut c.device));
        }
        c
    }

    fn load_raw() -> Self {
        if let Ok(s) = std::fs::read_to_string(ui_config_path()) {
            if let Ok(c) = serde_json::from_str(s.trim_start_matches('\u{feff}')) {
                return c;
            }
        }
        // 試作版(launch.ps1)の設定があれば引き継ぐ
        let mut c = Config::default();
        if let Ok(s) = std::fs::read_to_string(data_dir().join("config.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')) {
                let g = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                c.mv_dir = g("mv_dir");
                c.generic_dir = g("generic_dir");
                c.device = g("device");
                c.display = v.get("display").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
            }
        }
        c
    }

    pub fn mv_source(&self) -> Option<crate::watch::Source> {
        match &self.eagle {
            Some(e) => Some(crate::watch::Source::Eagle(e.clone())),
            None => (!self.mv_dir.is_empty()).then(|| crate::watch::Source::Folder(self.mv_dir.clone())),
        }
    }

    pub fn save(&self) {
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let p = ui_config_path();
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Clip {
    pub file: String,
    #[serde(rename = "loop")]
    pub looped: bool,
    pub speed: f32,
    /// 012:拍ごとの切り替えに入れるか(on のものを並び順に切り替える)
    pub on: bool,
}

impl Default for Clip {
    fn default() -> Self {
        Self { file: String::new(), looped: true, speed: 1.0, on: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SetLayer {
    pub id: String,
    pub name: String,
    pub color: usize,
    pub link: String,
    pub opacity: f32,
    pub blend: String,
    pub clips: Vec<Clip>,
    /// 最後に起動したクリップ(エンジンを起動し直したときに入れ直す)
    pub playing: Option<usize>,
    /// 012:切り替えの速さ(1 / 2 / 4 / 8 拍)
    pub step_beats: u32,
}

pub const STEP_CHOICES: [u32; 4] = [1, 2, 4, 8];

impl SetLayer {
    /// on のクリップの番号(並び順)
    pub fn on_indices(&self) -> Vec<usize> {
        self.clips.iter().enumerate().filter(|(_, c)| c.on).map(|(i, _)| i).collect()
    }

    pub fn step(&self) -> u32 {
        if STEP_CHOICES.contains(&self.step_beats) { self.step_beats } else { 1 }
    }

    /// 012 より前のセット:on がなく、最後に起動したクリップがあれば、それを on にする
    pub fn migrate(&mut self) {
        if !self.clips.iter().any(|c| c.on) {
            if let Some(c) = self.playing.and_then(|i| self.clips.get_mut(i)) {
                c.on = true;
            }
        }
    }
}

impl Default for SetLayer {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            color: 1,
            link: "always".into(),
            opacity: 1.0,
            blend: "normal".into(),
            clips: vec![],
            playing: None,
            step_beats: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SetFile {
    pub name: String,
    /// 並びは重ね順(先頭が一番下)。auto も含む
    pub layers: Vec<SetLayer>,
}

impl Default for SetFile {
    fn default() -> Self {
        Self {
            name: "新しいセット".into(),
            layers: vec![
                SetLayer { id: "generic".into(), name: "汎用素材".into(), color: 1, link: "when_no_match".into(), ..Default::default() },
                SetLayer { id: "auto".into(), name: "自動(MV)".into(), color: 0, ..Default::default() },
            ],
        }
    }
}

pub fn sets_dir() -> PathBuf {
    let d = data_dir().join("sets");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl SetFile {
    pub fn load(p: &Path) -> Option<Self> {
        let s = std::fs::read_to_string(p).ok()?;
        let mut f: Self = serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()?;
        for l in &mut f.layers {
            l.migrate();
        }
        Some(f)
    }
    pub fn save(&self, p: &Path) -> std::io::Result<()> {
        let s = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, s)?;
        std::fs::rename(&tmp, p)
    }
}

pub fn is_device_number(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

pub const VIDEO_EXT: [&str; 6] = ["mp4", "mkv", "mov", "webm", "avi", "m4v"];

pub fn is_video(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXT.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// クリップに使える静止画(汎用素材のフォルダと MV のフォルダの探索では拾わない)
pub const IMAGE_EXT: [&str; 5] = ["png", "jpg", "jpeg", "webp", "bmp"];

pub fn is_image(p: impl AsRef<Path>) -> bool {
    p.as_ref()
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXT.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// 改行を含むパスは、build_library に渡す一覧(1 行に 1 つ)を崩すので外す
pub fn list_videos(dir: &str) -> Vec<PathBuf> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 8 {
                    walk(&p, depth + 1, out);
                }
            } else if is_video(&p) && p.is_file() && !p.to_string_lossy().contains(['\n', '\r']) {
                out.push(p);
            }
        }
    }
    let mut v = vec![];
    if !dir.is_empty() {
        walk(Path::new(dir), 0, &mut v);
    }
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    // Windows では、改行を含む名前のファイルを作れない
    #[cfg(unix)]
    #[test]
    fn list_videos_skips_paths_with_line_breaks() {
        let d = std::env::temp_dir().join(format!("list-videos-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("x\ny")).unwrap();
        for n in ["a.mp4", "b\nc.mp4", "b\rc.mp4", "x\ny/d.mp4", "e.txt"] {
            std::fs::write(d.join(n), "").unwrap();
        }
        let v = list_videos(&d.to_string_lossy());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(v, [d.join("a.mp4")]);
    }
}
