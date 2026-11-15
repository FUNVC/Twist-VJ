//! 照合データ(曲ごとのハッシュと原曲側のアンカー時刻)の作成・保存・読み込み・検索。
//!
//! 保存の形式(Python の .npz とは互換にしない)
//! - `<フォルダ>/songs.json`: 曲の一覧(id, name, path, duration, n_peaks, n_hashes)。path は MV の絶対パス
//! - `<フォルダ>/fingerprints.bin`: リトルエンディアン。
//!   `b"MFP1"`, u32 版(=1), u32 ハッシュのビット数(20 = ピーク対、32 = 3 点), u32 曲数, 曲ごとに [u32 件数, 件数 × (u32 ハッシュ, u32 原曲フレーム)]
//!
//! 読み込むと、ハッシュの上位 20 ビットを添字にした表(2^20 + 1 個の開始位置)と、ハッシュ順に並べた
//! (曲, 原曲フレーム)の配列を作る。20 ビットなら 1 件の検索は表を 2 回引くだけ。32 ビットはその中を二分探索。

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use serde_json::{json, Value};

use crate::peaks::{
    extract_peaks, hash_pair, hash_triplet, make_pairs, make_triplets, HashKind, HashParams, DT_MAX_LIB, SR,
};

#[derive(Clone, Debug)]
pub struct SongInfo {
    pub id: usize,
    pub name: String,
    /// MV ファイルの絶対パス
    pub path: String,
    pub duration: f64,
    pub n_peaks: usize,
    pub n_hashes: usize,
}

/// 1 曲分のハッシュ(作成時の形)
#[derive(Clone, Debug, Default)]
pub struct SongHashes {
    pub hashes: Vec<u32>,
    /// 原曲側のアンカーフレーム
    pub t: Vec<u32>,
    pub n_peaks: usize,
}

/// 16 kHz モノラルの曲全体からハッシュを作る。
pub fn build_song_hashes(x16: &[f32], kind: HashKind) -> SongHashes {
    let p = extract_peaks(x16);
    let mut out = SongHashes { n_peaks: p.len(), ..Default::default() };
    match kind {
        HashKind::Pair20 => {
            let mut pairs = Vec::new();
            make_pairs(&p, DT_MAX_LIB, None, &mut pairs);
            for pr in &pairs {
                if let Some(h) = hash_pair(pr, &HashParams::IDENTITY) {
                    out.hashes.push(h);
                    out.t.push(pr.t1 as u32);
                }
            }
        }
        HashKind::Triplet32 => {
            let mut tr = Vec::new();
            make_triplets(&p, DT_MAX_LIB, None, &mut tr);
            for x in &tr {
                if let Some(h) = hash_triplet(x, &HashParams::IDENTITY) {
                    out.hashes.push(h);
                    out.t.push(x.t1 as u32);
                }
            }
        }
    }
    out
}

/// 原曲フレームは 22 ビット(約 9 時間)、曲は 10 ビット(1024 曲)に詰める
const T_BITS: u32 = 22;
const T_MASK: u32 = (1 << T_BITS) - 1;
pub const MAX_SONGS: usize = 1 << (32 - T_BITS);

/// 表の添字に使うビット数(32 ビットのハッシュは上位 20 ビットで引いてから二分探索)
const INDEX_BITS: u32 = 20;

pub struct Library {
    pub songs: Vec<SongInfo>,
    pub kind: HashKind,
    /// ハッシュの上位 20 ビットが b の項目は entries[offsets[b] .. offsets[b+1]]
    offsets: Vec<u32>,
    /// (曲 << 22) | 原曲フレーム。ハッシュの順、同じハッシュの中では曲の順、曲の中では時刻順
    entries: Vec<u32>,
    /// 項目のハッシュ(32 ビットのときだけ。20 ビットのときは空)
    full: Vec<u32>,
}

