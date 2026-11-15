"""照合データの作成。

使い方:
  python build_library.py <素材フォルダ> <作業フォルダ> [--exclude 文字列 ...]

<素材フォルダ> の下(再帰)にある動画ファイル(MV)の音声トラックを ffmpeg で取り出し、
曲ごとの照合データを <作業フォルダ>/library/ に保存する。
--exclude に指定した文字列をファイル名に含む MV は照合データに入れない
(ライブラリ外の曲として make_testmix.py で使うため)。

素材フォルダには書き込まない。songs.json の path には MV の絶対パスを入れる(live_match.py が出力の file に使う)。
読めない動画・音声のない動画は飛ばして続ける(005)。
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np

import common as C

for _s in (sys.stdout, sys.stderr):  # Windows のコンソール(cp932)で韓国語などの曲名を出しても落ちないように
    try:
        _s.reconfigure(errors="backslashreplace")
    except Exception:
        pass


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("material", type=Path)
    ap.add_argument("work", type=Path)
    ap.add_argument("--exclude", nargs="*", default=[], help="照合データから外す MV(ファイル名の一部)")
    ap.add_argument("--no-audio", action="store_true", help="確認用の library/audio/*.wav を書かない")
    args = ap.parse_args()
    args.material = args.material.absolute()

    videos = C.list_media(args.material, C.VIDEO_EXT)
    if not videos:
        raise SystemExit(f"動画ファイルが見つかりません: {args.material}")
    lib_dir = args.work / "library"
    (lib_dir / "audio").mkdir(parents=True, exist_ok=True)

    songs, entries, excluded = [], [], []
    t_all = time.perf_counter()
    for v in videos:
        if any(e in v.name for e in args.exclude):
            excluded.append({"name": v.stem, "path": str(v)})
            print(f"[外す] {v.name}")
            continue
        t0 = time.perf_counter()
        try:
            x = C.load_audio(v, C.SR)
        except Exception as e:
            print(f"[飛ばす] {v.name}: 音声を取り出せない({type(e).__name__})")
            continue
        if len(x) < C.SR * 5:
            print(f"[飛ばす] {v.name}: 音声がない、または 5 秒未満")
            continue
        t1 = time.perf_counter()
        h, t, n_peaks = C.build_song_hashes(x)
        t2 = time.perf_counter()
        sid = len(songs)
        wav = lib_dir / "audio" / f"{sid:03d}.wav"
        if not args.no_audio:
            C.save_wav(wav, x, C.SR)  # 確認用(作業フォルダ内。リポジトリには入れない)
        dur = len(x) / C.SR
        songs.append({"id": sid, "name": v.stem, "path": str(v), "duration": dur,
                      "n_peaks": int(n_peaks), "n_hashes": int(len(h))})
        entries.append((h, t))
        print(f"[{sid}] {v.name}: {dur:.1f}s ピーク {n_peaks / dur:.0f}/s ハッシュ {len(h) / dur:.0f}/s "
              f"(取り出し {t1 - t0:.1f}s, 解析 {t2 - t1:.1f}s)")
    C.save_library(args.work, entries, songs)
    (lib_dir / "excluded.json").write_text(json.dumps(excluded, ensure_ascii=False, indent=1), encoding="utf-8")
    tot = sum(len(e[0]) for e in entries)
    size = (lib_dir / "fingerprints.npz").stat().st_size
    print(f"曲 {len(songs)}、ハッシュ {tot} 件、照合データ {size / 1e6:.1f} MB、"
          f"所要 {time.perf_counter() - t_all:.1f}s")
    h = np.load(lib_dir / "fingerprints.npz")["hashes"]
    _, c = np.unique(h, return_counts=True)
    print(f"ハッシュの種類 {len(c)}、1 種類あたり 平均 {c.mean():.2f} / 最大 {c.max()} 件")


if __name__ == "__main__":
    main()
