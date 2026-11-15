//! 窓なし・音なしの採点。フレームごとに「出した位置」と truth.json の「正しい位置」の差を記録して表にする。
//!
//! 時計:
//! - 既定(実時間): 壁時計で out_fps ごとにティックを刻む。デコーダーを待たない(play と同じ)。
//!   必要なフレームが間に合わなければ古いフレームを出し(late)、処理が 1 ティックを越えたら次のティックを落とす
//! - --fast: 時刻を k / out_fps と決め打ちし、必要なフレームがデコードされるまで待つ。
//!   位置の採点は「デコードが間に合った場合」の値になる。処理時間・落としたフレームは参考にならない

use crate::data::Inputs;
use crate::player::{Player, PlayerCfg};
use crate::sync::{CorrKind, Event, Mapping, Params};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

pub struct ScoreCfg {
    pub out_fps: f64,
    pub realtime: bool,
    pub intervals: Vec<Option<f64>>,
    pub tag: String,
    pub dump: bool,
}

#[derive(Clone)]
struct Tick {
    now: f64,
    song: Option<i64>,
    seg: Option<usize>,
    target_err: Option<f64>,
    shown_err: Option<f64>,
    frame: Option<(u64, u64, f64)>,
    map: Option<Mapping>,
    proc_ms: f64,
    late: bool,
    waiting: bool,
    past_end: bool,
}

struct CorrLog {
    song: Option<i64>,
    c: crate::sync::Correction,
}

struct Run {
    ticks: Vec<Tick>,
    events: Vec<Event>,
    corr: Vec<CorrLog>,
    fails: Vec<(f64, Option<i64>)>,
    seeks: Vec<crate::player::SeekRec>,
    missed: u64,
    wait_total: f64,
    wall: f64,
}

fn run_once(inp: &Inputs, params: Params, pcfg: PlayerCfg, cfg: &ScoreCfg) -> Run {
    let mut pl = Player::new(inp, params, pcfg.clone());
    let dur = inp.truth.duration;
    let mut ticks = Vec::new();
    let mut corr = Vec::new();
    let mut fails = Vec::new();
    let mut staging = vec![0u8; (pcfg.w * pcfg.h * 4) as usize];
    let mut missed = 0u64;
    let mut wait_total = 0.0;
    let t_start = Instant::now();
    let dt = 1.0 / cfg.out_fps;
    let mut k: u64 = 0;
    let mut nev = 0usize;
    loop {
        let deadline = k as f64 * dt;
        if deadline > dur {
            break;
        }
        let now = if cfg.realtime {
            let el = t_start.elapsed().as_secs_f64();
            if el > deadline + dt {
                // このティックの時間は前の処理で過ぎてしまった(フレームを落とした)
                missed += 1;
                k += 1;
                continue;
            }
            let wait = deadline - el;
            if wait > 0.002 {
                std::thread::sleep(Duration::from_secs_f64(wait - 0.0015));
            }
            while t_start.elapsed().as_secs_f64() < deadline {
                std::hint::spin_loop();
            }
            t_start.elapsed().as_secs_f64()
        } else {
            deadline
        };
        let t0 = Instant::now();
        let out = pl.tick(now, 0.0, &inp.recs);
        if out.changed {
            if let Some((f, _)) = pl.shown() {
                staging.copy_from_slice(&f.data);
            }
        }
        let proc = t0.elapsed().as_secs_f64() - out.wait.as_secs_f64();
        wait_total += out.wait.as_secs_f64();
        let locked = pl.sync.locked.as_ref().map(|l| l.song);
        for e in &pl.events[nev..] {
            match e {
                Event::Corrected(c) => corr.push(CorrLog { song: locked, c: c.clone() }),
                Event::ReanalysisFailed { t } => fails.push((*t, locked)),
                _ => {}
            }
        }
        nev = pl.events.len();
        let seg = locked.and_then(|s| inp.playing_segment(s, now));
        let truth = seg.map(|s| s.truth_pos(now));
        let shown = pl.shown().filter(|(_, s)| Some(*s) == locked).map(|(f, _)| (f.gen, f.n, f.pts));
        ticks.push(Tick {
            now,
            song: locked,
            seg: seg.map(|s| s.idx),
            target_err: match (out.target, truth) {
                (Some(a), Some(b)) if locked.is_some() => Some(a - b),
                _ => None,
            },
            shown_err: match (shown, truth) {
                (Some((_, _, p)), Some(b)) => Some(p - b),
                _ => None,
            },
            frame: shown,
            map: pl.sync.mapping,
            proc_ms: proc * 1000.0,
            late: out.late,
            waiting: out.waiting_first,
            past_end: out.past_end,
        });
        k += 1;
    }
    Run {
        ticks,
        events: pl.events.clone(),
        corr,
        fails,
        seeks: pl.seeks.clone(),
        missed,
        wait_total,
        wall: t_start.elapsed().as_secs_f64(),
    }
}