impl Library {
    /// 曲ごとのハッシュから検索用の表を作る。
    pub fn from_songs(songs: Vec<SongInfo>, hashes: &[SongHashes], kind: HashKind) -> Self {
        assert_eq!(songs.len(), hashes.len());
        assert!(songs.len() <= MAX_SONGS, "曲が多すぎる({} 曲まで)", MAX_SONGS);
        let sh_bits = kind.bits() - INDEX_BITS;
        let nb = 1usize << INDEX_BITS;
        let mut counts = vec![0u32; nb + 1];
        for sh in hashes {
            for &h in &sh.hashes {
                counts[(h >> sh_bits) as usize + 1] += 1;
            }
        }
        for i in 0..nb {
            counts[i + 1] += counts[i];
        }
        let total = counts[nb] as usize;
        let mut fill = counts.clone();
        let mut entries = vec![0u32; total];
        let mut full = if sh_bits > 0 { vec![0u32; total] } else { Vec::new() };
        for (s, sh) in hashes.iter().enumerate() {
            for (&h, &t) in sh.hashes.iter().zip(&sh.t) {
                assert!(t <= T_MASK);
                let p = &mut fill[(h >> sh_bits) as usize];
                entries[*p as usize] = ((s as u32) << T_BITS) | t;
                if sh_bits > 0 {
                    full[*p as usize] = h;
                }
                *p += 1;
            }
        }
        if sh_bits > 0 {
            // 上位 20 ビットが同じ項目の中を、ハッシュの順に並べる(同じハッシュの中は曲の順・時刻順のまま)
            for b in 0..nb {
                let (lo, hi) = (counts[b] as usize, counts[b + 1] as usize);
                if hi - lo > 1 {
                    let mut v: Vec<(u32, u32)> = (lo..hi).map(|i| (full[i], entries[i])).collect();
                    v.sort_by_key(|x| x.0);
                    for (k, (h, e)) in v.into_iter().enumerate() {
                        full[lo + k] = h;
                        entries[lo + k] = e;
                    }
                }
            }
        }
        Self { songs, kind, offsets: counts, entries, full }
    }

    pub fn n_songs(&self) -> usize {
        self.songs.len()
    }

    pub fn n_entries(&self) -> usize {
        self.entries.len()
    }

    /// ハッシュ h に一致する項目。各項目は `(entry >> 22) = 曲`, `(entry & 0x3fffff) = 原曲フレーム`
    #[inline]
    pub fn lookup(&self, h: u32) -> &[u32] {
        let sh_bits = self.kind.bits() - INDEX_BITS;
        let b = (h >> sh_bits) as usize;
        let (lo, hi) = (self.offsets[b] as usize, self.offsets[b + 1] as usize);
        if sh_bits == 0 {
            return &self.entries[lo..hi];
        }
        let f = &self.full[lo..hi];
        let a = f.partition_point(|&x| x < h);
        let z = f.partition_point(|&x| x <= h);
        &self.entries[lo + a..lo + z]
    }

    #[inline]
    pub fn entry_song(e: u32) -> usize {
        (e >> T_BITS) as usize
    }

    #[inline]
    pub fn entry_t(e: u32) -> i64 {
        (e & T_MASK) as i64
    }

    /// ハッシュの種類の数と、1 種類あたりの件数(平均, 最大)
    pub fn bucket_stats(&self) -> (usize, f64, usize) {
        let mut n_kinds = 0usize;
        let mut mx = 0usize;
        if self.full.is_empty() {
            for w in self.offsets.windows(2) {
                let c = (w[1] - w[0]) as usize;
                if c > 0 {
                    n_kinds += 1;
                    mx = mx.max(c);
                }
            }
        } else {
            let mut i = 0;
            while i < self.full.len() {
                let mut j = i + 1;
                while j < self.full.len() && self.full[j] == self.full[i] {
                    j += 1;
                }
                n_kinds += 1;
                mx = mx.max(j - i);
                i = j;
            }
        }
        (n_kinds, self.entries.len() as f64 / n_kinds.max(1) as f64, mx)
    }

    /// 項目 i のハッシュ
    fn hash_at(&self, i: usize) -> u32 {
        if !self.full.is_empty() {
            return self.full[i];
        }
        // offsets の中で i を含む区間 = ハッシュ
        (self.offsets.partition_point(|&o| o as usize <= i) - 1) as u32
    }

    /// 曲ごとのハッシュに戻す(保存・複製用)
    pub fn song_hashes(&self) -> Vec<SongHashes> {
        let mut out: Vec<SongHashes> = self
            .songs
            .iter()
            .map(|s| SongHashes { n_peaks: s.n_peaks, ..Default::default() })
            .collect();
        for (i, &e) in self.entries.iter().enumerate() {
            let s = &mut out[Self::entry_song(e)];
            s.hashes.push(self.hash_at(i));
            s.t.push(e & T_MASK);
        }
        out
    }

