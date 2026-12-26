//! 照合データ(曲ごとのハッシュと原曲側のアンカー時刻)の作成・保存・読み込み・検索。
//!
//! 保存の形式(Python の .npz とは互換にしない)
//! - `<フォルダ>/songs.json`: 曲の一覧(id, name, path, duration, n_peaks, n_hashes, size, mtime)。path は MV の絶対パス。
//!   size と mtime は MV が変わったかを見分けるためのもの(ない照合データも読める。0 として扱う)
//! - `<フォルダ>/fingerprints.bin`: リトルエンディアン。
//!   `b"MFP1"`, u32 版(=1), u32 ハッシュのビット数(20 = ピーク対、32 = 3 点), u32 曲数, 曲ごとに [u32 件数, 件数 × (u32 ハッシュ, u32 原曲フレーム)]
//!
//! - `<フォルダ>/pairs.bin`(32 ビットのときだけ): リトルエンディアン。曲ごとのピーク対のハッシュ(20 ビットと同じ作り方)。
//!   `b"MPR1"`, u32 版(=1), u32 曲数, u64 索引の位置, 曲ごとの [件数 × (u32 ハッシュ, u32 原曲フレーム)](曲の中は (ハッシュ, 原曲フレーム) の順),
//!   索引の位置から 曲ごとに [u64 その曲の先頭の位置, u32 件数]。1 曲のぶんだけを読む(ファイル全体をメモリに載せない)
//!
//! 読み込むと、ハッシュの上位 20 ビットを添字にした表(2^20 + 1 個の開始位置)と、ハッシュ順に並べた
//! (曲, 原曲フレーム)の配列を作る。20 ビットなら 1 件の検索は表を 2 回引くだけ。32 ビットはその中を二分探索。

use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde_json::{json, Value};

use crate::peaks::{
    extract_peaks, hash_pair, hash_triplet, make_pairs, make_triplets, HashKind, HashParams, Peak, DT_MAX_LIB, SR,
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
    /// MV ファイルの大きさ [バイト]
    pub size: u64,
    /// MV ファイルの更新時刻(UNIX ミリ秒)
    pub mtime: u64,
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
    song_hashes_from_peaks(&extract_peaks(x16), kind)
}

/// 曲全体のピーク(時刻順)からハッシュを作る。
pub fn song_hashes_from_peaks(p: &[Peak], kind: HashKind) -> SongHashes {
    let mut out = SongHashes { n_peaks: p.len(), ..Default::default() };
    match kind {
        HashKind::Pair20 => {
            let mut pairs = Vec::new();
            make_pairs(p, DT_MAX_LIB, None, &mut pairs);
            for pr in &pairs {
                if let Some(h) = hash_pair(pr, &HashParams::IDENTITY) {
                    out.hashes.push(h);
                    out.t.push(pr.t1 as u32);
                }
            }
        }
        HashKind::Triplet32 => {
            let mut tr = Vec::new();
            make_triplets(p, DT_MAX_LIB, None, &mut tr);
            for x in &tr {
                if let Some(h) = hash_triplet(x, &HashParams::IDENTITY) {
                    out.hashes.push(h);
                    out.t.push(x.t1 as u32);
                }
            }
        }
    }
    // 曲の数だけ持ち続けるので、伸ばしたときの余りを残さない
    out.hashes.shrink_to_fit();
    out.t.shrink_to_fit();
    out
}

/// pairs.bin に書く 1 曲分のピーク対: (ハッシュ, 原曲フレーム) を小さい順に並べたもの
pub fn song_pairs(p: &[Peak]) -> Vec<(u32, u32)> {
    let h = song_hashes_from_peaks(p, HashKind::Pair20);
    let mut v: Vec<(u32, u32)> = h.hashes.into_iter().zip(h.t).collect();
    v.sort_unstable();
    v
}

/// 原曲フレームは 20 ビット(約 2 時間 20 分。それより後ろは照合に使わない)、曲は 12 ビット(4096 曲)に詰める
const T_BITS: u32 = 20;
const T_MASK: u32 = (1 << T_BITS) - 1;
pub const MAX_SONGS: usize = 1 << (32 - T_BITS);

/// 表の添字に使うビット数(32 ビットのハッシュは上位 20 ビットで引いてから二分探索)
const INDEX_BITS: u32 = 20;

