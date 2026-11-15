"""模擬録音を作る(道具の動作確認用。マイク入力の結果ではない)。

使い方:
  python make_sim_recording.py <作業フォルダ> <模擬録音.wav> --mode A [--delay 0.2345] [--clock-ppm 100]
                               [--sr-in 48000] [--snr-db 20] [--room] [--gain-db -12] [--drop-at 200 --drop-ms 10]
                               [--limit 20] [--polarity -1]

play_record.py が鳴らすのと同じ音(mic_signal.build_playback)を作り、既知の
「遅れ」「時計の速さの違い」「部屋の響き(合成)」「雑音」「途中のサンプルの取りこぼし」を加えて、
play_record.py と同じ形式の WAV と .json を書く。.json の sim_truth に加えた値を残すので、
align_recording.py が取り戻した値と突き合わせられる。

時計の速さの違いは、録音の時刻 = 始点 + r × 再生の時刻 で r = 1 + ppm/1e6 として入れる
(r は有理数で近似するので、実際に入れた値を sim_truth.clock_ratio に書く)。
"""
from __future__ import annotations

import argparse
import hashlib
import json
from fractions import Fraction
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import butter, lfilter, oaconvolve, resample_poly, sosfilt

import mic_signal as MS


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def room_ir(sr: int, rng: np.random.Generator, rt60: float = 0.5, drr_db: float = 0.0) -> np.ndarray:
    """直接音(時刻 0)+ 3 ms 後から指数減衰する拡散音。直接音と残響のエネルギー比を drr_db にする。"""
    n = int(rt60 * 1.2 * sr)
    t = np.arange(n) / sr
    tail = rng.standard_normal(n) * np.exp(-6.91 * t / rt60)
    tail[: int(0.003 * sr)] = 0
    tail *= np.sqrt(10 ** (-drr_db / 10) / np.sum(tail ** 2))
    tail[0] += 1.0
    return tail


