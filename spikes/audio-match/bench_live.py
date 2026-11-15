"""照合データの曲数を人工的に増やしたときの、塊 1 つあたりの処理時間を測る(005)。

使い方:
  python bench_live.py <作業フォルダ> <テスト音声.wav> [--songs 0 20 50] [--methods A] [--limit 120]

曲数の増やし方(人工的): 手元の照合データの曲を複製し、複製ごとに原曲側の時刻を数秒ずらして別の曲として足す。
同じハッシュが複製の数だけ当たるので、引く量・数える量は実際に曲が増えたときと同じかそれより多い(厳しめ)。
--songs の 0 は手元の曲数そのまま。塊は live_match.py と同じ 0.5 秒、待たずに続けて渡す。
"""
from __future__ import annotations

import argparse
import time
from pathlib import Path

import numpy as np

import common as C
from matcher import StreamingMatcher


def enlarge(lib: C.Library, n_target: int) -> C.Library:
    n0 = len(lib.songs)
    if n_target <= n0:
        return lib
    hs, ss, ts, songs = [lib.hashes], [lib.song], [lib.t], list(lib.songs)
    rng = np.random.default_rng(0)
    k = n0
    while k < n_target:
        src = k % n0
        m = lib.song == src
        shift = int(rng.integers(200, 2000))  # 1.6〜16 秒ずらす
        hs.append(lib.hashes[m])
        ss.append(np.full(int(m.sum()), k, np.int32))
        ts.append((lib.t[m] + shift).astype(np.int32))
        songs.append(dict(lib.songs[src], id=k, name=f"{lib.songs[src]['name']}#dup{k}"))
        k += 1
    h = np.concatenate(hs)
    o = np.argsort(h, kind="stable")
    return C.Library(h[o], np.concatenate(ss)[o], np.concatenate(ts)[o], songs, lib.bucket_cap)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("work", type=Path)
    ap.add_argument("wav", type=Path)
    ap.add_argument("--songs", type=int, nargs="*", default=[0, 20, 50])
    ap.add_argument("--methods", nargs="*", default=["A"])
    ap.add_argument("--limit", type=float, default=120.0)
    ap.add_argument("--chunk", type=float, default=0.5)
    args = ap.parse_args()

    base = C.load_library(args.work)
    x, sr = C.read_wav(args.wav)
    x16 = C.to_match_sr(x, sr)[: int(args.limit * C.SR)]
    n = int(round(args.chunk * C.SR))
    print(f"手元の照合データ {len(base.songs)} 曲。音声 {len(x16) / C.SR:.0f} 秒、塊 {args.chunk} 秒")
    print("| 曲数 | 方式 | ハッシュ件数 | 平均 ms | 95% ms | 最大 ms | 塊に対する平均 % | 最大 % | 比(平均, 手元の曲数=1) |")
    print("|---|---|---|---|---|---|---|---|---|")
    ref: dict[str, float] = {}
    for ns in args.songs:
        lib = enlarge(base, ns)
        for me in args.methods:
            m = StreamingMatcher(lib, me)
            ts = []
            for i in range(0, len(x16), n):
                t0 = time.perf_counter()
                m.push(x16[i:i + n])
                ts.append(time.perf_counter() - t0)
            a = np.array(ts[4:]) * 1000  # 立ち上がりの数塊は除く
            ref.setdefault(me, a.mean())
            print(f"| {len(lib.songs)} | {me} | {len(lib.hashes)} | {a.mean():.1f} | {np.percentile(a, 95):.1f} | "
                  f"{a.max():.1f} | {a.mean() / (args.chunk * 10):.1f} | {a.max() / (args.chunk * 10):.1f} | "
                  f"{a.mean() / ref[me]:.2f} |", flush=True)


if __name__ == "__main__":
    main()