pub struct Library {
    pub songs: Vec<SongInfo>,
    pub kind: HashKind,
    /// ハッシュの上位 20 ビットが b の項目は entries[offsets[b] .. offsets[b+1]]
    offsets: Vec<u32>,
    /// (曲 << T_BITS) | 原曲フレーム。ハッシュの順、同じハッシュの中では曲の順、曲の中では時刻順
    entries: Vec<u32>,
    /// 項目のハッシュ(32 ビットのときだけ。20 ビットのときは空)
    full: Vec<u32>,
}

impl Library {
    /// 曲ごとのハッシュから検索用の表を作る。
    pub fn from_songs(songs: Vec<SongInfo>, hashes: &[SongHashes], kind: HashKind) -> Self {
        assert_eq!(songs.len(), hashes.len());
        let each = |f: &mut dyn FnMut(usize, u32, u32)| {
            for (s, sh) in hashes.iter().enumerate() {
                for (&h, &t) in sh.hashes.iter().zip(&sh.t) {
                    f(s, h, t);
                }
            }
            Ok(())
        };
        Self::index(songs, kind, each).expect("メモリから作るので失敗しない")
    }

    /// each は (曲, ハッシュ, 原曲フレーム) を曲の順・時刻順に全部渡す。数えるときと詰めるときの 2 回呼ぶ
    fn index(songs: Vec<SongInfo>, kind: HashKind, each: impl Fn(&mut dyn FnMut(usize, u32, u32)) -> io::Result<()>) -> io::Result<Self> {
        assert!(songs.len() <= MAX_SONGS, "曲が多すぎる({} 曲まで)", MAX_SONGS);
        let sh_bits = kind.bits() - INDEX_BITS;
        let nb = 1usize << INDEX_BITS;
        let mut counts = vec![0u32; nb + 1];
        each(&mut |_, h, t| {
            if t <= T_MASK {
                counts[(h >> sh_bits) as usize + 1] += 1;
            }
        })?;
        for i in 0..nb {
            counts[i + 1] += counts[i];
        }
        let total = counts[nb] as usize;
        let mut fill = counts.clone();
        let mut entries = vec![0u32; total];
        let mut full = if sh_bits > 0 { vec![0u32; total] } else { Vec::new() };
        each(&mut |s, h, t| {
            if t > T_MASK {
                return;
            }
            let p = &mut fill[(h >> sh_bits) as usize];
            entries[*p as usize] = ((s as u32) << T_BITS) | t;
            if sh_bits > 0 {
                full[*p as usize] = h;
            }
            *p += 1;
        })?;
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
        Ok(Self { songs, kind, offsets: counts, entries, full })
    }

    pub fn n_songs(&self) -> usize {
        self.songs.len()
    }

    pub fn n_entries(&self) -> usize {
        self.entries.len()
    }

    /// ハッシュ h に一致する項目。各項目は `entry_song` と `entry_t` で曲と原曲フレームに分ける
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
        save_songs(dir, &self.songs, &self.song_hashes(), self.kind)
    }

    pub fn load(dir: &Path) -> io::Result<Library> {
        let (songs, kind) = load_info(dir)?;
        if songs.len() > MAX_SONGS {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("曲が多すぎる({MAX_SONGS} 曲まで)")));
        }
        // 曲が多いと数 GB になるので、全部をメモリに載せずにファイルから直接表にする
        Library::index(songs, kind, |f| {
            read_hashes(dir, |s, raw| {
                for (h, t) in raw {
                    f(s, h, t);
                }
            })
        })
    }
}