fn pct(v: &mut Vec<f64>, q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() - 1) as f64 * q).round() as usize;
    v[i]
}

fn ms(x: f64) -> String {
    if x.is_nan() {
        "-".into()
    } else {
        format!("{:.1}", x * 1000.0)
    }
}
fn sms(x: f64) -> String {
    if x.is_nan() {
        "-".into()
    } else {
        format!("{:+.1}", x * 1000.0)
    }
}

fn iv_label(iv: Option<f64>) -> String {
    match iv {
        None => "オフ".into(),
        Some(s) => format!("{s:.0}秒"),
    }
}

struct SegRow {
    line: String,
}

/// 表を作る。戻り値: (区間ごとの表, 全体の 1 行, フレームの表, 時間の表)
fn report(inp: &Inputs, run: &Run, iv: Option<f64>, out_fps: f64) -> (String, String, String, String) {
    let mut seg_rows = Vec::new();
    let mut all_shown = Vec::new();
    let mut all_target = Vec::new();
    let at_x = [10.0, 30.0, 90.0];
    let mut all_at: Vec<Vec<f64>> = vec![Vec::new(); 3];
    let mut all_ex90 = Vec::new();
    let mut lock_secs = Vec::new();
    let mut unlocked = 0;
    let mut all_drops = 0usize;
    for seg in inp.truth.segments.iter() {
        if !seg.in_library {
            continue;
        }
        let first_lock = run.events.iter().find_map(|e| match e {
            Event::Lock { t, song, .. } if inp.song_name(*song) == Some(seg.name.as_str()) && seg.contains(*t) => Some(*t),
            _ => None,
        });
        let relocks = run
            .events
            .iter()
            .filter(|e| matches!(e, Event::Lock { t, song, .. } if inp.song_name(*song) == Some(seg.name.as_str()) && seg.contains(*t)))
            .count()
            .saturating_sub(1);
        // 曲がまだ鳴っている(フェードアウトの前)のに外れて黒に戻った回数
        let drops = run
            .events
            .iter()
            .filter(|e| matches!(e, Event::Unlock { t, song, .. } if inp.song_name(*song) == Some(seg.name.as_str()) && *t >= seg.start && *t < seg.fade_out_start))
            .count();
        all_drops += drops;
        let tk: Vec<&Tick> = run.ticks.iter().filter(|t| t.seg == Some(seg.idx)).collect();
        let name: String = seg.name.chars().take(14).collect();
        let Some(lt) = first_lock else {
            unlocked += 1;
            seg_rows.push(SegRow { line: format!("| {} | {} | {:.2} | 未ロック | | | | | | | | | | | |", seg.idx, name, seg.speed) });
            continue;
        };
        lock_secs.push(lt - seg.start);
        let mut sh: Vec<f64> = tk.iter().filter_map(|t| t.shown_err.map(f64::abs)).collect();
        let mut tg: Vec<f64> = tk.iter().filter_map(|t| t.target_err.map(f64::abs)).collect();
        all_shown.extend(sh.iter().copied());
        all_target.extend(tg.iter().copied());
        let last_t = tk.iter().filter(|t| t.shown_err.is_some()).map(|t| t.now).fold(f64::NAN, f64::max);
        let mut at_cells = Vec::new();
        for (xi, x) in at_x.iter().enumerate() {
            let want = lt + x;
            let hit = if want <= last_t {
                tk.iter().find(|t| t.now >= want && t.shown_err.is_some()).map(|t| (t.shown_err.unwrap(), None))
            } else {
                tk.iter().rev().find(|t| t.shown_err.is_some()).map(|t| (t.shown_err.unwrap(), Some(t.now - lt)))
            };
            match hit {
                Some((e, None)) => {
                    all_at[xi].push(e.abs());
                    at_cells.push(sms(e));
                }
                Some((e, Some(el))) => {
                    all_at[xi].push(e.abs());
                    at_cells.push(format!("{} (終 {:.0}s)", sms(e), el));
                }
                None => at_cells.push("-".into()),
            }
        }
        // 90 秒の外挿: 区間の最後のアンカーのまま、正解の直線を区間の外まで延ばして比べる(再解析オフでだけ意味がある)
        let ex90 = tk
            .iter()
            .rev()
            .find_map(|t| t.map)
            .map(|m| m.pos(lt + 90.0, 0.0) - seg.truth_pos(lt + 90.0))
            .unwrap_or(f64::NAN);
        if !ex90.is_nan() {
            all_ex90.push(ex90.abs());
        }
        let cs: Vec<&CorrLog> = run
            .corr
            .iter()
            .filter(|c| c.song.and_then(|s| inp.song_name(s)) == Some(seg.name.as_str()) && seg.contains(c.c.t))
            .collect();
        let n_set = cs.iter().filter(|c| c.c.kind == CorrKind::Settle).count();
        let n_re = cs.iter().filter(|c| c.c.kind != CorrKind::Settle).count();
        let n_fail = run.fails.iter().filter(|(t, s)| s.and_then(|s| inp.song_name(s)) == Some(seg.name.as_str()) && seg.contains(*t)).count();
        let re_d = cs.iter().filter(|c| c.c.kind != CorrKind::Settle).map(|c| c.c.d.abs()).fold(f64::NAN, f64::max);
        let re_sp = cs
            .iter()
            .filter(|c| c.c.kind != CorrKind::Settle)
            .map(|c| ((c.c.speed_during - c.c.speed_before) / c.c.speed_before).abs() * 100.0)
            .fold(f64::NAN, f64::max);
        seg_rows.push(SegRow {
            line: format!(
                "| {} | {} | {:.2} | {:.1} | {} | {} | {} | {} | {} | {} | {} | {} / {} / {} | {}/{}/{} | {} | {} |",
                seg.idx,
                name,
                seg.speed,
                lt - seg.start,
                at_cells[0],
                at_cells[1],
                at_cells[2],
                if iv.is_none() { sms(ex90) } else { "-".into() },
                ms(pct(&mut sh, 0.5)),
                ms(pct(&mut sh, 0.95)),
                ms(pct(&mut sh, 1.0)),
                ms(pct(&mut tg, 0.5)),
                ms(pct(&mut tg, 0.95)),
                ms(pct(&mut tg, 1.0)),
                n_set,
                n_re,
                n_fail,
                ms(re_d),
                if re_sp.is_nan() { "-".into() } else { format!("{re_sp:.2}") } + &if relocks > 0 { format!(" (ロックし直し {relocks}、途中で黒 {drops})") } else { String::new() },
            ),
        });
    }

    let mut s = String::new();
    writeln!(s, "#### 再解析 {}\n", iv_label(iv)).unwrap();
    writeln!(s, "| 区間 | 曲 | 速度 | ロック秒 | +10s ms | +30s ms | +90s ms | 90s外挿 ms | 中央値 | 95% | 最大 | 計算位置 中央値/95%/最大 | 補正 直後/再解析/失敗 | 再解析の差 最大 ms | 再解析中の速度変化 最大 % |").unwrap();
    writeln!(s, "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|").unwrap();
    for r in &seg_rows {
        writeln!(s, "{}", r.line).unwrap();
    }

    // 全体
    let wrong_ticks = run.ticks.iter().filter(|t| t.song.is_some() && t.seg.is_none()).count();
    let locked_ticks = run.ticks.iter().filter(|t| t.seg.is_some()).count();
    let noframe = run.ticks.iter().filter(|t| t.seg.is_some() && t.shown_err.is_none()).count();
    let set: Vec<&CorrLog> = run.corr.iter().filter(|c| c.c.kind == CorrKind::Settle).collect();
    let re: Vec<&CorrLog> = run.corr.iter().filter(|c| c.c.kind != CorrKind::Settle).collect();
    let mut set_d: Vec<f64> = set.iter().map(|c| c.c.d.abs()).collect();
    let mut re_d: Vec<f64> = re.iter().map(|c| c.c.d.abs()).collect();
    let sp = |v: &[&CorrLog]| v.iter().map(|c| ((c.c.speed_during - c.c.speed_before) / c.c.speed_before).abs() * 100.0).fold(f64::NAN, f64::max);
    let jumps = run.corr.iter().filter(|c| c.c.jumped).count();
    let mut lock_m = lock_secs.clone();
    let total = format!(
        "| {} | {}/{} | {:.1} | {} / {} | {} / {} | {} / {} | {} | {} / {} / {} | {} / {} / {} | {} | {} / {} | {} | {} | {} / {} | {} | {:.0} | {} | {:.1} | {:.1} | {} |",
        iv_label(iv),
        lock_secs.len(),
        lock_secs.len() + unlocked,
        pct(&mut lock_m, 0.5),
        ms(pct(&mut all_at[0], 0.5)),
        ms(pct(&mut all_at[0], 1.0)),
        ms(pct(&mut all_at[1], 0.5)),
        ms(pct(&mut all_at[1], 1.0)),
        ms(pct(&mut all_at[2], 0.5)),
        ms(pct(&mut all_at[2], 1.0)),
        if iv.is_none() { format!("{} / {}", ms(pct(&mut all_ex90.clone(), 0.5)), ms(pct(&mut all_ex90, 1.0))) } else { "-".into() },
        ms(pct(&mut all_shown, 0.5)),
        ms(pct(&mut all_shown, 0.95)),
        ms(pct(&mut all_shown, 1.0)),
        ms(pct(&mut all_target, 0.5)),
        ms(pct(&mut all_target, 0.95)),
        ms(pct(&mut all_target, 1.0)),
        set.len(),
        ms(pct(&mut set_d, 0.5)),
        ms(pct(&mut set_d, 1.0)),
        if sp(&set).is_nan() { "-".into() } else { format!("{:.2}", sp(&set)) },
        re.len(),
        ms(pct(&mut re_d.clone(), 0.5)),
        ms(pct(&mut re_d, 1.0)),
        if sp(&re).is_nan() { "-".into() } else { format!("{:.2}", sp(&re)) },
        run.fails.len() as f64,
        jumps,
        wrong_ticks as f64 / out_fps,
        noframe as f64 / out_fps,
        all_drops,
    );
    let _ = locked_ticks;

    // フレームの出し方(速度ごと)
    #[derive(Default)]
    struct FStat {
        ticks: u64,
        repeats: u64,
        skips: u64,
        holds: BTreeMap<u32, u64>,
        dts: Vec<f64>,
        speeds: Vec<f64>,
    }
    // 区間の速度と MV ごとに分ける(MV ごとに fps が違うので、理想の保持も違う)
    let mut fs: BTreeMap<(i64, String), FStat> = BTreeMap::new();
    let mut prev: Option<&Tick> = None;
    let mut hold = 0u32;
    for t in &run.ticks {
        let key = t.seg.and_then(|i| inp.truth.segments.get(i)).map(|s| ((s.speed * 100.0).round() as i64, s.name.chars().take(14).collect::<String>()));
        let same_run = match (prev, t.frame) {
            (Some(p), Some(f)) => p.seg == t.seg && p.frame.map(|q| q.0) == Some(f.0),
            _ => false,
        };
        if let (Some(k), Some(f)) = (key, t.frame) {
            let st = fs.entry(k).or_default();
            st.ticks += 1;
            if same_run {
                let pf = prev.unwrap().frame.unwrap();
                if f.1 == pf.1 {
                    st.repeats += 1;
                    hold += 1;
                } else {
                    if f.1 > pf.1 + 1 {
                        st.skips += f.1 - pf.1 - 1;
                    }
                    if f.1 == pf.1 + 1 {
                        st.dts.push(f.2 - pf.2);
                    }
                    if hold > 0 {
                        *st.holds.entry(hold).or_default() += 1;
                    }
                    hold = 1;
                }
            } else {
                // 区間の始まり・頭出しの直後。この保持は数えない
                hold = 0;
            }
            if let Some(m) = t.map {
                st.speeds.push(m.speed(t.now));
            }
        } else {
            hold = 0;
        }
        prev = Some(t);
    }
    let mut f = String::new();
    writeln!(f, "| 再解析 | 区間の速度 | MV | 出したティック | 同じフレームを続けて出した | 飛ばしたフレーム | MV の fps(実測) | 理想の保持(ティック) | 保持の分布(ティック数:回数) | 理想より短い / 長い保持 |").unwrap();
    writeln!(f, "|---|---|---|---|---|---|---|---|---|---|").unwrap();
    for ((k, name), st) in fs.iter_mut() {
        let mut d = st.dts.clone();
        let src_fps = 1.0 / pct(&mut d, 0.5);
        let ideal = out_fps / (src_fps * (*k as f64 / 100.0));
        let longer: u64 = st.holds.iter().filter(|(h, _)| (**h as f64) > ideal.ceil()).map(|(_, c)| *c).sum();
        let shorter: u64 = st.holds.iter().filter(|(h, _)| (**h as f64) < ideal.floor()).map(|(_, c)| *c).sum();
        let dist: Vec<String> = st.holds.iter().map(|(h, c)| format!("{h}:{c}")).collect();
        writeln!(
            f,
            "| {} | {:.2} | {} | {} | {} | {} | {:.2} | {:.2} | {} | {} / {} |",
            iv_label(iv),
            *k as f64 / 100.0,
            name,
            st.ticks,
            st.repeats,
            st.skips,
            src_fps,
            ideal,
            dist.join(" "),
            shorter,
            longer
        )
        .unwrap();
    }

    // 処理時間
    let mut proc: Vec<f64> = run.ticks.iter().map(|t| t.proc_ms).collect();
    let mut proc_l: Vec<f64> = run.ticks.iter().filter(|t| t.frame.is_some()).map(|t| t.proc_ms).collect();
    let late = run.ticks.iter().filter(|t| t.late).count();
    let waiting = run.ticks.iter().filter(|t| t.waiting).count();
    let past_end = run.ticks.iter().filter(|t| t.past_end).count();
    let mut st_lat: Vec<f64> = run.seeks.iter().filter(|s| s.kind == "start").filter_map(|s| s.latency).collect();
    let mut sk_lat: Vec<f64> = run.seeks.iter().filter(|s| s.kind == "seek").filter_map(|s| s.latency).collect();
    let n_start = run.seeks.iter().filter(|s| s.kind == "start").count();
    let n_seek = run.seeks.iter().filter(|s| s.kind == "seek").count();
    let tm = format!(
        "| {} | {:.3} / {:.3} | {:.3} / {:.3} | {} | {} | {} | {} | {} | {} / {} | {} | {} / {} | {:.0} / {:.1} |",
        iv_label(iv),
        pct(&mut proc, 0.5),
        pct(&mut proc, 1.0),
        pct(&mut proc_l, 0.5),
        pct(&mut proc_l, 1.0),
        run.missed,
        late,
        waiting,
        past_end,
        n_start,
        ms(pct(&mut st_lat.clone(), 0.5)),
        ms(pct(&mut st_lat, 1.0)),
        n_seek,
        ms(pct(&mut sk_lat.clone(), 0.5)),
        ms(pct(&mut sk_lat, 1.0)),
        run.wall,
        run.wait_total,
    );
    (s, total, f, tm)
}