def pink(n: int, sr: int, rng: np.random.Generator) -> np.ndarray:
    # Paul Kellet の近似フィルター
    b = [0.049922035, -0.095993537, 0.050612699, -0.004408786]
    a = [1, -2.494956002, 2.017265875, -0.522189400]
    v = lfilter(b, a, rng.standard_normal(n))
    v = sosfilt(butter(4, 40.0 / (sr / 2), "highpass", output="sos"), v)  # 極低域のうねりを除く
    return v / np.std(v)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("work", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--mode", required=True, choices=["A", "B", "C"])
    ap.add_argument("--delay", type=float, default=0.2345, help="再生から録音までの遅れ [s](ソフトから見た値)")
    ap.add_argument("--clock-ppm", type=float, default=100.0, help="録音側の時計の速さの違い [ppm](100 = +0.01%)")
    ap.add_argument("--sr-in", type=int, default=48000)
    ap.add_argument("--channels", type=int, default=2)
    ap.add_argument("--preroll", type=float, default=2.0)
    ap.add_argument("--postroll", type=float, default=2.0)
    ap.add_argument("--snr-db", type=float, default=20.0, help="音楽(テスト音声の区間の RMS)と雑音(ピンク)の比")
    ap.add_argument("--room", action="store_true", help="合成した部屋の響き(RT60 0.5 s、直接音:残響 = 0 dB)をかける")
    ap.add_argument("--gain-db", type=float, default=-12.0, help="録音の音量")
    ap.add_argument("--polarity", type=int, default=1, choices=[1, -1])
    ap.add_argument("--drop-at", type=float, help="この秒(録音の時刻)で入力のサンプルを取りこぼす")
    ap.add_argument("--drop-ms", type=float, default=10.0)
    ap.add_argument("--limit", type=float)
    ap.add_argument("--seed", type=int, default=1)
    args = ap.parse_args()

    rng = np.random.default_rng(args.seed)
    test_wav = args.work / "mixes" / args.mode / "clean.wav"
    x, sr_out = sf.read(str(test_wav), dtype="float32", always_2d=True)
    play, layout = MS.build_playback(x, sr_out, limit=args.limit)
    p = play.mean(axis=1).astype(np.float64)

    # 録音のサンプル m ↔ 再生の時刻: m = (k + n_play) × (r × sr_in / sr_out)、k は再生の頭の前に置く無音
    fr = Fraction(args.sr_in * (1 + args.clock_ppm / 1e6) / sr_out).limit_denominator(20000)
    up, down = fr.numerator, fr.denominator
    r = (up / down) * sr_out / args.sr_in
    k = int(round((args.preroll + args.delay) * sr_out / r))
    z = np.concatenate([np.zeros(k), p, np.zeros(int(args.postroll * sr_out))])
    if args.room:
        z = oaconvolve(z, room_ir(sr_out, rng))[: len(z)]
    y = resample_poly(z, up, down) * args.polarity
    # 真の値: 合図(前)の頭が録音に現れる位置
    m_marker = (k + layout["start_marker"]) * up / down
    f_ref = int(round(args.preroll * args.sr_in))  # 出力を始めた時点で入力が受け取っていたフレーム数
    true_delay = (m_marker - f_ref) / args.sr_in - layout["start_marker"] / sr_out

    seg = y[int(round((k + layout["test_start"]) * up / down)):int(round((k + layout["test_start"] + layout["test_len"]) * up / down))]
    g = 10 ** (args.gain_db / 20) / (np.sqrt(np.mean(seg ** 2)) + 1e-12) * 0.1  # 音楽の RMS を -20 dBFS + gain に
    music_rms = float(np.sqrt(np.mean(seg ** 2)) * g)  # seg は y の一部(view)なので、y を変える前に測る
    y *= g
    chans = []
    for c in range(args.channels):
        nz = pink(len(y), args.sr_in, rng) * music_rms * 10 ** (-args.snr_db / 20)
        chans.append(y + nz)
    rec = np.stack(chans, axis=1)
    drop = None
    if args.drop_at is not None:
        a = int(args.drop_at * args.sr_in)
        nd = int(round(args.drop_ms / 1000 * args.sr_in))
        rec = np.concatenate([rec[:a], rec[a + nd:]])
        drop = {"at_sec": args.drop_at, "samples": nd, "ms": nd / args.sr_in * 1000}
    rec = np.clip(rec, -1.0, 1.0)

    args.out.parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(args.out), rec.astype(np.float32), args.sr_in, subtype="PCM_24")
    peak = float(np.abs(rec).max())
    meta = {
        "tool": "make_sim_recording.py", "simulated": True,
        "sim_truth": {"latency_sw_ms": true_delay * 1000, "clock_ratio": r, "clock_diff_pct": (r - 1) * 100,
                      "clock_ppm": (r - 1) * 1e6, "snr_db": args.snr_db, "room": args.room,
                      "gain_db": args.gain_db, "polarity": args.polarity, "drop": drop, "seed": args.seed},
        "test_wav": str(test_wav), "test_wav_sha256": sha256(test_wav), "test_wav_sr": sr_out,
        "test_wav_sec": len(x) / sr_out, "rec_wav": str(args.out),
        "note": f"模擬: 遅れ {true_delay * 1000:.3f} ms, 時計 {(r - 1) * 1e6:+.2f} ppm, SNR {args.snr_db:g} dB"
                + (", 響き" if args.room else "") + (f", 取りこぼし {drop['ms']:.1f} ms @ {args.drop_at:g} s" if drop else ""),
        "layout": layout, "hostapi": "simulated",
        "input_device": {"name": "simulated"}, "output_device": {"name": "simulated"},
        "sr_in": args.sr_in, "channels_in": args.channels, "sr_out_stream": sr_out,
        "preroll": args.preroll, "postroll": args.postroll,
        "out_start": {"in_frames": f_ref}, "out_first_callback": {"in_frames_at_first_out_cb": f_ref},
        "in_first_callback": {}, "in_status_count": 0, "out_status_count": 0,
        "rec_peak": peak, "rec_peak_dbfs": float(20 * np.log10(peak + 1e-12)),
        "rec_clip_samples": int((np.abs(rec) >= 0.999).sum()),
    }
    args.out.with_suffix(".json").write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"書いた: {args.out}({len(rec) / args.sr_in:.1f} 秒, {args.sr_in} Hz)")
    print(f"真の値: 遅れ {true_delay * 1000:.4f} ms、時計の比 r = {r:.9f}({(r - 1) * 1e6:+.3f} ppm = {(r - 1) * 100:+.6f} %)"
          + (f"、取りこぼし {drop['samples']} サンプル @ {args.drop_at:g} s" if drop else ""))


if __name__ == "__main__":
    main()
