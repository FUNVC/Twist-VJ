//! 照合データの作成。
//!
//!   cargo run --release -p matcher --example build_library -- <MVフォルダ | 一覧.txt> <出力フォルダ> [--exclude 文字列 ...] [--hash 20|32] [--reuse 前の出力フォルダ] [--jobs 数]
//!
//! --reuse: パス・大きさ・更新時刻が同じ MV は、前の照合データをそのまま使う(32 ビットで前の照合データに pairs.bin がなければ解析し直す)。
//! --jobs: 同時に解析する数(既定はコアの半分)
//! --hash 20: ピーク対の 20 ビット(001 と同じ)。--hash 32: 3 点の 32 ビット(拡張。曲が多いとき用)。既定は 500 曲まで 20、それより多ければ 32
//!
//! <MVフォルダ> の下(再帰)にある動画ファイル(MV)の音声トラックを ffmpeg で 16 kHz モノラルにして取り出し、
//! 曲ごとのハッシュを <出力フォルダ>/songs.json と fingerprints.bin に保存する。32 ビットのときは、曲ごとのピーク対を pairs.bin にも保存する。
//! songs.json の path は MV の絶対パス。--exclude に指定した文字列をファイル名に含む MV は入れない。
//! 曲の順(= 曲番号)はパスの文字列の順(Python の build_library.py を WSL で走らせたときと同じ)。
//! MV フォルダには書き込まない。
//! <MVフォルダ> の代わりに、動画のパスを 1 行ずつ書いた UTF-8 の .txt を渡すと、その動画だけを使う。
//!
//! 音声を取り出せない MV は外して続ける。解析している間に MV がなくなったら(ドライブが外れたなど)、照合データを書かずに終了コード 3 で終わる。

mod common;

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use matcher::library::{load_songs, save_songs, song_hashes_from_peaks, song_pairs, PairsWriter, MAX_SONGS};
use matcher::peaks::extract_peaks;
use matcher::{HashKind, PairsFile, SongHashes, SongInfo, SR};

/// これより多いと 20 ビットは偶然の一致が増えすぎて、演奏中の照合のメモリと処理が重くなる(1010 曲で 13 GB、2700 曲で実時間に追いつかない)
const PAIR20_MAX_SONGS: usize = 500;

/// 終了コード: MV が見つからないので照合データを書かなかった(操作画面の app/src/tools.rs が見る)
const EXIT_MISSING: i32 = 3;

const VIDEO_EXT: [&str; 6] = ["mp4", "mkv", "mov", "webm", "avi", "m4v"];

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if VIDEO_EXT.contains(&ext.to_ascii_lowercase().as_str()) && p.is_file() {
                out.push(p);
            }
        }
    }
}

/// (大きさ, 更新時刻の UNIX ミリ秒)
fn file_stamp(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((m.len(), t.as_millis() as u64))
}

/// 曲のピーク対(pairs.bin に書くもの)のありか
enum PairsAt {
    /// 前の照合データの pairs.bin の曲番号
    Old(usize),
    /// 解析した曲のピーク対を一時ファイルに書いた (位置, 件数)
    New(u64, usize),
}

type Analyzed = (SongInfo, SongHashes, Option<Vec<(u32, u32)>>);

fn analyze(v: &Path, (size, mtime): (u64, u64), kind: HashKind) -> Result<Analyzed, String> {
    let x = common::load_ffmpeg_16k(v)?;
    let p = extract_peaks(&x);
    let h = song_hashes_from_peaks(&p, kind);
    let pairs = (kind == HashKind::Triplet32).then(|| song_pairs(&p));
    let info = SongInfo {
        id: 0,
        name: v.file_stem().unwrap().to_string_lossy().to_string(),
        path: v.to_string_lossy().to_string(),
        duration: x.len() as f64 / SR as f64,
        n_peaks: h.n_peaks,
        n_hashes: h.hashes.len(),
        size,
        mtime,
    };
    Ok((info, h, pairs))
}

/// 曲の順に pairs.bin を書く。同じフォルダを --reuse に渡したときも前の pairs.bin を読み終えてから差し替える
fn write_pairs(out: &Path, at: &[PairsAt], mut old: Option<PairsFile>, tmp: &Path) -> io::Result<()> {
    let part = out.join("pairs.bin.part");
    let mut w = PairsWriter::create(&part)?;
    let mut new = fs::File::open(tmp)?;
    let mut buf = Vec::new();
    for a in at {
        let v = match *a {
            PairsAt::Old(i) => old.as_mut().expect("Old は前の pairs.bin があるときだけ").read_song(i)?,
            PairsAt::New(off, n) => {
                new.seek(SeekFrom::Start(off))?;
                buf.resize(n * 8, 0);
                new.read_exact(&mut buf)?;
                let u = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                buf.chunks_exact(8).map(|c| (u(c), u(&c[4..]))).collect()
            }
        };
        w.push(&v)?;
    }
    w.finish()?;
    // Windows では開いたままのファイルを消したり置き換えたりできない
    drop(old);
    drop(new);
    fs::remove_file(tmp)?;
    fs::rename(&part, out.join("pairs.bin"))
}

