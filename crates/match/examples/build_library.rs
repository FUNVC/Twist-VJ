//! 照合データの作成。
//!
//!   cargo run --release -p matcher --example build_library -- <MVフォルダ> <出力フォルダ> [--exclude 文字列 ...] [--hash 20|32]
//!
//! --hash 20(既定): ピーク対の 20 ビット(001 と同じ)。--hash 32: 3 点の 32 ビット(拡張。曲が多いとき用)
//!
//! <MVフォルダ> の下(再帰)にある動画ファイル(MV)の音声トラックを ffmpeg で 16 kHz モノラルにして取り出し、
//! 曲ごとのハッシュを <出力フォルダ>/songs.json と fingerprints.bin に保存する。
//! songs.json の path は MV の絶対パス。--exclude に指定した文字列をファイル名に含む MV は入れない。
//! 曲の順(= 曲番号)はパスの文字列の順(Python の build_library.py を WSL で走らせたときと同じ)。
//! MV フォルダには書き込まない。

mod common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use matcher::{build_song_hashes, HashKind, Library, SongInfo, SR};

const VIDEO_EXT: [&str; 6] = ["mp4", "mkv", "mov", "webm", "avi", "m4v"];

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if VIDEO_EXT.contains(&ext.to_ascii_lowercase().as_str()) {
                out.push(p);
            }
        }
    }
}

fn main() {
    let args = common::Args::parse(&["json"]);
    // --json: 1 曲ごとに {"file","status","error","index","total"} を標準出力に書く(UI のライブラリ表示用)。
    // ほかの表示は標準エラーに回す
    let json = args.flag("json");
    if args.pos.len() < 2 {
        eprintln!("使い方: build_library <MVフォルダ> <出力フォルダ> [--exclude 文字列 ...]");
        std::process::exit(2);
    }
    let material = PathBuf::from(&args.pos[0]);
    let out = PathBuf::from(&args.pos[1]);
    let mut excl: Vec<String> = args.all("exclude");
    // --exclude a b c の形も受ける(位置引数の 3 つ目以降)
    excl.extend(args.pos[2..].iter().cloned());
    let kind = match args.get("hash").unwrap_or("20") {
        "20" => HashKind::Pair20,
        "32" => HashKind::Triplet32,
        h => {
            eprintln!("--hash は 20(ピーク対。001 と同じ)か 32(3 点。拡張): {h}");
            std::process::exit(2)
        }
    };
    let material = std::path::absolute(&material).unwrap_or(material);
    let mut videos = Vec::new();
    walk(&material, &mut videos);
    videos.sort_by(|a, b| a.to_string_lossy().as_bytes().cmp(b.to_string_lossy().as_bytes()));
    if videos.is_empty() {
        eprintln!("動画ファイルが見つかりません: {}", material.display());
        std::process::exit(1);
    }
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
    let mut songs = Vec::new();
    let mut hashes = Vec::new();
    for (vi, v) in videos.iter().enumerate() {
        let fname = v.file_name().unwrap().to_string_lossy().to_string();
        if excl.iter().any(|e| fname.contains(e.as_str())) {
            say!("[外す] {fname}");
            report(vi, v, "failed", "excluded");
            continue;
        }
        let t0 = Instant::now();
        let x = match common::load_ffmpeg_16k(v) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("[失敗] {fname}: {e}");
                report(vi, v, "failed", &e.to_string());
                continue;
            }
        };
        let t1 = Instant::now();
        let h = build_song_hashes(&x, kind);
        let t2 = Instant::now();
        let dur = x.len() as f64 / SR as f64;
        let sid = songs.len();
        say!(
            "[{sid}] {fname}: {dur:.1}s ピーク {:.0}/s ハッシュ {:.0}/s (取り出し {:.1}s, 解析 {:.2}s)",
            h.n_peaks as f64 / dur,
            h.hashes.len() as f64 / dur,
            (t1 - t0).as_secs_f64(),
            (t2 - t1).as_secs_f64()
        );
        songs.push(SongInfo {
            id: sid,
            name: v.file_stem().unwrap().to_string_lossy().to_string(),
            path: v.to_string_lossy().to_string(),
            duration: dur,
            n_peaks: h.n_peaks,
            n_hashes: h.hashes.len(),
        });
        hashes.push(h);
        report(vi, v, "done", "");
    }
    let lib = Library::from_songs(songs, &hashes, kind);
    if let Err(e) = lib.save(&out) {
        eprintln!("保存できない: {}: {e}", out.display());
        std::process::exit(1);
    }
    let size = std::fs::metadata(out.join("fingerprints.bin")).map(|m| m.len()).unwrap_or(0);
    let (kinds, avg, mx) = lib.bucket_stats();
    say!(
        "曲 {}、ハッシュ({} ビット){} 件、照合データ {:.1} MB、所要 {:.1}s",
        lib.n_songs(),
        kind.bits(),
        lib.n_entries(),
        size as f64 / 1e6,
        t_all.elapsed().as_secs_f64()
    );
    say!("ハッシュの種類 {kinds}、1 種類あたり 平均 {avg:.2} / 最大 {mx} 件");
}
