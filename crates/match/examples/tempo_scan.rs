//! テンポの解析をファイルで走らせる(実時間を待たない)。時刻ごとの BPM を書き、正解があれば区間ごとの表を出す。
//!
//!   cargo run --release -p matcher --example tempo_scan -- <テスト音声> [--out 結果.tsv] [--truth truth.json]
//!       [--chunk 0.5] [--limit 秒]
//!
//! 結果.tsv: t(塊の終わりの秒)、bpm、conf、beat(拍の頭の秒。音声の先頭から)、q(自己相関の山の高さ)。決まっていない行は空。
//! --truth: build_mix の truth.json。区間(曲)ごとに、前後の曲が混ざらない範囲(fade_in_end〜fade_out_start)の
//! BPM の中央値・最小・最大・確信度、速度で割った値(原曲の BPM の推定。同じ曲なら同じになるはず)、
//! 追いつくまでの秒数(区間の始まり = 前の曲のフェードアウトの始まりから、中央値 ±1% に入ってそのまま留まるまで)を標準出力に書く。

mod common;

use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use matcher::{TempoTracker, SR};

fn main() {
    let args = common::Args::parse(&[]);
    if args.pos.is_empty() {
        eprintln!("使い方: tempo_scan <テスト音声> [--out 結果.tsv] [--truth truth.json] [--chunk 0.5] [--limit 秒]");
        std::process::exit(2);
    }
    let input = PathBuf::from(&args.pos[0]);
    let mut x = common::load_input_16k(&input).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    if let Some(l) = args.get("limit").and_then(|v| v.parse::<f64>().ok()) {
        x.truncate((l * SR as f64) as usize);
    }
    let n = (args.f64_or("chunk", 0.5) * SR as f64).round() as usize;
    let mut tr = TempoTracker::new();
    let mut rows: Vec<(f64, Option<matcher::TempoEstimate>, f64)> = Vec::new();
    let t0 = Instant::now();
    for c in x.chunks(n) {
        let e = tr.push(c);
        rows.push((tr.samples_in() as f64 / SR as f64, e, tr.last_quality()));
    }
    let el = t0.elapsed().as_secs_f64();
    let dur = x.len() as f64 / SR as f64;
    eprintln!("{:.1} 秒の音を {:.3} 秒で処理(実時間の {:.3}%、1 塊あたり平均 {:.3} ms)", dur, el, el / dur * 100.0, el / rows.len() as f64 * 1000.0);
    if let Some(o) = args.get("out") {
        let mut f = std::io::BufWriter::new(std::fs::File::create(o).expect("結果を書けない"));
        writeln!(f, "t\tbpm\tconf\tbeat\tq").unwrap();
        for (t, e, q) in &rows {
            match e {
                Some(e) => writeln!(f, "{t:.2}\t{:.3}\t{:.3}\t{:.4}\t{q:.4}", e.bpm, e.conf, e.beat_sample / SR as f64).unwrap(),
                None => writeln!(f, "{t:.2}\t\t\t\t{q:.4}").unwrap(),
            }
        }
    }
    let Some(tp) = args.get("truth") else { return };
    let truth: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(tp).expect("truth を読めない")).expect("truth の JSON");
    let segs = truth["segments"].as_array().expect("segments");
    println!("| # | 曲 | 速度 | 範囲 [s] | BPM 中央値 | 最小〜最大 | conf 平均 | BPM ÷ 速度 | 追いつくまで [s] |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for s in segs {
        let f = |k: &str| s[k].as_f64().unwrap_or(0.0);
        let (start, a, b, speed) = (f("start"), f("fade_in_end"), f("fade_out_start"), f("speed"));
        let name: String = s["name"].as_str().unwrap_or("").chars().take(24).collect();
        let sid = s["song_id"].as_i64().map(|v| v.to_string()).unwrap_or("-".into());
        let mut v: Vec<f64> = rows.iter().filter(|(t, _, _)| *t >= a && *t <= b).filter_map(|(_, e, _)| e.map(|e| e.bpm)).collect();
        let cs: Vec<f64> = rows.iter().filter(|(t, _, _)| *t >= a && *t <= b).filter_map(|(_, e, _)| e.map(|e| e.conf)).collect();
        if v.is_empty() {
            println!("| {} | {sid} {name} | {speed:.2} | {a:.0}〜{b:.0} | — | — | — | — | — |", s["idx"]);
            continue;
        }
        v.sort_by(|p, q| p.partial_cmp(q).unwrap());
        let med = v[v.len() / 2];
        // 追いつくまで: start 以降で ±1% に入り、b まで出ない最初の時刻
        let mut catch: Option<f64> = None;
        for (t, e, _) in rows.iter().filter(|(t, _, _)| *t > start && *t <= b) {
            let ok = e.map(|e| (e.bpm / med - 1.0).abs() < 0.01).unwrap_or(false);
            if ok && catch.is_none() {
                catch = Some(*t);
            } else if !ok {
                catch = None;
            }
        }
        let cm = cs.iter().sum::<f64>() / cs.len() as f64;
        println!(
            "| {} | {sid} {name} | {speed:.2} | {a:.0}〜{b:.0} | {med:.2} | {:.2}〜{:.2} | {cm:.2} | {:.2} | {} |",
            s["idx"],
            v[0],
            v[v.len() - 1],
            med / speed,
            catch.map(|c| format!("{:.1}(混ざり終わりから {:.1})", c - start, c - a)).unwrap_or("—".into())
        );
    }
}
