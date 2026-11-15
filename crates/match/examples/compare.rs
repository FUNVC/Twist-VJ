//! 照合結果の突き合わせ(Rust の結果と Python の結果)。
//!
//!   cargo run --release -p matcher --example compare -- <結果.jsonl> <Python の結果.jsonl> [--theta 10] [--show 10]
//!
//! 時刻ごとに第 1 候補を比べる。
//! - 第 1 候補の曲の一致率: どちらかに候補がある時点のうち、両方の第 1 候補が同じ曲だった割合
//! - 確信度 >= theta の時点だけで見た一致率(score.py が「出した」とみなす時点)
//! - 同じ曲のときの位置の差・速度の差・確信度の差(中央値 / 95% / 最大)

mod common;

use std::path::Path;

use serde_json::Value;

struct Step {
    t: f64,
    top: Option<(i64, f64, f64, f64)>, // song, pos, speed, conf
}

fn load(p: &Path) -> Vec<Step> {
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| {
        eprintln!("{}: {e}", p.display());
        std::process::exit(1)
    });
    s.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("JSON でない行");
            let top = v["cands"].as_array().and_then(|a| a.first()).map(|c| {
                (
                    c["song"].as_i64().unwrap_or(-1),
                    c["pos"].as_f64().unwrap_or(f64::NAN),
                    c["speed"].as_f64().unwrap_or(f64::NAN),
                    c["conf"].as_f64().unwrap_or(0.0),
                )
            });
            Step { t: v["t"].as_f64().unwrap_or(f64::NAN), top }
        })
        .collect()
}

fn stats(v: &mut [f64]) -> String {
    if v.is_empty() {
        return "—".into();
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    format!("中央値 {:.4} / 95% {:.4} / 最大 {:.4}(n={})", q(0.5), q(0.95), v[v.len() - 1], v.len())
}

fn main() {
    let args = common::Args::parse(&[]);
    if args.pos.len() < 2 {
        eprintln!("使い方: compare <結果.jsonl> <Python の結果.jsonl> [--theta 10] [--show 10]");
        std::process::exit(2);
    }
    let a = load(Path::new(&args.pos[0]));
    let b = load(Path::new(&args.pos[1]));
    let theta = args.f64_or("theta", 10.0);
    let show = args.f64_or("show", 10.0) as usize;
    let n = a.len().min(b.len());
    if a.len() != b.len() {
        println!("注意: 行数が違う(Rust {}、Python {})。先頭 {} 行で比べる", a.len(), b.len(), n);
    }
    let (mut any, mut same, mut both_empty, mut only_a, mut only_b) = (0, 0, 0, 0, 0);
    let (mut any_th, mut same_th) = (0, 0);
    let (mut dpos, mut dspd, mut dconf, mut dconf_rel) = (vec![], vec![], vec![], vec![]);
    let mut shown = 0;
    let mut bad_t = 0;
    for i in 0..n {
        let (x, y) = (&a[i], &b[i]);
        if (x.t - y.t).abs() > 1e-3 {
            bad_t += 1;
        }
        match (x.top, y.top) {
            (None, None) => both_empty += 1,
            (Some(_), None) => {
                any += 1;
                only_a += 1
            }
            (None, Some(_)) => {
                any += 1;
                only_b += 1
            }
            (Some(p), Some(q)) => {
                any += 1;
                if p.0 == q.0 {
                    same += 1;
                    dpos.push((p.1 - q.1).abs());
                    dspd.push((p.2 - q.2).abs());
                    dconf.push((p.3 - q.3).abs());
                    dconf_rel.push((p.3 - q.3).abs() / q.3.max(1e-9));
                }
            }
        }
        let ta = x.top.filter(|p| p.3 >= theta).map(|p| p.0);
        let tb = y.top.filter(|p| p.3 >= theta).map(|p| p.0);
        if ta.is_some() || tb.is_some() {
            any_th += 1;
            if ta == tb {
                same_th += 1;
            } else if shown < show {
                shown += 1;
                println!("  食い違い t={:.1}: Rust {:?} / Python {:?}", x.t, x.top, y.top);
            }
        }
    }
    let pct = |a: usize, b: usize| if b == 0 { 0.0 } else { a as f64 / b as f64 * 100.0 };
    println!("時点 {n}(時刻のずれ {bad_t})、両方とも候補なし {both_empty}");
    println!(
        "第 1 候補の曲の一致: {same}/{any} = {:.2}%(Rust だけ候補あり {only_a}、Python だけ {only_b})",
        pct(same, any)
    );
    println!("確信度 >= {theta} で見た一致: {same_th}/{any_th} = {:.2}%", pct(same_th, any_th));
    println!("同じ曲のときの位置の差 [s]: {}", stats(&mut dpos));
    println!("同じ曲のときの速度の差: {}", stats(&mut dspd));
    println!("同じ曲のときの確信度の差: {}", stats(&mut dconf));
    println!("同じ曲のときの確信度の差(Python 比): {}", stats(&mut dconf_rel));
}