/// 検索用の表を作らずに保存する(曲が多いと、表を作って曲ごとに戻すのに時間とメモリがかかる)
pub fn save_songs(dir: &Path, songs: &[SongInfo], hs: &[SongHashes], kind: HashKind) -> io::Result<()> {
    assert_eq!(songs.len(), hs.len());
    fs::create_dir_all(dir)?;
    let songs: Vec<Value> = songs
        .iter()
        .map(|s| {
            json!({"id": s.id, "name": s.name, "path": s.path, "duration": s.duration,
                   "n_peaks": s.n_peaks, "n_hashes": s.n_hashes, "size": s.size, "mtime": s.mtime})
        })
        .collect();
    fs::write(dir.join("songs.json"), serde_json::to_string_pretty(&songs)?)?;
    let mut w = io::BufWriter::new(fs::File::create(dir.join("fingerprints.bin"))?);
    w.write_all(b"MFP1")?;
    for v in [1u32, kind.bits(), hs.len() as u32] {
        w.write_all(&v.to_le_bytes())?;
    }
    for s in hs {
        w.write_all(&(s.hashes.len() as u32).to_le_bytes())?;
        for (&h, &t) in s.hashes.iter().zip(&s.t) {
            w.write_all(&h.to_le_bytes())?;
            w.write_all(&t.to_le_bytes())?;
        }
    }
    w.flush()
}

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_string())
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// fingerprints.bin の先頭を読む(曲数, ハッシュの種類)
fn read_header(r: &mut impl Read) -> io::Result<(usize, HashKind)> {
    let mut magic = [0; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"MFP1" {
        return Err(bad("fingerprints.bin の形式が違う"));
    }
    let kind = match (read_u32(r)?, read_u32(r)?) {
        (1, 20) => HashKind::Pair20,
        (1, 32) => HashKind::Triplet32,
        _ => return Err(bad("fingerprints.bin の版かハッシュのビット数が違う")),
    };
    Ok((read_u32(r)? as usize, kind))
}

/// 曲の一覧とハッシュの種類
fn load_info(dir: &Path) -> io::Result<(Vec<SongInfo>, HashKind)> {
    let sj: Value = serde_json::from_str(&fs::read_to_string(dir.join("songs.json"))?)?;
    let arr = sj.as_array().ok_or_else(|| bad("songs.json が配列でない"))?;
    let songs: Vec<SongInfo> = arr
        .iter()
        .enumerate()
        .map(|(i, v)| SongInfo {
            id: i,
            name: v["name"].as_str().unwrap_or("").to_string(),
            path: v["path"].as_str().unwrap_or("").to_string(),
            duration: v["duration"].as_f64().unwrap_or(0.0),
            n_peaks: v["n_peaks"].as_u64().unwrap_or(0) as usize,
            n_hashes: v["n_hashes"].as_u64().unwrap_or(0) as usize,
            size: v["size"].as_u64().unwrap_or(0),
            mtime: v["mtime"].as_u64().unwrap_or(0),
        })
        .collect();
    let (n, kind) = read_header(&mut fs::File::open(dir.join("fingerprints.bin"))?)?;
    if n != songs.len() {
        return Err(bad("songs.json と fingerprints.bin の曲数が違う"));
    }
    Ok((songs, kind))
}

/// 曲ごとに (曲, (ハッシュ, 原曲フレーム) の並び) を渡す
fn read_hashes(dir: &Path, mut f: impl FnMut(usize, &mut dyn Iterator<Item = (u32, u32)>)) -> io::Result<()> {
    let mut r = io::BufReader::new(fs::File::open(dir.join("fingerprints.bin"))?);
    let (n, _) = read_header(&mut r)?;
    let mut buf = Vec::new();
    for s in 0..n {
        buf.resize(read_u32(&mut r)? as usize * 8, 0);
        r.read_exact(&mut buf)?;
        let u = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        f(s, &mut buf.chunks_exact(8).map(|c| (u(c), u(&c[4..]))));
    }
    Ok(())
}

/// 曲ごとのハッシュを、検索用の表にせずに読む
pub fn load_songs(dir: &Path) -> io::Result<(Vec<SongInfo>, Vec<SongHashes>, HashKind)> {
    let (songs, kind) = load_info(dir)?;
    let mut hs = Vec::with_capacity(songs.len());
    read_hashes(dir, |s, raw| {
        let (hashes, t) = raw.unzip();
        hs.push(SongHashes { hashes, t, n_peaks: songs[s].n_peaks });
    })?;
    Ok((songs, hs, kind))
}

const PAIRS_HEADER: u64 = 4 + 4 + 4 + 8;

/// pairs.bin を曲の順に書く
pub struct PairsWriter {
    w: io::BufWriter<fs::File>,
    pos: u64,
    index: Vec<(u64, u32)>,
}

impl PairsWriter {
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut w = io::BufWriter::new(fs::File::create(path)?);
        // 曲数と索引の位置は finish で書き直す
        w.write_all(&[0; PAIRS_HEADER as usize])?;
        Ok(Self { w, pos: PAIRS_HEADER, index: Vec::new() })
    }

    /// 次の曲のピーク対((ハッシュ, 原曲フレーム) の順に並べたもの)
    pub fn push(&mut self, pairs: &[(u32, u32)]) -> io::Result<()> {
        self.index.push((self.pos, pairs.len() as u32));
        for &(h, t) in pairs {
            self.w.write_all(&h.to_le_bytes())?;
            self.w.write_all(&t.to_le_bytes())?;
        }
        self.pos += pairs.len() as u64 * 8;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        for &(off, n) in &self.index {
            self.w.write_all(&off.to_le_bytes())?;
            self.w.write_all(&n.to_le_bytes())?;
        }
        self.w.seek(SeekFrom::Start(0))?;
        self.w.write_all(b"MPR1")?;
        self.w.write_all(&1u32.to_le_bytes())?;
        self.w.write_all(&(self.index.len() as u32).to_le_bytes())?;
        self.w.write_all(&self.pos.to_le_bytes())?;
        self.w.flush()
    }
}

