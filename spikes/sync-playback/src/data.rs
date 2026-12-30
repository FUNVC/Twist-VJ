//! 入力の読み込み: 正解(truth.json)、照合の結果(results/*.jsonl)、照合データの曲一覧(library/songs.json)、
//! MV フォルダの中の動画ファイル。

use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Clone, Debug)]
#[allow(dead_code)] // JSON の項目をそのまま持つ
pub struct Segment {
    pub idx: usize,
    pub kind: String,
    pub in_library: bool,
    pub song_id: Option<i64>,
    /// MV のファイル名(拡張子なし)。001 で MV の時刻に直した正解が入っている
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub fade_in_end: f64,
    pub fade_out_start: f64,
    /// 区間の開始時刻(ミックスの時刻 start)での MV 上の位置
    pub src_start: f64,
    pub speed: f64,
    #[serde(default)]
    pub semis: f64,
}

impl Segment {
    /// ミックスの時刻 t で鳴っている MV 上の位置(001 の score.py の truth_pos と同じ式)
    pub fn truth_pos(&self, t: f64) -> f64 {
        self.src_start + self.speed * (t - self.start)
    }
    pub fn contains(&self, t: f64) -> bool {
        // score.py と同じく、時刻の丸め 1 ms だけ許す
        t >= self.start - 1e-3 && t <= self.end + 1e-3
    }
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct Truth {
    pub mode: String,
    pub duration: f64,
    pub segments: Vec<Segment>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Cand {
    pub song: i64,
    pub pos: f64,
    pub speed: f64,
    pub conf: f64,
}

/// 照合の側がロック中の曲を追って数えた一致(ADR 0006)
#[derive(Deserialize, Clone, Debug)]
pub struct Follow {
    pub song: i64,
    pub pos: f64,
    pub hits: u32,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Rec {
    /// この結果が出た時刻(ミックスの時刻)。この時刻に届いたものとして扱う
    pub t: f64,
    pub cands: Vec<Cand>,
    /// 項目がない行と、形が違う行は None(形が違っても行は捨てない)。空の配列は Some
    #[serde(default, deserialize_with = "lenient_follow")]
    pub follow: Option<Vec<Follow>>,
}

fn lenient_follow<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<Follow>>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).ok())
}

#[derive(Deserialize, Clone, Debug)]
pub struct Song {
    pub id: i64,
    pub name: String,
}

pub struct Inputs {
    pub mode: String,
    pub cond: String,
    pub truth: Truth,
    pub recs: Vec<Rec>,
    pub songs: Vec<Song>,
    /// 曲名(MV のファイル名の拡張子なし)→ MV のパス
    pub mv: HashMap<String, PathBuf>,
    pub wav: PathBuf,
    pub results_path: PathBuf,
    pub notes: Vec<String>,
}

impl Inputs {
    pub fn song_name(&self, id: i64) -> Option<&str> {
        self.songs.iter().find(|s| s.id == id).map(|s| s.name.as_str())
    }
    /// 曲 id の曲が時刻 t に鳴っている区間
    pub fn playing_segment(&self, song: i64, t: f64) -> Option<&Segment> {
        let name = self.song_name(song)?;
        self.truth.segments.iter().find(|s| s.name == name && s.contains(t))
    }
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{} を読めない: {e}", p.display()))
}

const VIDEO_EXT: [&str; 5] = ["mp4", "mkv", "mov", "webm", "avi"];

pub fn find_videos(dir: &Path) -> Result<HashMap<String, PathBuf>, String> {
    let mut out = HashMap::new();
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{} を開けない: {e}", dir.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        if !VIDEO_EXT.contains(&ext.as_str()) {
            continue;
        }
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            out.insert(stem.to_string(), p.clone());
        }
    }
    Ok(out)
}

pub fn load(work: &Path, mvdir: &Path, mode: &str, cond: &str, method: &str) -> Result<Inputs, String> {
    let truth: Truth = serde_json::from_str(&read(&work.join("mixes").join(mode).join("truth.json"))?)
        .map_err(|e| format!("truth.json: {e}"))?;
    let results_path = work.join("results").join(format!("{mode}__{cond}__{method}.jsonl"));
    let mut recs = Vec::new();
    for (i, line) in read(&results_path)?.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let r: Rec = serde_json::from_str(line).map_err(|e| format!("{} {}行目: {e}", results_path.display(), i + 1))?;
        recs.push(r);
    }
    // 先の時刻を覗かないため、時刻順に並んでいることだけ確かめる(並べ替えはしない)
    if recs.windows(2).any(|w| w[1].t < w[0].t) {
        return Err(format!("{} の時刻が順に並んでいない", results_path.display()));
    }
    let songs: Vec<Song> = serde_json::from_str(&read(&work.join("library").join("songs.json"))?)
        .map_err(|e| format!("songs.json: {e}"))?;
    let videos = find_videos(mvdir)?;
    let mut notes = Vec::new();
    let mut mv = HashMap::new();
    let mut names: Vec<&str> = songs.iter().map(|s| s.name.as_str()).collect();
    names.extend(truth.segments.iter().map(|s| s.name.as_str()));
    for n in names {
        match videos.get(n) {
            Some(p) => {
                mv.insert(n.to_string(), p.clone());
            }
            None => {
                let msg = format!("MV が見つからない(推測で埋めない。この曲は黒のまま): {n}");
                if !notes.contains(&msg) {
                    notes.push(msg);
                }
            }
        }
    }
    let wav = work.join("mixes").join(mode).join(format!("{cond}.wav"));
    Ok(Inputs { mode: mode.into(), cond: cond.into(), truth, recs, songs, mv, wav, results_path, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rec_follow() {
        let r: Rec = serde_json::from_str(r#"{"t":1.0,"cands":[],"follow":[{"song":3,"pos":45.6,"speed":1.03,"hits":7}]}"#).unwrap();
        let f = r.follow.unwrap();
        assert_eq!((f[0].song, f[0].hits), (3, 7));
        let r: Rec = serde_json::from_str(r#"{"t":1.0,"cands":[]}"#).unwrap();
        assert!(r.follow.is_none());
        let r: Rec = serde_json::from_str(r#"{"t":1.0,"cands":[],"follow":[]}"#).unwrap();
        assert_eq!(r.follow.unwrap().len(), 0);
        for bad in [r#""x""#, "null", r#"[{"song":3,"pos":1.0}]"#, r#"[{"song":3,"pos":1.0,"hits":-1}]"#] {
            let r: Rec = serde_json::from_str(&format!(r#"{{"t":1.0,"cands":[],"follow":{bad}}}"#)).unwrap();
            assert!(r.follow.is_none(), "{bad}");
        }
    }
}
