//! ストリーミング照合をファイルで走らせる(001 の run_match.py と同じ形の jsonl を書く)。
//!
//!   cargo run --release -p matcher --example run_match -- <照合データのフォルダ> <テスト音声> <結果.jsonl>
//!       [--method A|AB|ABC(既定 ABC)] [--chunk 0.5] [--augment 曲数] [--limit 秒]
//!
//! テスト音声: .wav(resample_poly と同じ式で 16 kHz に)、.f32(16 kHz モノラル f32le)、ほかは ffmpeg。
//! 先頭から chunk 秒ずつ照合器に渡し、各時点の上位 3 候補を書く。渡された音だけを使う(先を覗かない)。
//! 処理時間などは <結果>.meta.json に書く(結果の拡張子 .jsonl を .meta.json に替えた名前)。
//! --augment N: 照合データの曲を複製して N 曲相当にして測る(人工的に増やした照合データ。測定用)。

mod common;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use common::num;
use matcher::{Library, Method, StreamingMatcher, SR};

fn main() {
    let args = common::Args::parse(&[]);
    if args.pos.len() < 3 {
        eprintln!("使い方: run_match <照合データ> <テスト音声> <結果.jsonl> [--method ABC] [--chunk 0.5] [--augment N] [--limit 秒]");
        std::process::exit(2);
    }
    let libdir = PathBuf::from(&args.pos[0]);
    let input = PathBuf::from(&args.pos[1]);
    let out = PathBuf::from(&args.pos[2]);
    let method: Method = args.get("method").unwrap_or("ABC").parse().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2)
    });
    let chunk = args.f64_or("chunk", 0.5);
    let t_load = Instant::now();
    let mut lib = Library::load(&libdir).unwrap_or_else(|e| {
        eprintln!("照合データを読めない: {}: {e}", libdir.display());
        std::process::exit(1)
    });
    if let Some(n) = args.get("augment").and_then(|v| v.parse::<usize>().ok()) {
        lib = lib.augmented(n);
    }
    let lib_sec = t_load.elapsed().as_secs_f64();
    let lib = Arc::new(lib);
    let mut x16 = common::load_input_16k(&input).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    if let Some(l) = args.get("limit").and_then(|v| v.parse::<f64>().ok()) {
        x16.truncate((l * SR as f64) as usize);
    }
    let mut m = StreamingMatcher::new(lib.clone(), method);
    let n = (chunk * SR as f64).round() as usize;
    if let Some(d) = out.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(&out).expect("結果を書けない"));
    let t0 = Instant::now();
    let mut max_step = 0.0f64;
    let mut max_window = 0usize;
    let mut max_hot = 0usize;
    let mut i = 0;
    while i < x16.len() {
        let e = (i + n).min(x16.len());
        let ts = Instant::now();
        let est = m.push(&x16[i..e]);
        max_step = max_step.max(ts.elapsed().as_secs_f64());
        max_window = max_window.max(m.window_matches());
        max_hot = max_hot.max(m.hot_keys());
        let t = e as f64 / SR as f64;
        let c: Vec<String> = est
            .iter()
            .take(3)
            .map(|e| {
                format!(
                    "{{\"song\": {}, \"pos\": {}, \"speed\": {}, \"conf\": {}, \"hyp\": {}, \"hyp_kind\": \"{}\"}}",
                    e.song,
                    num(e.pos, 4),
                    num(e.speed, 6),
                    num(e.conf, 2),
                    e.hyp,
                    m.hyps[e.hyp].kind
                )
            })
            .collect();
        writeln!(f, "{{\"t\": {}, \"cands\": [{}]}}", num(t, 3), c.join(", ")).unwrap();
        i = e;
    }
    f.flush().unwrap();
    let el = t0.elapsed().as_secs_f64();
    let dur = x16.len() as f64 / SR as f64;
    let tm = m.timing;
    let (kinds, avg, mx) = lib.bucket_stats();
    let meta = format!(
        "{{\n \"input\": {},\n \"method\": \"{:?}\",\n \"chunk\": {},\n \"n_hyps\": {},\n \"n_songs\": {},\n \"hash_bits\": {},\n \"lib_entries\": {},\n \"lib_hash_kinds\": {},\n \"lib_bucket_avg\": {:.3},\n \"lib_bucket_max\": {},\n \"lib_load_sec\": {:.3},\n \"audio_sec\": {:.4},\n \"wall_sec\": {:.4},\n \"realtime_factor\": {:.6},\n \"max_step_sec\": {:.4},\n \"matches_total\": {},\n \"matches_per_audio_sec\": {:.1},\n \"max_window_matches\": {},\n \"max_hot_keys\": {},\n \"hot_rebuilds\": {},\n \"timing\": {{\"extract\": {:.4}, \"lookup\": {:.4}, \"analyze\": {:.4}, \"refine\": {:.4}}}\n}}\n",
        common::json_str(&input.to_string_lossy()),
        method,
        chunk,
        m.hyps.len(),
        lib.n_songs(),
        lib.kind.bits(),
        lib.n_entries(),
        kinds,
        avg,
        mx,
        lib_sec,
        dur,
        el,
        el / dur,
        max_step,
        m.n_matches_total(),
        m.n_matches_total() as f64 / dur,
        max_window,
        max_hot,
        m.n_rebuild(),
        tm.extract,
        tm.lookup,
        tm.analyze,
        tm.refine
    );
    let meta_path = {
        let s = out.to_string_lossy().to_string();
        PathBuf::from(s.strip_suffix(".jsonl").unwrap_or(&s).to_string() + ".meta.json")
    };
    std::fs::write(&meta_path, &meta).unwrap();
    println!(
        "{}: {:.0}s の音声を {:.2}s で処理(実時間の {:.2}%)。曲 {}、方式 {:?}、内訳 抽出 {:.2}s / 引く {:.2}s / 解析 {:.2}s(うち直線当て {:.2}s)、1 塊の最大 {:.0} ms",
        input.file_name().unwrap().to_string_lossy(),
        dur,
        el,
        el / dur * 100.0,
        lib.n_songs(),
        method,
        tm.extract,
        tm.lookup,
        tm.analyze,
        tm.refine,
        max_step * 1000.0
    );
}
