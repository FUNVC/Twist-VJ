"""再解析の試作と測定。

使い方:
  python reanalyze.py <作業フォルダ> [--modes A B C] [--conds ...] [--windows 3 5 8]

曲と大まかな位置がわかっている前提(ロック済み)で、直近 W 秒の入力だけを使い、
その曲の現在位置付近(事前推定 ±1.5 秒)だけを照合し直す。
事前推定は正解に誤差を足して作る: 位置 ±0.5 秒、速度 ±0.2%(一様乱数)。音の高さのずれは正解を与える。
測るもの: 成功率、位置と速度の誤差、1 回の所要時間(ピーク抽出を含む)。
結果は <作業フォルダ>/reanalysis.md に書く。
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np

import common as C
from matcher import SongIndex, reanalyze

COND_JA = {"clean": "きれい", "reverb_noise": "残響+雑音", "bass_dist": "低音歪み"}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("work", type=Path)
    ap.add_argument("--modes", nargs="*", default=["A", "B", "C"])
    ap.add_argument("--conds", nargs="*", default=["clean", "reverb_noise", "bass_dist"])
    ap.add_argument("--windows", nargs="*", type=float, default=[3, 5, 8])
    ap.add_argument("--pos-err", type=float, default=0.5)
    ap.add_argument("--speed-err", type=float, default=0.002)
    ap.add_argument("--seed", type=int, default=7)
    args = ap.parse_args()
    W = args.work
    lib = C.load_library(W)
    idx = {s["id"]: SongIndex(lib, s["id"]) for s in lib.songs}
    rng = np.random.default_rng(args.seed)
    rows = []
    variants = [(w, True) for w in args.windows] + [(5.0, False)]
    for mo in args.modes:
        truth = json.loads((W / "mixes" / mo / "truth.json").read_text(encoding="utf-8"))
        for co in args.conds:
            x, sr = C.read_wav(W / "mixes" / mo / f"{co}.wav")
            x16 = C.to_match_sr(x, sr)
            res = {v: [] for v in variants}
            for g in truth["segments"]:
                if not g["in_library"]:
                    continue
                t = g["fade_in_end"] + 8
                while t <= g["fade_out_start"]:
                    tp = g["src_start"] + g["speed"] * (t - g["start"])
                    pe = rng.uniform(-args.pos_err, args.pos_err)
                    se = rng.uniform(-args.speed_err, args.speed_err)
                    shift = g["semis"] * C.BPO / 12
                    for (win, refit) in variants:
                        a = int(round((t - win) * C.SR))
                        b = int(round(t * C.SR))
                        r = reanalyze(x16[a:b], t, idx[g["song_id"]], tp + pe, g["speed"] * (1 + se), shift,
                                      refit_speed=refit)
                        r.update(kind=g["kind"], perr=abs(r["pos"] - tp) if r["ok"] else None,
                                 serr=abs(r["speed"] - g["speed"]) / g["speed"] if r["ok"] else None)
                        res[(win, refit)].append(r)
                    t += 10
            for (win, refit), rs in res.items():
                for kind in sorted({r["kind"] for r in rs}):
                    k = [r for r in rs if r["kind"] == kind]
                    ok = [r for r in k if r["ok"]]
                    pe = np.array([r["perr"] for r in ok]) * 1000
                    se = np.array([r["serr"] for r in ok]) * 100
                    tm = np.array([r["sec"] for r in k]) * 1000

                    def q(a, p):
                        return float(np.percentile(a, p)) if len(a) else float("nan")

                    rows.append({"mode": mo, "cond": co, "kind": kind, "win": win, "refit": refit, "n": len(k),
                                 "ok": len(ok), "big": int(np.sum(pe > 100)),
                                 "pe50": q(pe, 50), "pe95": q(pe, 95), "se50": q(se, 50), "se95": q(se, 95),
                                 "t50": q(tm, 50), "t95": q(tm, 95)})
            print(f"{mo}/{co} 済み", flush=True)
    L = ["# 再解析の測定\n",
         f"事前推定の誤差: 位置 ±{args.pos_err} 秒、速度 ±{args.speed_err * 100:.1f}%(一様)。探索範囲 ±1.5 秒。\n",
         "| ミックス | 区間の種類 | 条件 | 窓 秒 | 速度も求め直す | 回数 | 成功 | 誤差>100ms | 位置誤差 中央値 ms | 位置誤差 95% ms | "
         "速度誤差 中央値 % | 速度誤差 95% % | 所要 中央値 ms | 所要 95% ms |",
         "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    f = lambda v, s="{:.1f}": "-" if np.isnan(v) else s.format(v)  # noqa: E731
    for r in rows:
        L.append(f"| {r['mode']} | {r['kind']} | {COND_JA[r['cond']]} | {r['win']:g} | {'はい' if r['refit'] else 'いいえ'} | "
                 f"{r['n']} | {r['ok']} | {r['big']} | {f(r['pe50'])} | {f(r['pe95'])} | {f(r['se50'], '{:.3f}')} | "
                 f"{f(r['se95'], '{:.3f}')} | {f(r['t50'])} | {f(r['t95'])} |")
    text = "\n".join(L)
    print(text)
    (W / "reanalysis.md").write_text(text + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
