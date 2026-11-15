"""動作確認用の代用素材(合成音)を作る。著作物を含まない。

使い方:
  python make_dummy_material.py <出力フォルダ> [--songs 6] [--seed 1]

<出力フォルダ>/MV/song_XX.mp4(黒画面+合成した曲)と <出力フォルダ>/Music/song_XX.flac(同じ曲、頭に無音 1.5 秒を足した版)を作る。
曲はコード進行・ベース・メロディ・ドラムを乱数で作る。セクション(A/B/サビ)は小節単位で繰り返す。
合成音は実際の楽曲より照合が易しい面(音色が単純でピークがはっきり出る)と難しい面(厳密な繰り返しが多い)
があるので、ここでの数値から方式の優劣を結論しないこと。出力フォルダはリポジトリの外に置く。
"""
from __future__ import annotations

import argparse
import subprocess
from pathlib import Path

import numpy as np
from scipy.signal import butter, sosfilt

import common as C

SR = 44100


def note_hz(m):
    return 440.0 * 2 ** ((m - 69) / 12)


def tone(f, dur, kind, rng):
    n = int(dur * SR)
    t = np.arange(n) / SR
    if kind == "saw":
        ph = (f * t) % 1
        y = 2 * ph - 1
    elif kind == "square":
        y = np.sign(np.sin(2 * np.pi * f * t)) * 0.6
    else:
        y = sum(np.sin(2 * np.pi * f * k * t * (1 + 0.002 * rng.standard_normal())) / k for k in (1, 2, 3))
    env = np.minimum(1, t / 0.01) * np.exp(-t * rng.uniform(1.5, 4))
    return (y * env).astype(np.float32)


def drum(kind, rng):
    n = int(0.3 * SR)
    t = np.arange(n) / SR
    if kind == "kick":
        return (np.sin(2 * np.pi * (50 + 120 * np.exp(-t * 30)) * t) * np.exp(-t * 12)).astype(np.float32)
    noise = rng.standard_normal(n)
    if kind == "snare":
        sos = butter(2, [1000 / (SR / 2), 6000 / (SR / 2)], btype="band", output="sos")
        return (sosfilt(sos, noise) * np.exp(-t * 18) * 2 + np.sin(2 * np.pi * 190 * t) * np.exp(-t * 25)).astype(np.float32)
    sos = butter(2, 7000 / (SR / 2), btype="high", output="sos")
    return (sosfilt(sos, noise) * np.exp(-t * 60)).astype(np.float32)


def make_song(rng, dur_target=170.0):
    bpm = rng.uniform(100, 140)
    beat = 60 / bpm
    bar = 4 * beat
    key = int(rng.integers(55, 67))
    scale = np.array([0, 2, 4, 5, 7, 9, 11])
    sections = {}
    for name in "ABS":
        prog = rng.choice([0, 3, 4, 5, 1, 2], size=4)
        mel = rng.integers(0, 10, size=(4, 8))
        sections[name] = (prog, mel)
    form = list("AABSABSS") * 3
    leads = [rng.choice(["saw", "square", "sine"]) for _ in range(2)]
    out = np.zeros(int((len(form) * 4 * bar + 4) * SR), np.float32)
    t = 0.0
    for si, name in enumerate(form):
        prog, mel = sections[name]
        for b in range(4):
            root = key + scale[prog[b] % 7]
            # パッドとベース
            for iv in (0, 4, 7):
                y = tone(note_hz(root + iv - 12 + (12 if name == "S" else 0) * 0), bar, "sine", rng) * 0.15
                out[int(t * SR):int(t * SR) + len(y)] += y
            for k in range(8):
                y = tone(note_hz(root - 24), beat / 2, "saw", rng) * 0.25
                a = int((t + k * beat / 2) * SR)
                out[a:a + len(y)] += y
            # メロディ(ときどき変化させる)
            for k in range(8):
                deg = int(mel[b, k] + (rng.integers(-1, 2) if rng.uniform() < 0.15 else 0))
                m = key + 12 + scale[deg % 7] + 12 * (deg // 7)
                if rng.uniform() < 0.85:
                    y = tone(note_hz(m), beat / 2 * 0.95, leads[si % 2], rng) * 0.2 * rng.uniform(0.7, 1.0)
                    a = int((t + k * beat / 2) * SR)
                    out[a:a + len(y)] += y
            # ドラム
            for k in range(4):
                for kind, cond in (("kick", True), ("snare", k % 2 == 1), ("hat", True)):
                    if cond:
                        y = drum(kind, rng) * (0.5 if kind != "hat" else 0.15)
                        a = int((t + k * beat) * SR)
                        out[a:a + len(y)] += y
                y = drum("hat", rng) * 0.1
                a = int((t + k * beat + beat / 2) * SR)
                out[a:a + len(y)] += y
            t += bar
            if t > dur_target:
                break
        if t > dur_target:
            break
    out = out[: int((t + 1) * SR)]
    return out / (np.abs(out).max() + 1e-9) * 0.8


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=Path)
    ap.add_argument("--songs", type=int, default=6)
    ap.add_argument("--seed", type=int, default=1)
    args = ap.parse_args()
    (args.out / "MV").mkdir(parents=True, exist_ok=True)
    (args.out / "Music").mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(args.seed)
    ff = C.ffmpeg_exe()
    for i in range(args.songs):
        y = make_song(rng, rng.uniform(140, 190))
        wav = args.out / f"tmp_{i:02d}.wav"
        C.save_wav(wav, y, SR)
        mv = args.out / "MV" / f"song_{i:02d}.mp4"
        subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=black:s=160x90:r=10", "-i", str(wav),
                        "-shortest", "-c:v", "libx264", "-c:a", "aac", "-b:a", "128k", str(mv)], check=True)
        pad = np.concatenate([np.zeros(int(1.5 * SR), np.float32), y])
        C.save_wav(wav, pad, SR)
        subprocess.run([ff, "-v", "error", "-y", "-i", str(wav), str(args.out / "Music" / f"song_{i:02d}.flac")], check=True)
        wav.unlink()
        print(f"song_{i:02d}: {len(y) / SR:.1f}s")


if __name__ == "__main__":
    main()