    /// 測定用: 曲を複製して n_target 曲にした照合データを作る(人工的に増やした照合データ)。
    /// 複製は原曲フレームを (複製の番号 × 37 フレーム) ずらす。同じ曲の複製なので、入力の曲に対しては
    /// 複製の数だけ強い候補が出る(解析の負荷は実際より重く見積もる側になる)。
    pub fn augmented(&self, n_target: usize) -> Library {
        let base = self.song_hashes();
        let n0 = self.songs.len();
        let mut songs = Vec::new();
        let mut hs = Vec::new();
        for i in 0..n_target.min(MAX_SONGS) {
            let src = i % n0;
            let copy = (i / n0) as u32;
            let mut s = self.songs[src].clone();
            s.id = i;
            if copy > 0 {
                s.name = format!("{} #複製{}", s.name, copy);
            }
            let mut h = base[src].clone();
            for t in h.t.iter_mut() {
                *t += copy * 37;
            }
            songs.push(s);
            hs.push(h);
        }
        Library::from_songs(songs, &hs, self.kind)
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let songs: Vec<Value> = self
            .songs
            .iter()
            .map(|s| {
                json!({"id": s.id, "name": s.name, "path": s.path, "duration": s.duration,
                       "n_peaks": s.n_peaks, "n_hashes": s.n_hashes})
            })
            .collect();
        fs::write(dir.join("songs.json"), serde_json::to_string_pretty(&songs)?)?;
        let hs = self.song_hashes();
        let mut w = io::BufWriter::new(fs::File::create(dir.join("fingerprints.bin"))?);
        w.write_all(b"MFP1")?;
        for v in [1u32, self.kind.bits(), hs.len() as u32] {
            w.write_all(&v.to_le_bytes())?;
        }
        for s in &hs {
            w.write_all(&(s.hashes.len() as u32).to_le_bytes())?;
            for (&h, &t) in s.hashes.iter().zip(&s.t) {
                w.write_all(&h.to_le_bytes())?;
                w.write_all(&t.to_le_bytes())?;
            }
        }
        w.flush()
    }

    pub fn load(dir: &Path) -> io::Result<Library> {
        let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
        let sj: Value = serde_json::from_str(&fs::read_to_string(dir.join("songs.json"))?)?;
        let arr = sj.as_array().ok_or_else(|| bad("songs.json が配列でない"))?;
        let mut songs = Vec::new();
        for (i, v) in arr.iter().enumerate() {
            songs.push(SongInfo {
                id: i,
                name: v["name"].as_str().unwrap_or("").to_string(),
                path: v["path"].as_str().unwrap_or("").to_string(),
                duration: v["duration"].as_f64().unwrap_or(0.0),
                n_peaks: v["n_peaks"].as_u64().unwrap_or(0) as usize,
                n_hashes: v["n_hashes"].as_u64().unwrap_or(0) as usize,
            });
        }
        let mut buf = Vec::new();
        fs::File::open(dir.join("fingerprints.bin"))?.read_to_end(&mut buf)?;
        let mut pos = 0usize;
        let mut rd = |n: usize| -> io::Result<&[u8]> {
            if pos + n > buf.len() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "fingerprints.bin が途中で終わる"));
            }
            pos += n;
            Ok(&buf[pos - n..pos])
        };
        if rd(4)? != b"MFP1" {
            return Err(bad("fingerprints.bin の形式が違う"));
        }
        let u = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let ver = u(rd(4)?);
        let bits = u(rd(4)?);
        let n = u(rd(4)?) as usize;
        let kind = match (ver, bits) {
            (1, 20) => HashKind::Pair20,
            (1, 32) => HashKind::Triplet32,
            _ => return Err(bad("fingerprints.bin の版かハッシュのビット数が違う")),
        };
        if n != songs.len() {
            return Err(bad("songs.json と fingerprints.bin の曲数が違う"));
        }
        let mut hs = Vec::with_capacity(n);
        for s in 0..n {
            let c = u(rd(4)?) as usize;
            let raw = rd(c * 8)?;
            let mut sh = SongHashes { n_peaks: songs[s].n_peaks, ..Default::default() };
            sh.hashes.reserve(c);
            sh.t.reserve(c);
            for k in 0..c {
                sh.hashes.push(u(&raw[k * 8..]));
                sh.t.push(u(&raw[k * 8 + 4..]));
            }
            hs.push(sh);
        }
        Ok(Library::from_songs(songs, &hs, kind))
    }
}

/// 曲の長さ [s](16 kHz のサンプル数から)
pub fn duration_of(n_samples: usize) -> f64 {
    n_samples as f64 / SR as f64
}
