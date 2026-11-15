"""採点。

使い方:
  python score.py <作業フォルダ> [--theta 10] [--persist 1] [--methods ...] [--conds ...] [--out scores.md]

照合器の出力(results/*.jsonl)と正解(mixes/<モード>/truth.json)を比べ、表を出す。
表は標準出力と <作業フォルダ>/<--out>(既定 scores.md)に書く。
条件は 001 の 3 つ(clean / reverb_noise / bass_dist)に加えて、results/ にある 002 のマイク入力の条件
(mic_*)も自動で並べる。模擬録音(sim_*、道具の動作確認用)は --conds で名前を書いたときだけ並べる。

判定の決まり(甘くしないため、ここに固定して書く)
- 出力: 各時点の第 1 候補。確信度 >= theta のときだけ「出した」とみなす。
  persist > 1 のときは、直近 persist 時点が同じ曲・位置の差 0.2 秒以内で続いたときだけ出す。
- 鳴っている曲: 区間の 開始 <= t <= 終了(フェードの途中も含む。終了後は含まない。時刻の丸め 1 ms だけ許す)。
- 誤検出(曲違い): 出した曲が、その時点で鳴っているライブラリ内の曲のどれでもない。
  ライブラリ外の曲だけが鳴っているときに何かを出すのも、終わった曲を出し続けるのもこれに入る。
  連続した誤りの時点は 1 回と数える。
- 位置違い: 曲は正しいが、位置の誤差が 1 秒を超える(サビの繰り返しへの取り違えなど)。別に数える。
- ロック: 区間の開始(フェードインの始まり)以降で、その区間の曲を出し、位置の誤差が 100 ms 以内になった最初の時点。
  ロックまでの秒数は区間の開始から測る(参考としてフェードイン終了からの値も出す)。
  区間の終わりまでロックしなければ「未ロック」。
- 検出: 参考。第 3 候補までのどれかが、確信度 >= theta でその区間の曲を位置の誤差 100 ms 以内で出した最初の時点。
  クロスフェード中に「次の曲が来た」とわかるまでの時間で、出力をいつ切り替えるか(第 1 候補になるのを待つか)とは別。
- ロック時の速度誤差: ロックした時点の速度の誤差(本番は「ロック時に 1 回だけ合わせて流しっぱなし」なので、これが効く)。
- 位置・速度の誤差: ロック後、区間内で、その区間の曲を出している時点すべて(位置違いも含む)。
"""
from __future__ import annotations

import argparse
import json
from collections import defaultdict
from pathlib import Path

import numpy as np

CONDS = ["clean", "reverb_noise", "bass_dist"]
COND_JA = {"clean": "きれい", "reverb_noise": "残響+雑音", "bass_dist": "低音歪み"}
THETAS = [3, 5, 8, 10, 12, 15, 20, 25, 30, 40]
EPS = 0.001  # run_match.py は時刻を 1 ms 単位に丸めて書くので、その分だけ区間の終わりを許す


def cond_label(co: str) -> str:
    if co in COND_JA:
        return COND_JA[co]
    if co.startswith("sim_"):
        return f"模擬録音 {co}"  # 道具の動作確認用。マイク入力の結果ではない
    if co.startswith("mic_"):
        return f"マイク {co}"
    return co


def discover_conds(work: Path) -> list[str]:
    """001 の 3 条件 + results/ にあるマイク入力の条件 mic_*(名前順)。模擬録音 sim_* は --conds で指定したときだけ。"""
    found = {p.name.split("__")[1] for p in (work / "results").glob("*__*__*.jsonl")}
    return CONDS + sorted(c for c in found if c.startswith("mic_"))


def load(work: Path, mode: str, cond: str, method: str):
    truth = json.loads((work / "mixes" / mode / "truth.json").read_text(encoding="utf-8"))
    p = work / "results" / f"{mode}__{cond}__{method}.jsonl"
    if not p.exists():
        return truth, None
    recs = [json.loads(l) for l in p.read_text().splitlines()]
    return truth, recs


def reported(recs, theta: float, persist: int):
    """各時点の (曲 or None, 位置, 速度)。"""
    out = []
    hist = []
    for r in recs:
        c = r["cands"][0] if r["cands"] else None
        cur = (c["song"], c["pos"], c["speed"], r["t"]) if (c and c["conf"] >= theta) else None
        hist.append(cur)
        ok = cur is not None
        if ok and persist > 1:
            if len(hist) < persist:
                ok = False
            else:
                for h in hist[-persist:-1]:
                    if h is None or h[0] != cur[0] or abs(h[1] + h[2] * (cur[3] - h[3]) - cur[1]) > 0.2:
                        ok = False
                        break
        out.append((r["t"], cur[0] if ok else None, cur[1] if ok else None, cur[2] if ok else None))
    return out


