"""ストリーミング照合の実行。

使い方:
  python run_match.py <作業フォルダ> [--methods A AB ABC] [--modes A B C]
                      [--conds clean reverb_noise bass_dist] [--chunk 0.5] [-j 並列数]

各テスト音声を先頭から chunk 秒ずつ照合器に渡し、各時点の推定(上位の候補)を
<作業フォルダ>/results/<モード>__<条件>__<方式>.jsonl に書く。照合器は渡された音だけを使う。
"""
from __future__ import annotations

import argparse
import json
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import common as C
from matcher import StreamingMatcher


def run_one(work: str, mode: str, cond: str, method: str, chunk: float) -> str:
    work = Path(work)
    lib = C.load_library(work)
    x, sr = C.read_wav(work / "mixes" / mode / f"{cond}.wav")
    # 44.1 kHz → 16 kHz(FIR の遅れは数 ms。AD 変換器のアンチエイリアスに相当)
    x16 = C.to_match_sr(x, sr)
    m = StreamingMatcher(lib, method)
    n = int(round(chunk * C.SR))
    out = work / "results" / f"{mode}__{cond}__{method}.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    t0 = time.perf_counter()
    with out.open("w", encoding="utf-8") as f:
        for i in range(0, len(x16), n):
            est = m.push(x16[i:i + n])
            t = (i + len(x16[i:i + n])) / C.SR
            rec = {"t": round(t, 3), "cands": [
                {"song": e.song, "pos": round(e.pos, 4), "speed": round(e.speed, 6), "conf": round(e.conf, 2),
                 "hyp": e.hyp, "hyp_kind": m.hyps[e.hyp][2]} for e in est[:3]]}
            f.write(json.dumps(rec) + "\n")
    el = time.perf_counter() - t0
    dur = len(x16) / C.SR
    meta = {"mode": mode, "cond": cond, "method": method, "chunk": chunk, "n_hyps": len(m.hyps),
            "audio_sec": dur, "wall_sec": el, "realtime_factor": el / dur, "timing": m.timing}
    (work / "results" / f"{mode}__{cond}__{method}.meta.json").write_text(json.dumps(meta, indent=1))
    return f"{mode}/{cond}/{method}: {dur:.0f}s の音声を {el:.1f}s で処理(実時間の {el / dur * 100:.1f}%)"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("work", type=Path)
    ap.add_argument("--methods", nargs="*", default=["A", "AB", "ABC"])
    ap.add_argument("--modes", nargs="*", default=["A", "B", "C"])
    ap.add_argument("--conds", nargs="*", default=["clean", "reverb_noise", "bass_dist"])
    ap.add_argument("--chunk", type=float, default=0.5)
    ap.add_argument("-j", type=int, default=4)
    args = ap.parse_args()
    jobs = [(str(args.work), mo, co, me, args.chunk) for mo in args.modes for co in args.conds for me in args.methods
            if (args.work / "mixes" / mo / f"{co}.wav").exists()]
    if args.j <= 1:
        for j in jobs:
            print(run_one(*j), flush=True)
    else:
        with ProcessPoolExecutor(args.j) as ex:
            for r in ex.map(run_one, *zip(*jobs)):
                print(r, flush=True)


if __name__ == "__main__":
    main()