/// pairs.bin から 1 曲分ずつ読む
pub struct PairsFile {
    f: fs::File,
    n_songs: usize,
    index_at: u64,
}

impl PairsFile {
    /// `<dir>/pairs.bin` を開く。ファイルがなければ Ok(None)。曲数が n_songs と違えば Err
    pub fn open(dir: &Path, n_songs: usize) -> io::Result<Option<Self>> {
        let mut f = match fs::File::open(dir.join("pairs.bin")) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut magic = [0; 4];
        f.read_exact(&mut magic)?;
        if &magic != b"MPR1" || read_u32(&mut f)? != 1 {
            return Err(bad("pairs.bin の形式か版が違う"));
        }
        let n = read_u32(&mut f)? as usize;
        if n != n_songs {
            return Err(bad("pairs.bin と songs.json の曲数が違う"));
        }
        let mut b = [0; 8];
        f.read_exact(&mut b)?;
        Ok(Some(Self { f, n_songs: n, index_at: u64::from_le_bytes(b) }))
    }

    /// 曲 song のピーク対((ハッシュ, 原曲フレーム) の順)
    pub fn read_song(&mut self, song: usize) -> io::Result<Vec<(u32, u32)>> {
        assert!(song < self.n_songs);
        self.f.seek(SeekFrom::Start(self.index_at + song as u64 * 12))?;
        let mut b = [0; 12];
        self.f.read_exact(&mut b)?;
        let off = u64::from_le_bytes(b[..8].try_into().unwrap());
        let n = u32::from_le_bytes(b[8..].try_into().unwrap()) as usize;
        self.f.seek(SeekFrom::Start(off))?;
        let mut buf = vec![0u8; n * 8];
        self.f.read_exact(&mut buf)?;
        let u = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        Ok(buf.chunks_exact(8).map(|c| (u(c), u(&c[4..]))).collect())
    }
}

/// 曲の長さ [s](16 kHz のサンプル数から)
pub fn duration_of(n_samples: usize) -> f64 {
    n_samples as f64 / SR as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_max_songs() {
        let song = |i: usize| SongInfo { id: i, name: String::new(), path: String::new(), duration: 0.0, n_peaks: 1, n_hashes: 1, size: 0, mtime: 0 };
        let songs: Vec<_> = (0..MAX_SONGS).map(song).collect();
        // 同じハッシュを全部の曲に入れる。2 つ目の時刻は、詰められる範囲を超える
        let hs: Vec<_> = (0..MAX_SONGS).map(|_| SongHashes { hashes: vec![7, 7], t: vec![T_MASK, T_MASK + 1], n_peaks: 1 }).collect();
        let lib = Library::from_songs(songs, &hs, HashKind::Pair20);
        let got: Vec<_> = lib.lookup(7).iter().map(|&e| (Library::entry_song(e), Library::entry_t(e))).collect();
        let want: Vec<_> = (0..MAX_SONGS).map(|i| (i, T_MASK as i64)).collect();
        assert_eq!(MAX_SONGS, 4096);
        assert_eq!(got, want);
    }

    #[test]
    fn pairs_file_reads_each_song() {
        let dir = std::env::temp_dir().join(format!("pairs-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(PairsFile::open(&dir, 3).unwrap().is_none(), "ファイルがなければ None");
        let songs = vec![vec![(1u32, 10u32), (5, 3), (5, 9)], vec![], vec![(u32::MAX, u32::MAX)]];
        let mut w = PairsWriter::create(&dir.join("pairs.bin")).unwrap();
        for s in &songs {
            w.push(s).unwrap();
        }
        w.finish().unwrap();
        let mut f = PairsFile::open(&dir, 3).unwrap().unwrap();
        for i in [2, 0, 1, 0] {
            assert_eq!(f.read_song(i).unwrap(), songs[i]);
        }
        assert!(PairsFile::open(&dir, 4).is_err(), "曲数が違えば読まない");
        let _ = fs::remove_dir_all(&dir);
    }
}