def truth_pos(seg, t):
    return seg["src_start"] + seg["speed"] * (t - seg["start"])


def evaluate(truth, recs, theta: float, persist: int):
    segs = truth["segments"]
    rep = reported(recs, theta, persist)
    false_steps, wrongpos_steps = [], []
    for t, s, pos, sp in rep:
        if s is None:
            false_steps.append(False)
            wrongpos_steps.append(False)
            continue
        act = [g for g in segs if g["in_library"] and g["start"] <= t <= g["end"] + EPS and g["song_id"] == s]
        false_steps.append(len(act) == 0)
        wrongpos_steps.append(bool(act) and min(abs(pos - truth_pos(g, t)) for g in act) > 1.0)

    def events(flags):
        n, prev = 0, False
        for f in flags:
            if f and not prev:
                n += 1
            prev = f
        return n

    per_seg = []
    for g in segs:
        if not g["in_library"]:
            continue
        det = None
        for r in recs:
            if det is not None or not (g["start"] <= r["t"] <= g["end"]):
                continue
            for c in r["cands"]:
                if c["song"] == g["song_id"] and c["conf"] >= theta and abs(c["pos"] - truth_pos(g, r["t"])) <= 0.1:
                    det = r["t"]
                    break
        lock = None
        serr_lock = None
        perr, serr = [], []
        for t, s, pos, sp in rep:
            if not (g["start"] <= t <= g["end"]) or s != g["song_id"]:
                continue
            e = pos - truth_pos(g, t)
            if lock is None and abs(e) <= 0.1:
                lock = t
                serr_lock = abs(sp - g["speed"]) / g["speed"]
            if lock is not None:
                perr.append(abs(e))
                serr.append(abs(sp - g["speed"]) / g["speed"])
        per_seg.append({"idx": g["idx"], "kind": g["kind"], "song": g["song_id"], "source": g["source"],
                        "lock": None if lock is None else lock - g["start"],
                        "detect": None if det is None else det - g["start"],
                        "lock_from_fade_end": None if lock is None else lock - g["fade_in_end"],
                        "serr_lock": serr_lock, "perr": perr, "serr": serr})
    return {"false_events": events(false_steps), "false_steps": int(sum(false_steps)),
            "wrongpos_events": events(wrongpos_steps), "segs": per_seg, "n_steps": len(rep)}


def summarize(segs: list[dict]):
    locks = [s["lock"] for s in segs if s["lock"] is not None]
    locks2 = [s["lock_from_fade_end"] for s in segs if s["lock"] is not None]
    dets = [s["detect"] for s in segs if s["detect"] is not None]
    sl = [s["serr_lock"] for s in segs if s["serr_lock"] is not None]
    perr = np.concatenate([s["perr"] for s in segs]) if any(s["perr"] for s in segs) else np.zeros(0)
    serr = np.concatenate([s["serr"] for s in segs]) if any(s["serr"] for s in segs) else np.zeros(0)

    def q(a, p):
        return float(np.percentile(a, p)) if len(a) else float("nan")

    return {"n": len(segs), "unlocked": len(segs) - len(locks),
            "lock_med": q(locks, 50), "lock_max": max(locks) if locks else float("nan"),
            "lock2_med": q(locks2, 50), "det_med": q(dets, 50),
            "sl_med_pct": q(sl, 50) * 100, "sl_max_pct": (max(sl) * 100 if sl else float("nan")),
            "perr_med_ms": q(perr, 50) * 1000, "perr_p95_ms": q(perr, 95) * 1000,
            "serr_med_pct": q(serr, 50) * 100, "serr_p95_pct": q(serr, 95) * 100}