fn main() {
    let args = common::Args::parse(&["json"]);
    // --json: 1 曲ごとに {"file","status","error","index","total"} を標準出力に書く(UI のライブラリ表示用)。
    // ほかの表示は標準エラーに回す
    let json = args.flag("json");
    if args.pos.len() < 2 {
        eprintln!("使い方: build_library <MVフォルダ | 一覧.txt> <出力フォルダ> [--exclude 文字列 ...]");
        std::process::exit(2);
    }
    // 演奏中に作り直すこともあるので、既定ではコアの半分を空けておく
    let jobs = args.get("jobs").and_then(|v| v.parse::<usize>().ok()).unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get() / 2)).max(1);
    let material = PathBuf::from(&args.pos[0]);
    let out = PathBuf::from(&args.pos[1]);
    let mut excl: Vec<String> = args.all("exclude");
    // --exclude a b c の形も受ける(位置引数の 3 つ目以降)
    excl.extend(args.pos[2..].iter().cloned());
    let material = std::path::absolute(&material).unwrap_or(material);
    let mut videos = Vec::new();
    if material.extension().is_some_and(|e| e == "txt") && material.is_file() {
        match std::fs::read_to_string(&material) {
            Ok(s) => videos.extend(s.lines().filter(|l| !l.is_empty()).map(PathBuf::from)),
            Err(e) => {
                eprintln!("一覧を読めません: {}: {e}", material.display());
                std::process::exit(1);
            }
        }
    } else {
        walk(&material, &mut videos);
    }
    videos.sort_by(|a, b| a.to_string_lossy().as_bytes().cmp(b.to_string_lossy().as_bytes()));
    if videos.is_empty() {
        eprintln!("動画ファイルが見つかりません: {}", material.display());
        std::process::exit(1);
    }
    // 全部を解析したあとで失敗しないよう、先に確かめる
    if videos.len() > MAX_SONGS {
        eprintln!("動画が多すぎます({} 本。{MAX_SONGS} 本まで)", videos.len());
        std::process::exit(1);
    }
    let kind = match args.get("hash") {
        None if videos.len() > PAIR20_MAX_SONGS => HashKind::Triplet32,
        None | Some("20") => HashKind::Pair20,
        Some("32") => HashKind::Triplet32,
        Some(h) => {
            eprintln!("--hash は 20(ピーク対。001 と同じ)か 32(3 点。拡張): {h}");
            std::process::exit(2)
        }
    };
    let t_all = Instant::now();
    let total = videos.len();
    let report = |i: usize, v: &Path, status: &str, err: &str| {
        if json {
            println!(
                "{{\"file\": {}, \"status\": {}, \"error\": {}, \"index\": {}, \"total\": {}}}",
                common::json_str(&v.to_string_lossy()),
                common::json_str(status),
                if err.is_empty() { "null".to_string() } else { common::json_str(err) },
                i,
                total
            );
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
    };
    macro_rules! say {
        ($($t:tt)*) => { if json { eprintln!($($t)*) } else { println!($($t)*) } };
    }
    let mut old: HashMap<String, (SongInfo, SongHashes)> = HashMap::new();
    let mut old_pairs: Option<PairsFile> = None;
    if let Some(d) = args.get("reuse") {
        // 読めない・種類が違うときは、全部を解析し直せばよい
        match load_songs(Path::new(d)) {
            Ok((si, hs, k)) if k == kind => {
                let usable = match kind {
                    HashKind::Pair20 => true,
                    HashKind::Triplet32 => match PairsFile::open(Path::new(d), si.len()) {
                        Ok(f) => {
                            old_pairs = f;
                            if old_pairs.is_none() {
                                say!("前の照合データに pairs.bin がないので使わない");
                            }
                            old_pairs.is_some()
                        }
                        Err(e) => {
                            say!("前の照合データの pairs.bin を読めないので使わない: {e}");
                            false
                        }
                    },
                };
                if usable {
                    old.extend(si.into_iter().zip(hs).map(|(s, h)| (s.path.clone(), (s, h))));
                }
            }
            Ok(_) => say!("前の照合データはハッシュの種類が違うので使わない"),
            Err(e) => say!("前の照合データを読めないので使わない: {e}"),
        }
    }
    let mut done: Vec<Option<(SongInfo, SongHashes, Option<PairsAt>)>> = (0..total).map(|_| None).collect();
    let mut todo = Vec::new();
    for (vi, v) in videos.iter().enumerate() {
        let fname = v.file_name().unwrap().to_string_lossy();
        if excl.iter().any(|e| fname.contains(e.as_str())) {
            say!("[外す] {fname}");
            report(vi, v, "failed", "excluded");
            continue;
        }
        let stamp = file_stamp(v);
        match old.remove(v.to_string_lossy().as_ref()).filter(|(s, _)| stamp.is_some() && stamp == Some((s.size, s.mtime))) {
            Some((s, h)) => {
                let at = (kind == HashKind::Triplet32).then_some(PairsAt::Old(s.id));
                done[vi] = Some((s, h, at));
                report(vi, v, "done", "");
            }
            None => todo.push((vi, stamp.unwrap_or_default())),
        }
    }
    drop(old);
    if args.get("reuse").is_some() {
        say!("前の照合データから {} 曲を使い回す", done.iter().flatten().count());
    }

    if let Err(e) = fs::create_dir_all(&out) {
        eprintln!("出力フォルダを作れない: {}: {e}", out.display());
        std::process::exit(1);
    }
    // 解析した曲のピーク対は、全曲を持ち続けないように、届いた順に一時ファイルへ書いておく(曲の順に並べるのは最後)
    let tmp = out.join("pairs.new.tmp");
    let mut tmp_w = (kind == HashKind::Triplet32).then(|| io::BufWriter::new(fs::File::create(&tmp).expect("一時ファイルを作れない")));
    let mut tmp_pos = 0u64;
    let next = AtomicUsize::new(0);
    let mut missing = None;
    std::thread::scope(|sc| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..jobs.min(todo.len()) {
            let (tx, next, todo, videos) = (tx.clone(), &next, &todo, &videos);
            sc.spawn(move || {
                while let Some(&(vi, stamp)) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let r = analyze(&videos[vi], stamp, kind);
                    // 読んでいる途中でドライブが外れると、ffmpeg が途中までの音で正常に終わることがあるので、成功していても確かめる
                    let gone = fs::metadata(&videos[vi]).is_err();
                    if gone {
                        next.store(todo.len(), Ordering::Relaxed);
                    }
                    let _ = tx.send((vi, gone, r));
                }
            });
        }
        drop(tx);
        for (vi, gone, r) in rx {
            let v = &videos[vi];
            let fname = v.file_name().unwrap().to_string_lossy();
            if gone {
                report(vi, v, "failed", "MV が見つからない");
                missing = Some(v);
                continue;
            }
            match r {
                Ok((s, h, pairs)) => {
                    say!("[{vi}] {fname}: {:.1}s ピーク {:.0}/s ハッシュ {:.0}/s", s.duration, s.n_peaks as f64 / s.duration, s.n_hashes as f64 / s.duration);
                    let at = pairs.map(|p| {
                        let w = tmp_w.as_mut().unwrap();
                        for (h, t) in &p {
                            w.write_all(&h.to_le_bytes()).and_then(|_| w.write_all(&t.to_le_bytes())).expect("一時ファイルに書けない");
                        }
                        tmp_pos += p.len() as u64 * 8;
                        PairsAt::New(tmp_pos - p.len() as u64 * 8, p.len())
                    });
                    done[vi] = Some((s, h, at));
                    report(vi, v, "done", "");
                }
                Err(e) => {
                    eprintln!("[失敗] {fname}: {e}");
                    report(vi, v, "failed", &e);
                }
            }
        }
    });

    if let Some(v) = missing {
        if let Some(w) = tmp_w {
            drop(w);
            let _ = fs::remove_file(&tmp);
        }
        eprintln!("MV が見つからないので、照合データを書かない: {}", v.display());
        std::process::exit(EXIT_MISSING);
    }

    let mut songs = Vec::new();
    let mut hashes = Vec::new();
    let mut pairs_at = Vec::new();
    for (s, h, at) in done.into_iter().flatten() {
        songs.push(s);
        hashes.push(h);
        pairs_at.extend(at);
    }
    // 1 曲も使えない照合データで、使える照合データを置き換えさせない
    if songs.is_empty() {
        eprintln!("音声を取り出せた MV が 1 本もないので、照合データを書かない");
        std::process::exit(1);
    }
    for (i, s) in songs.iter_mut().enumerate() {
        s.id = i;
    }
    if let Err(e) = save_songs(&out, &songs, &hashes, kind) {
        eprintln!("保存できない: {}: {e}", out.display());
        std::process::exit(1);
    }
    if let Some(w) = tmp_w {
        let r = w.into_inner().map_err(|e| e.into_error()).and_then(|_| write_pairs(&out, &pairs_at, old_pairs, &tmp));
        if let Err(e) = r {
            eprintln!("pairs.bin を保存できない: {}: {e}", out.display());
            std::process::exit(1);
        }
    }
    let size = std::fs::metadata(out.join("fingerprints.bin")).map(|m| m.len()).unwrap_or(0);
    say!(
        "曲 {}、ハッシュ({} ビット){} 件、照合データ {:.1} MB、所要 {:.1}s",
        songs.len(),
        kind.bits(),
        hashes.iter().map(|h| h.hashes.len()).sum::<usize>(),
        size as f64 / 1e6,
        t_all.elapsed().as_secs_f64()
    );
}
