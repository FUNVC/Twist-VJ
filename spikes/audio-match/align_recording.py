"""録音の時刻を正解(テスト音声)の時刻に直す(WSL で動かす)。

使い方:
  python align_recording.py <作業フォルダ> <録音.wav> --mode A --name <条件名> [--channel 0|1|mean] [--force]

- 録音と同じ名前の .json(play_record.py が書く)から、鳴らした音の並び(合図の位置)を読む。
- 録音の中の合図(前・後、それぞれチャープ 3 つ)を相関で探し、
  「録音の時刻 = 始点 + 時計の比 r × 再生の時刻」を決める。r は前後の合図の間隔から出す。
- 直した録音を <作業フォルダ>/mixes/<モード>/<条件名>.wav に書く(t=0 がテスト音声の頭。
  サンプリング周波数は録音のまま)。run_match.py --conds <条件名> でそのまま照合できる。
- 直した後に残るずれを、テスト音声との窓ごとの相互相関(GCC-PHAT、4 秒窓・10 秒おき)で測る。
- 結果を <作業フォルダ>/mic/<モード>__<条件名>.align.json に書き、
  全録音の一覧を <作業フォルダ>/mic/alignment.md に書き直す。
- --limit で一部だけ鳴らした録音(音量の確認用)は、数値だけ出して WAV は書かない。

数の定義
- 時計の比 r: 録音の時計で測った前後の合図の間隔 ÷ 再生の時計で測った間隔(どちらも公称のサンプリング周波数で秒に直す)。
  時計の速さの違い[%] = (r − 1) × 100。正なら録音側の時計が再生側より速い(録音が長く伸びる)。
- 遅れ(ソフト): 出力に最初の音を渡した時点で入力が受け取っていたフレーム数を基準に、
  鳴らした合図が録音に現れるまでの時間。= 出力の遅れ + スピーカー→マイクの空気中の伝搬 + 入力の遅れ。
  コールバック 1 回分(数 ms〜数十 ms)のばらつきを含む。
- 遅れ(時刻印): PortAudio が報告する DAC/ADC の時刻から計算した到達予定と、実際の位置との差。
  = 空気中の伝搬 + ドライバーの報告の誤り。ドライバーが 0 を返すときは出さない。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import fftconvolve, hilbert

import common as C
import mic_signal as MS

RESERVED = {"clean", "reverb_noise", "bass_dist"}  # 001 の条件名。上書きしない
RESID_WIN = 4.0    # 残差を測る窓 [s]
RESID_HOP = 10.0   # 窓の間隔 [s]
RESID_MAXLAG = 0.05  # 残差の探索範囲 [s]
RESID_PSR = 12.0   # 窓を「信頼できる」とみなす、相関の山の高さ ÷ 相関の絶対値の中央値


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def parabolic(y: np.ndarray, i: int) -> float:
    if 0 < i < len(y) - 1:
        a, b, c = y[i - 1], y[i], y[i + 1]
        d = a - 2 * b + c
        if d != 0:
            return i + 0.5 * (a - c) / d
    return float(i)


def find_block(x: np.ndarray, sr: float, lo: int, hi: int, scale: float = 1.0) -> dict:
    """x[lo:hi] の中で合図 1 組(チャープ 3 つ)を探す。各チャープの位置(録音のサンプル番号、実数)を返す。

    scale は時計の比 r。録音の中のチャープは r 倍に伸びているので、型も r 倍に伸ばして相関を取る
    (伸びを無視すると、チャープの性質で山の位置が 0.04 ms ほど偏る。模擬録音で確かめた)。
    """
    lo, hi = max(0, lo), min(len(x), hi)
    sr = sr * scale
    blk = MS.marker_block(sr)
    seg = x[lo:hi]
    if len(seg) < len(blk) + 1:
        raise SystemExit("合図を探す範囲が録音の外にはみ出している(録音が短すぎる?)")
    c = fftconvolve(seg, blk[::-1], mode="valid")
    env = np.abs(hilbert(c))
    k0 = int(np.argmax(env))
    guard = int(0.3 * sr)
    rest = np.concatenate([env[:max(0, k0 - guard)], env[k0 + guard:]])
    second = float(rest.max()) if len(rest) else 0.0
    uniq = float(env[k0] / (second + 1e-12))
    prom = float(env[k0] / (np.median(env) + 1e-12))
    ch = MS.chirp(sr)
    W = int(0.01 * sr)
    pos = []
    for off in MS.MARKER["offsets"]:
        e = lo + k0 + int(round(off * sr))
        a, b = e - W, e + W + len(ch)
        a2, b2 = max(0, a), min(len(x), b)
        cc = np.abs(fftconvolve(x[a2:b2], ch[::-1], mode="valid"))
        j = int(np.argmax(cc))
        pos.append(a2 + parabolic(cc, j))
    return {"chirps": pos, "coarse": lo + k0, "uniqueness": uniq, "prominence": prom}


def gcc_phat_lag(a: np.ndarray, b: np.ndarray, sr: int, maxlag: float, band=(200.0, 6000.0)) -> tuple[float, float]:
    """a が b より何秒遅れているか(正 = a が遅い)と、山の鋭さ。"""
    n = 1 << int(np.ceil(np.log2(len(a) + len(b))))
    A, B = np.fft.rfft(a, n), np.fft.rfft(b, n)
    R = A * np.conj(B)
    R /= np.abs(R) + 1e-12
    f = np.fft.rfftfreq(n, 1 / sr)
    R[(f < band[0]) | (f > band[1])] = 0
    cc = np.fft.irfft(R, n)
    L = int(maxlag * sr)
    cc = np.abs(np.concatenate([cc[-L:], cc[:L + 1]]))  # 絶対値: マイクの経路で極性が反転していても同じ山を拾う
    j = int(np.argmax(cc))
    psr = float(cc[j] / (np.median(np.abs(cc)) + 1e-12))
    return (parabolic(cc, j) - L) / sr, psr


_FR_HALF = 16      # 補間の片側のタップ数
_FR_PHASES = 4096  # 小数部の刻み(1/4096 サンプル)
_FR_TABLE = None


def _fr_table() -> np.ndarray:
    """カイザー窓つき sinc の表。行 = 小数部 f(0..1)、列 = タップ k(-15..16)。"""
    global _FR_TABLE
    if _FR_TABLE is None:
        fc, beta = 0.45, 8.6  # 通過域はサンプリング周波数の 0.45 倍まで(48 kHz なら 21.6 kHz)
        k = np.arange(-_FR_HALF + 1, _FR_HALF + 1)
        f = np.arange(_FR_PHASES + 1) / _FR_PHASES
        d = f[:, None] - k[None, :]
        w = 2 * fc * np.sinc(2 * fc * d) * np.i0(beta * np.sqrt(np.clip(1 - (d / _FR_HALF) ** 2, 0, None))) / np.i0(beta)
        _FR_TABLE = w / w.sum(axis=1, keepdims=True)
    return _FR_TABLE


def frac_resample(x: np.ndarray, A: float, r: float, N: int, chunk: int = 65536) -> np.ndarray:
    """y[n] = x(A + r n)(n = 0..N-1)を窓つき sinc 補間で求める。A は実数でよい。範囲外は 0。"""
    tab = _fr_table()
    k = np.arange(-_FR_HALF + 1, _FR_HALF + 1)
    y = np.zeros(N)
    xp = np.concatenate([np.zeros(_FR_HALF), x, np.zeros(_FR_HALF + 1)])
    for s in range(0, N, chunk):
        n = np.arange(s, min(N, s + chunk))
        pos = A + r * n
        i = np.floor(pos).astype(np.int64)
        ph = np.rint((pos - i) * _FR_PHASES).astype(np.int64)
        idx = i[:, None] + k[None, :] + _FR_HALF
        ok = (idx >= 0) & (idx < len(xp))
        v = np.where(ok, xp[np.clip(idx, 0, len(xp) - 1)], 0.0)
        y[s:s + len(n)] = np.einsum("ij,ij->i", v, tab[ph])
    return y


def residuals(y: np.ndarray, sr_y: int, ref: np.ndarray, sr_ref: int) -> dict:
    a = C.to_match_sr(y.astype(np.float32), sr_y).astype(np.float64)
    b = C.to_match_sr(ref.astype(np.float32), sr_ref).astype(np.float64)
    sr = C.SR
    n = min(len(a), len(b))
    win, hop = int(RESID_WIN * sr), int(RESID_HOP * sr)
    rows = []
    for s in range(0, n - win, hop):
        wa, wb = a[s:s + win], b[s:s + win]
        if np.sqrt(np.mean(wb ** 2)) < 1e-4:
            continue
        lag, psr = gcc_phat_lag(wa * np.hanning(win), wb * np.hanning(win), sr, RESID_MAXLAG)
        rows.append({"t": (s + win / 2) / sr, "lag_ms": lag * 1000, "psr": psr, "ok": psr >= RESID_PSR})
    ok = [r for r in rows if r["ok"]]
    out = {"windows": len(rows), "reliable": len(ok), "rows": rows}
    if ok:
        lags = np.array([r["lag_ms"] for r in ok])
        ts = np.array([r["t"] for r in ok])
        out |= {"med_ms": float(np.median(lags)), "abs_med_ms": float(np.median(np.abs(lags))),
                "abs_p95_ms": float(np.percentile(np.abs(lags), 95)), "abs_max_ms": float(np.abs(lags).max())}
        if len(ok) >= 3:
            slope = np.polyfit(ts, lags, 1)[0]  # ms / s
            out["slope_ppm"] = float(slope * 1000)
    return out


def rms_db(v: np.ndarray) -> float:
    return float(20 * np.log10(np.sqrt(np.mean(v.astype(np.float64) ** 2)) + 1e-12)) if len(v) else float("nan")


def write_summary(mic_dir: Path) -> Path:
    rows = []
    for p in sorted(mic_dir.glob("*.align.json")):
        rows.append(json.loads(p.read_text(encoding="utf-8")))
    L = ["# 録音の時刻合わせ(align_recording.py が書き直す)\n",
         "模擬 = make_sim_recording.py で作った模擬録音(道具の動作確認用。マイク入力の結果ではない)。\n",
         "| 種類 | 名前 | モード | 入力 | Hz | 鳴らした秒 | 録音の最大 dBFS | クリップ | 部屋の雑音 dBFS | 音楽 RMS dBFS | "
         "遅れ(ソフト) ms | 遅れ(時刻印) ms | 時計の違い % | 合図のばらつき ms | 残差 中央値 / 95% / 最大 ms | 残差の傾き ppm | 信頼できた窓 | 取りこぼし | メモ |",
         "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]

    def f(v, s="{:.1f}"):
        return "-" if v is None or (isinstance(v, float) and np.isnan(v)) else s.format(v)

    for r in rows:
        rs = r.get("residual", {})
        L.append(f"| {'模擬' if r['simulated'] else 'マイク'} | {r['name']} | {r['mode']} | {r['input_device']} | {r['sr_in']} | "
                 f"{r['test_sec']:.0f} | {f(r['rec_peak_dbfs'])} | {r['rec_clip_samples']} | {f(r['noise_floor_dbfs'])} | "
                 f"{f(r['music_rms_dbfs'])} | {f(r['latency_sw_ms'], '{:.2f}')} | {f(r.get('latency_ts_ms'), '{:.2f}')} | "
                 f"{r['clock_diff_pct']:+.5f} | {f(r['marker_spread_ms'], '{:.3f}')} | "
                 f"{f(rs.get('abs_med_ms'), '{:.3f}')} / {f(rs.get('abs_p95_ms'), '{:.3f}')} / {f(rs.get('abs_max_ms'), '{:.3f}')} | "
                 f"{f(rs.get('slope_ppm'), '{:+.2f}')} | {rs.get('reliable', 0)}/{rs.get('windows', 0)} | "
                 f"{r['in_status_count']}/{r['out_status_count']} | {r['note']} |")
    out = mic_dir / "alignment.md"
    out.write_text("\n".join(L) + "\n", encoding="utf-8")
    return out


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("work", type=Path)
    ap.add_argument("rec", type=Path, help="play_record.py の録音(.wav。同じ名前の .json が要る)")
    ap.add_argument("--mode", required=True, choices=["A", "B", "C"])
    ap.add_argument("--name", required=True, help="条件名(英数字・-・_。例 mic_int-lo-near-quiet-fxon)")
    ap.add_argument("--channel", default="0", help="使うチャンネル(0 から)。mean で平均。既定 0")
    ap.add_argument("--force", action="store_true", help="同じ条件名の直した録音があっても上書きする")
    args = ap.parse_args()

    if not re.fullmatch(r"[A-Za-z0-9_\-]+", args.name) or "__" in args.name:
        raise SystemExit("条件名は英数字・-・_ だけ(__ は使えない)")
    if args.name in RESERVED:
        raise SystemExit(f"{args.name} は 001 の条件名。別の名前にしてください")
    W, mode = args.work, args.mode
    meta = json.loads(args.rec.with_suffix(".json").read_text(encoding="utf-8"))
    Ly = meta["layout"]
    sr_out = Ly["sr_play"]
    ref_path = W / "mixes" / mode / "clean.wav"
    ref_sha = sha256(ref_path)
    if ref_sha != meta["test_wav_sha256"]:
        raise SystemExit(f"録音に使ったテスト音声({meta['test_wav']})が {ref_path} と一致しない(モードの取り違え?)")
    full = Ly["limit_sec"] is None
    out_wav = W / "mixes" / mode / f"{args.name}.wav"
    mic_dir = W / "mic"
    out_json = mic_dir / f"{mode}__{args.name}.align.json"
    if full and not args.force and (out_wav.exists() or out_json.exists()):
        raise SystemExit(f"{out_wav} または {out_json} が既にある。--force で上書き")

    xa, sr_in = sf.read(str(args.rec), dtype="float64", always_2d=True)
    if sr_in != meta["sr_in"]:
        raise SystemExit(f"録音の WAV ({sr_in} Hz) と記録 ({meta['sr_in']} Hz) が違う")
    x = xa.mean(axis=1) if args.channel == "mean" else xa[:, int(args.channel)]
    ratio_nom = sr_in / sr_out

    # 1. 合図(前)を探す。範囲は録音の頭から「先に録る秒 + 先頭の無音 + 合図 + 5 秒」
    pre = meta.get("preroll", 2.0)
    hi = int((pre + (Ly["start_marker"] / sr_out) + MS.marker_block_len() + 5.0) * sr_in)
    dist_nom = (Ly["end_marker"] - Ly["start_marker"]) * ratio_nom  # 前後の合図の間隔(録音のサンプル数、時計が同じなら)
    r = 1.0
    for _ in range(2):  # 1 回目は r = 1 の型で r を出し、2 回目は r 倍に伸ばした型で出し直す
        b0 = find_block(x, sr_in, 0, hi, scale=r)
        # 2. 合図(後)を探す。前の合図から公称の間隔だけ進んだ所の ±(0.5% + 1 秒)
        e = b0["coarse"] + dist_nom * r
        tol = 0.005 * dist_nom + sr_in
        b1 = find_block(x, sr_in, int(e - tol), int(e + tol + len(MS.marker_block(sr_in))), scale=r)
        d = np.array(b1["chirps"]) - np.array(b0["chirps"])
        r = float(np.mean(d) / dist_nom)

    offs = np.array(MS.MARKER["offsets"]) * sr_in
    s_each = np.array(b0["chirps"]) - r * offs
    e_each = np.array(b1["chirps"]) - r * offs
    s0 = float(np.mean(s_each))
    spread = float(max(np.ptp(s_each), np.ptp(e_each)) / sr_in * 1000)
    r_each = d / dist_nom

    # 3. 遅れ
    m_marker = s0  # 合図(前)の頭が録音に現れた位置
    ofc = meta.get("out_first_callback") or {}
    ifc = meta.get("in_first_callback") or {}
    f_ref = ofc.get("in_frames_at_first_out_cb", meta["out_start"]["in_frames"])
    lat_sw = (m_marker - f_ref) / sr_in - Ly["start_marker"] / sr_out
    lat_ts = None
    if ofc.get("dac") and ifc.get("adc"):
        adc0 = ifc["adc"] - ifc.get("frames_before", 0) / sr_in
        dac_marker = ofc["dac"] + Ly["start_marker"] / sr_out
        lat_ts = (m_marker / sr_in) - (dac_marker - adc0)

    # 4. 直した録音: y[n] = x(A + r n)、t=0 がテスト音声の頭
    A = s0 + r * (Ly["test_start"] - Ly["start_marker"]) * ratio_nom
    N = int(round(Ly["test_len"] * ratio_nom))
    y = frac_resample(x, A, r, N)
    short = max(0, N - int(np.floor((len(x) - 1 - A) / r)) - 1)  # 録音の外を指した(0 で埋めた)サンプル数

    # 5. 音量
    noise = x[:max(0, int(b0["coarse"] - 0.3 * sr_in))]
    ref, sr_ref = C.read_wav(ref_path)
    ref = ref[: Ly["test_len"]]

    # 6. 残差
    res = residuals(y, sr_in, ref * 10 ** (Ly["gain_db"] / 20), sr_ref)

    info = {
        "name": args.name, "mode": mode, "rec": str(args.rec), "simulated": bool(meta.get("simulated", False)),
        "sim_truth": meta.get("sim_truth"), "note": meta.get("note", ""),
        "input_device": meta["input_device"]["name"], "output_device": meta["output_device"]["name"],
        "hostapi": meta.get("hostapi"), "sr_in": sr_in, "sr_out": sr_out, "channel": args.channel,
        "test_sec": Ly["test_len"] / sr_out, "full": full,
        "clock_ratio": r, "clock_diff_pct": (r - 1) * 100, "clock_ratio_each_chirp": r_each.tolist(),
        "start_marker_in_rec_sec": s0 / sr_in, "marker_spread_ms": spread,
        "marker_uniqueness": [b0["uniqueness"], b1["uniqueness"]],
        "marker_prominence": [b0["prominence"], b1["prominence"]],
        "latency_sw_ms": lat_sw * 1000, "latency_ts_ms": None if lat_ts is None else lat_ts * 1000,
        "input_latency_reported_ms": (meta.get("input_latency_reported") or 0) * 1000,
        "output_latency_reported_ms": (meta.get("output_latency_reported") or 0) * 1000,
        "padded_samples": short,
        "rec_peak_dbfs": meta.get("rec_peak_dbfs", float(20 * np.log10(np.abs(xa).max() + 1e-12))),
        "rec_clip_samples": meta.get("rec_clip_samples", int((np.abs(xa) >= 0.999).sum())),
        "noise_floor_dbfs": rms_db(noise), "music_rms_dbfs": rms_db(y),
        "in_status_count": meta.get("in_status_count", 0), "out_status_count": meta.get("out_status_count", 0),
        "residual": {k: v for k, v in res.items() if k != "rows"}, "residual_rows": res["rows"],
        "out_wav": str(out_wav) if full else None,
    }
    mic_dir.mkdir(parents=True, exist_ok=True)
    if full:
        out_wav.parent.mkdir(parents=True, exist_ok=True)
        sf.write(str(out_wav), y.astype(np.float32), sr_in, subtype="FLOAT")
        out_json.write_text(json.dumps(info, ensure_ascii=False, indent=1), encoding="utf-8")
        summ = write_summary(mic_dir)
    else:
        chk = mic_dir / "checks"
        chk.mkdir(parents=True, exist_ok=True)
        (chk / f"{mode}__{args.name}.align.json").write_text(json.dumps(info, ensure_ascii=False, indent=1),
                                                            encoding="utf-8")
        summ = None

    rs = info["residual"]
    print(f"録音: {args.rec}({sr_in} Hz, {len(x) / sr_in:.1f} 秒, チャンネル {args.channel})")
    print(f"合図(前): 録音の {s0 / sr_in:.6f} 秒  一意さ {b0['uniqueness']:.1f}  目立ち {b0['prominence']:.0f}")
    print(f"合図(後): 一意さ {b1['uniqueness']:.1f}  目立ち {b1['prominence']:.0f}  チャープごとの位置のばらつき 最大 {spread:.4f} ms")
    print(f"時計の比 r = {r:.9f}(時計の速さの違い {(r - 1) * 100:+.5f} % = {(r - 1) * 1e6:+.2f} ppm)"
          f"  チャープごと: {', '.join(f'{(v - 1) * 1e6:+.2f}' for v in r_each)} ppm")
    print(f"遅れ(ソフト): {lat_sw * 1000:.3f} ms" + (f"  遅れ(時刻印): {lat_ts * 1000:.3f} ms" if lat_ts is not None else "  遅れ(時刻印): なし"))
    if short > 0:
        print(f"注意: 録音がテスト音声の末尾まで届いていない。{short} サンプルを無音で埋めた")
    print(f"音量: 録音の最大 {info['rec_peak_dbfs']:.1f} dBFS、クリップ {info['rec_clip_samples']}、"
          f"部屋の雑音 {info['noise_floor_dbfs']:.1f} dBFS、音楽 {info['music_rms_dbfs']:.1f} dBFS(RMS)")
    if rs.get("reliable"):
        print(f"直した後の残差(GCC-PHAT, {RESID_WIN:g} 秒窓): 信頼できた窓 {rs['reliable']}/{rs['windows']}、"
              f"|残差| 中央値 {rs['abs_med_ms']:.3f} ms、95% {rs['abs_p95_ms']:.3f} ms、最大 {rs['abs_max_ms']:.3f} ms"
              + (f"、傾き {rs['slope_ppm']:+.2f} ppm" if "slope_ppm" in rs else ""))
    else:
        print(f"直した後の残差: 信頼できる窓がない(0/{rs['windows']})")
    warn = []
    if info["in_status_count"] or info["out_status_count"]:
        warn.append(f"録音中に入力の取りこぼし {info['in_status_count']} 回・出力の途切れ {info['out_status_count']} 回があった")
    if rs.get("reliable", 0) < 0.5 * max(1, rs["windows"]):
        warn.append("残差を測れた窓が半分未満(録音が小さい・雑音が多い・加工が強い)")
    if rs.get("abs_max_ms", 0) > 1.0:
        warn.append("直した後の残差が 1 ms を超える窓がある(途中で音が途切れた・時計が揺れた可能性)。"
                    f"窓ごとの値は {out_json.name} の residual_rows")
    if spread > 0.1:
        warn.append("前後の合図でチャープごとの位置が 0.1 ms 以上ばらつく")
    for w_ in warn:
        print("注意: " + w_)
    if full:
        print(f"書いた: {out_wav}、{out_json}、{summ}")
    else:
        print(f"一部だけの録音(--limit {Ly['limit_sec']:g})なので WAV は書かない。数値は {mic_dir / 'checks'} に")


if __name__ == "__main__":
    main()