def fmt(v, f="{:.1f}"):
    return "-" if v is None or (isinstance(v, float) and np.isnan(v)) else f.format(v)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("work", type=Path)
    ap.add_argument("--theta", type=float, default=10)
    ap.add_argument("--persist", type=int, default=1)
    ap.add_argument("--methods", nargs="*", default=["A", "AB", "ABC"])
    ap.add_argument("--modes", nargs="*", default=["A", "B", "C"])
    ap.add_argument("--conds", nargs="*", help="条件(既定: 001 の 3 条件 + results/ にある mic_*)")
    ap.add_argument("--out", default="scores.md", help="書き出すファイル名(作業フォルダの中。既定 scores.md)")
    args = ap.parse_args()
    W = args.work
    conds = args.conds or discover_conds(W)
    lines = []
    P = lines.append
    songs = json.loads((W / "library" / "songs.json").read_text(encoding="utf-8"))
    P(f"# 採点表(確信度しきい値 {args.theta:g}, 持続 {args.persist} 時点)\n")
    P(f"照合データの曲数: {len(songs)}\n")
    P("| 方式 | ミックス | 区間の種類 | 条件 | 区間数 | 未ロック | ロック秒 中央値 | ロック秒 最大 | (フェード後から) | 検出秒 中央値 | "
      "位置誤差 中央値 ms | 位置誤差 95% ms | 速度誤差 中央値 % | 速度誤差 95% % | ロック時の速度誤差 中央値 % | 同 最大 % | 誤検出(曲違い) | 位置違い |")
    P("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    allres = {}
    for me in args.methods:
        for mo in args.modes:
            for co in conds:
                truth, recs = load(W, mo, co, me)
                if recs is None:
                    continue
                ev = evaluate(truth, recs, args.theta, args.persist)
                allres[(me, mo, co)] = (truth, recs)
                kinds = sorted({s["kind"] for s in ev["segs"]})
                for i, k in enumerate(kinds):
                    sm = summarize([s for s in ev["segs"] if s["kind"] == k])
                    fe = str(ev["false_events"]) if i == 0 else "〃"
                    wp = str(ev["wrongpos_events"]) if i == 0 else "〃"
                    P(f"| {me} | {mo} | {k} | {cond_label(co)} | {sm['n']} | {sm['unlocked']} | {fmt(sm['lock_med'])} | "
                      f"{fmt(sm['lock_max'])} | {fmt(sm['lock2_med'])} | {fmt(sm['det_med'])} | {fmt(sm['perr_med_ms'])} | {fmt(sm['perr_p95_ms'])} | "
                      f"{fmt(sm['serr_med_pct'], '{:.3f}')} | {fmt(sm['serr_p95_pct'], '{:.3f}')} | "
                      f"{fmt(sm['sl_med_pct'], '{:.3f}')} | {fmt(sm['sl_max_pct'], '{:.3f}')} | {fe} | {wp} |")
    P("\n誤検出(曲違い)と位置違いはミックス全体での回数(区間の種類で分けない)。\n")

    # 原曲 / MV 音声 の別(ミックス A, 方式ごと)
    P("## 音源の種類別(きれいな音)\n")
    P("| 方式 | ミックス | 音源 | 区間数 | 未ロック | ロック秒 中央値 | 位置誤差 中央値 ms | 速度誤差 中央値 % |")
    P("|---|---|---|---|---|---|---|---|")
    for (me, mo, co), (truth, recs) in allres.items():
        if co != "clean":
            continue
        ev = evaluate(truth, recs, args.theta, args.persist)
        for src in ("original", "mv_audio"):
            ss = [s for s in ev["segs"] if s["source"] == src]
            if not ss:
                continue
            sm = summarize(ss)
            P(f"| {me} | {mo} | {'原曲' if src == 'original' else 'MV音声'} | {sm['n']} | {sm['unlocked']} | "
              f"{fmt(sm['lock_med'])} | {fmt(sm['perr_med_ms'])} | {fmt(sm['serr_med_pct'], '{:.3f}')} |")

    # しきい値の掃引
    for persist in sorted({1, 3, args.persist}):
        P(f"\n## 確信度しきい値の掃引(持続 {persist} 時点)\n")
        P("各セル: 誤検出(曲違い)の回数 / ロック秒の中央値 / 未ロック区間数\n")
        P("| 方式 | ミックス | 条件 | " + " | ".join(f"θ={t}" for t in THETAS) + " |")
        P("|---|---|---|" + "---|" * len(THETAS))
        for (me, mo, co), (truth, recs) in allres.items():
            cells = []
            for th in THETAS:
                ev = evaluate(truth, recs, th, persist)
                sm = summarize(ev["segs"])
                cells.append(f"{ev['false_events']} / {fmt(sm['lock_med'])} / {sm['unlocked']}")
            P(f"| {me} | {mo} | {cond_label(co)} | " + " | ".join(cells) + " |")

    # 処理時間
    P("\n## 処理時間(run_match.py の実測。並列実行中の値なので目安)\n")
    P("| 方式 | ミックス | 条件 | 仮説の数 | 実時間比 | ピーク抽出 s | 照合データ引き s | 解析 s |")
    P("|---|---|---|---|---|---|---|---|")
    for me in args.methods:
        for mo in args.modes:
            for co in conds:
                mp = W / "results" / f"{mo}__{co}__{me}.meta.json"
                if mp.exists():
                    m = json.loads(mp.read_text())
                    tm = m["timing"]
                    P(f"| {me} | {mo} | {cond_label(co)} | {m['n_hyps']} | {m['realtime_factor'] * 100:.1f}% | "
                      f"{tm['extract']:.1f} | {tm['lookup']:.1f} | {tm['analyze']:.1f} |")
    text = "\n".join(lines)
    print(text)
    (W / args.out).write_text(text + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