pub fn run(inp: &Inputs, base: Params, pcfg: PlayerCfg, cfg: &ScoreCfg, out_dir: &std::path::Path, header: &str) -> Result<String, String> {
    let mut md = String::new();
    writeln!(md, "### 採点 {} / {}({})\n", inp.mode, inp.cond, if cfg.realtime { "実時間" } else { "高速(--fast)" }).unwrap();
    writeln!(md, "{header}\n").unwrap();
    for n in &inp.notes {
        writeln!(md, "- 注: {n}").unwrap();
    }
    let mut segs = String::new();
    let mut totals = Vec::new();
    let mut frames = String::new();
    let mut times = Vec::new();
    for iv in &cfg.intervals {
        let p = Params { interval: *iv, ..base.clone() };
        eprintln!("  再解析 {} を実行中…", iv_label(*iv));
        let r = run_once(inp, p, pcfg.clone(), cfg);
        if cfg.dump {
            let mut csv = String::from("now,song,seg,target_err_ms,shown_err_ms,gen,n,pts,proc_ms,late,waiting\n");
            for t in &r.ticks {
                let o = |x: Option<f64>| x.map(|v| format!("{:.3}", v * 1000.0)).unwrap_or_default();
                writeln!(
                    csv,
                    "{:.4},{},{},{},{},{},{},{},{:.4},{},{}",
                    t.now,
                    t.song.map(|s| s.to_string()).unwrap_or_default(),
                    t.seg.map(|s| s.to_string()).unwrap_or_default(),
                    o(t.target_err),
                    o(t.shown_err),
                    t.frame.map(|f| f.0.to_string()).unwrap_or_default(),
                    t.frame.map(|f| f.1.to_string()).unwrap_or_default(),
                    t.frame.map(|f| format!("{:.4}", f.2)).unwrap_or_default(),
                    t.proc_ms,
                    t.late as u8,
                    t.waiting as u8
                )
                .unwrap();
            }
            let p = out_dir.join(format!("ticks__{}__{}__{}__{}.csv", inp.mode, inp.cond, cfg.tag, iv_label(*iv).replace('秒', "s").replace("オフ", "off")));
            std::fs::write(&p, csv).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut ev = String::new();
            for e in &r.events {
                match e {
                    Event::Lock { t, song, kind } => writeln!(ev, "{t:.2} lock song={song} {kind:?}").unwrap(),
                    Event::Corrected(c) => writeln!(
                        ev,
                        "{:.2} correct {:?} d={:+.1}ms jumped={} speed {:.5} -> {:.5}",
                        c.t,
                        c.kind,
                        c.d * 1000.0,
                        c.jumped,
                        c.speed_before,
                        c.speed_during
                    )
                    .unwrap(),
                    Event::ReanalysisFailed { t } => writeln!(ev, "{t:.2} reanalysis failed").unwrap(),
                    Event::Unlock { t, song, .. } => writeln!(ev, "{t:.2} unlock song={song}").unwrap(),
                }
            }
            for sk in &r.seeks {
                writeln!(ev, "{:.2} decoder {} first frame {:?}", sk.t, sk.kind, sk.latency.map(|l| (l * 1000.0).round())).unwrap();
            }
            let p = p.with_extension("events.txt");
            std::fs::write(&p, ev).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        let (s, t, f, tm) = report(inp, &r, *iv, cfg.out_fps);
        segs.push_str(&s);
        segs.push('\n');
        totals.push(t);
        frames.push_str(&f.lines().skip(if frames.is_empty() { 0 } else { 2 }).collect::<Vec<_>>().join("\n"));
        frames.push('\n');
        times.push(tm);
    }
    writeln!(md, "\n#### 全体(位置のずれは「出したフレームの時刻 − 正しい位置」。ms)\n").unwrap();
    writeln!(md, "| 再解析 | ロックした区間 | ロック秒 中央値 | +10s 中央値 / 最大 | +30s 中央値 / 最大 | +90s(終わり)中央値 / 最大 | 90s外挿 中央値 / 最大 | ずれ 中央値 / 95% / 最大 | 計算位置 中央値 / 95% / 最大 | 直後の補正 回数 | 差 中央値 / 最大 ms | 速度変化 最大 % | 再解析の補正 回数 | 差 中央値 / 最大 ms | 速度変化 最大 % | 再解析の失敗 | 飛ばした補正 | 鳴っていない曲を出した秒 | ロック中に絵がない秒 | 曲の途中で黒に戻った回数 |").unwrap();
    writeln!(md, "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|").unwrap();
    for t in &totals {
        writeln!(md, "{t}").unwrap();
    }
    writeln!(md, "\n#### 区間ごと(+10s/+30s/+90s は符号つき。正 = 映像が先。区間が先に終わったら「終」と経過秒)\n").unwrap();
    md.push_str(&segs);
    writeln!(md, "#### フレームの出し方(出力 {:.0} Hz)\n", cfg.out_fps).unwrap();
    md.push_str(&frames);
    writeln!(md, "\n#### 処理時間と頭出し\n").unwrap();
    writeln!(md, "| 再解析 | 1ティックの処理 中央値 / 最大 ms | (絵を出したティックだけ)中央値 / 最大 ms | 落としたティック | 間に合わなかったフレーム | 最初のフレーム待ち | MV の終わりを越えた | 曲の差し替え 回数 | 最初のフレームまで 中央値 / 最大 ms | 頭出し 回数 | 最初のフレームまで 中央値 / 最大 ms | 実行秒 / デコード待ち秒 |").unwrap();
    writeln!(md, "|---|---|---|---|---|---|---|---|---|---|---|---|").unwrap();
    for t in &times {
        writeln!(md, "{t}").unwrap();
    }
    let p = out_dir.join(format!("score__{}__{}__{}.md", inp.mode, inp.cond, cfg.tag));
    std::fs::write(&p, &md).map_err(|e| format!("{}: {e}", p.display()))?;
    eprintln!("書いた: {}", p.display());
    Ok(md)
}
