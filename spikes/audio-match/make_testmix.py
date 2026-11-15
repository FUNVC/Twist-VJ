"""擬似 DJ ミックス(正解つき)と悪条件版の生成。

使い方:
  python make_testmix.py <素材フォルダ> <作業フォルダ> [--seed N] [--modes A B C]

前提: build_library.py を先に実行していること(<作業フォルダ>/library/)。

音源の選び方
- ライブラリの曲: 素材フォルダ内の音声ファイルのうち、ファイル名で MV と対応が取れたもの(原曲)を使う。
  原曲と MV 音声の時刻対応は、オンセット包絡の相互相関で求める(照合方式とは独立)。
  対応が取れない MV は、MV 自身の音声を使う(この場合は「同じ録音」なので照合は易しくなる)。
- ライブラリ外の曲: build_library.py --exclude で外した MV(原曲があれば原曲)。

出力: <作業フォルダ>/mixes/<モード>/{truth.json, clean.wav, reverb_noise.wav, bass_dist.wav}
      <作業フォルダ>/mixes/sources.json(音源の対応と時刻合わせの結果)
"""
from __future__ import annotations

import argparse
import json
import re
import unicodedata
from pathlib import Path

import numpy as np
from scipy.signal import butter, fftconvolve, lfilter, resample_poly, sosfilt

import common as C

MIX_SR = 44100
SPEEDS = [0.94, 0.97, 1.00, 1.03, 1.06]
SEMIS = [-3, -2, -1, 1, 2, 3]


# ---------------------------------------------------------------- ファイル名の対応

def norm_title(name: str) -> str:
    s = unicodedata.normalize("NFKC", name)
    s = re.sub(r"\([^)]*\)", " ", s)
    s = re.sub(r"^\s*\d+\s+", "", s)
    s = re.sub(r"\s+", " ", s).strip()
    return s.casefold()


def pair_audio(videos: list[Path], audios: list[Path]) -> tuple[dict[str, Path], list[str]]:
    """MV のファイル名 → 原曲。一意に決まるものだけ。"""
    notes = []
    nv = {v.stem: norm_title(v.stem) for v in videos}
    na = {a: norm_title(a.stem) for a in audios}

    def match(x: str, y: str) -> bool:
        return x == y or x.startswith(y + " ") or y.startswith(x + " ")

    out: dict[str, Path] = {}
    for vs, vn in nv.items():
        cands = [a for a, an in na.items() if match(vn, an)]
        if len(cands) == 1:
            back = [v for v, n in nv.items() if match(n, na[cands[0]])]
            if len(back) == 1:
                out[vs] = cands[0]
            else:
                notes.append(f"{cands[0].name} は複数の MV に当てはまるため対応させない")
        elif len(cands) > 1:
            notes.append(f"{vs}: 原曲の候補が複数あるため対応させない: {[c.name for c in cands]}")
        else:
            notes.append(f"{vs}: ファイル名で対応する原曲なし")
    used = set(out.values())
    for a in audios:
        if a not in used:
            notes.append(f"{a.name}: ファイル名で対応する MV なし(使わない)")
    return out, notes


# ---------------------------------------------------------------- 時刻合わせ(原曲 → MV)

ENV_HOP = 64  # 16 kHz で 4 ms


def onset_env(x16: np.ndarray) -> np.ndarray:
    n_fft = 512
    fr = np.lib.stride_tricks.sliding_window_view(x16, n_fft)[::ENV_HOP]
    S = np.log1p(100 * np.abs(np.fft.rfft(fr * np.hanning(n_fft), axis=1))[:, 2:200])
    d = np.maximum(0, np.diff(S, axis=0)).sum(axis=1)
    k = int(0.5 / (ENV_HOP / C.SR))
    d = d - np.convolve(d, np.ones(k) / k, mode="same")
    return d.astype(np.float64)


def _peak_interp(c: np.ndarray, i: int) -> float:
    if 0 < i < len(c) - 1:
        den = c[i - 1] - 2 * c[i] + c[i + 1]
        if den != 0:
            return i + 0.5 * (c[i - 1] - c[i + 1]) / den
    return float(i)


def align(orig16: np.ndarray, mv16: np.ndarray) -> dict:
    """t_mv = c0 + r * t_orig を求める。区間ごとのずれも返す。"""
    eo, em = onset_env(orig16), onset_env(mv16)
    dt = ENV_HOP / C.SR
    xc = fftconvolve(em, eo[::-1], mode="full")  # lag = 添字 - (len(eo)-1)
    i = int(np.argmax(xc))
    lag0 = (_peak_interp(xc, i) - (len(eo) - 1)) * dt
    # 区間ごと(10 秒窓)
    W = int(10 / dt)
    R = int(0.5 / dt)
    loc = []
    for s in range(0, len(eo) - W, W):
        seg = eo[s:s + W]
        if np.std(seg) < 1e-9:
            continue
        c_lo = s + int(round(lag0 / dt)) - R
        if c_lo < 0 or c_lo + W + 2 * R > len(em):
            continue
        tgt = em[c_lo:c_lo + W + 2 * R]
        cc = np.correlate(tgt, seg, mode="valid")
        nrm = np.sqrt(np.sum(seg ** 2) * np.convolve(tgt ** 2, np.ones(W), mode="valid")) + 1e-12
        cn = cc / nrm
        j = int(np.argmax(cn))
        lag = (c_lo + _peak_interp(cn, j) - s) * dt
        loc.append({"t_orig": (s + W / 2) * dt, "lag": lag, "corr": float(cn[j])})
    good = [p for p in loc if p["corr"] >= 0.5]
    res = {"global_lag": lag0, "chunks": loc}
    if len(good) >= 3:
        t = np.array([p["t_orig"] for p in good])
        lg = np.array([p["lag"] for p in good])
        b, a = np.polyfit(t, lg, 1)
        resid = lg - (a + b * t)
        res.update(c0=float(a), r=float(1 + b), resid_ms_max=float(np.abs(resid).max() * 1000),
                   resid_ms_med=float(np.median(np.abs(resid)) * 1000), n_good=len(good), n_chunks=len(loc))
        # 直線から 15 ms 以上外れる区間、相関の低い区間は使わない
        bad = [p for p in loc if p["corr"] < 0.5 or abs(p["lag"] - (a + b * p["t_orig"])) > 0.015]
        res["bad_ranges"] = [[p["t_orig"] - 5, p["t_orig"] + 5] for p in bad]
        res["ok"] = res["resid_ms_med"] < 5 and len(good) >= 0.6 * len(loc)
    else:
        res["ok"] = False
    return res


# ---------------------------------------------------------------- 音の変え方

def rubberband(x: np.ndarray, tempo: float, semis: float) -> np.ndarray:
    """Rubber Band(R3 エンジン, オフライン)。tempo>1 で速く(短く)なる。音の高さは semis だけ変える。"""
    from pylibrb import Option, RubberBandStretcher

    B = 4096
    st = RubberBandStretcher(MIX_SR, 1, Option.ENGINE_FINER | Option.PROCESS_OFFLINE,
                             1.0 / tempo, 2 ** (semis / 12))
    st.set_logging_level(0)
    a = x[None, :].astype(np.float32)
    n = a.shape[1]
    st.set_expected_input_duration(n)
    st.set_max_process_size(B)
    for i in range(0, n, B):
        st.study(np.ascontiguousarray(a[:, i:i + B]), final=(i + B >= n))
    outs = []
    for i in range(0, n, B):
        st.process(np.ascontiguousarray(a[:, i:i + B]), final=(i + B >= n))
        while (av := st.available()) > 0:
            outs.append(st.retrieve(min(av, B)))
    for _ in range(1_000_000):
        av = st.available()
        if av > 0:
            outs.append(st.retrieve(min(av, B)))
        elif av == -1:
            break
    return np.concatenate(outs, axis=1)[0]


def resample_speed(x: np.ndarray, speed: float) -> np.ndarray:
    """マスターテンポなし(テンポと音の高さが一緒に変わる)。"""
    from fractions import Fraction

    fr = Fraction(1 / speed).limit_denominator(2000)
    return resample_poly(x, fr.numerator, fr.denominator).astype(np.float32)


def render(src: np.ndarray, src_start: float, length: float, kind: str, speed: float, semis: float) -> np.ndarray:
    """src(MIX_SR)の src_start 秒から、変換後に length 秒ぶんの音を作る。
    出力の 0 秒が src_start に対応する(先頭の過渡を避けるため前に 1 秒足して処理し、切り捨てる)。"""
    pre = min(1.0, src_start)
    need = length * speed + 2.0
    a = int(round((src_start - pre) * MIX_SR))
    b = min(len(src), int(round((src_start + need) * MIX_SR)))
    x = src[a:b]
    if kind in ("A", "B", "AB"):
        y = rubberband(x, speed, semis)
    elif kind == "C":
        y = resample_speed(x, speed)
    else:
        raise ValueError(kind)
    cut = int(round(pre / speed * MIX_SR))
    y = y[cut:cut + int(round(length * MIX_SR))]
    if len(y) < int(round(length * MIX_SR)):
        y = np.pad(y, (0, int(round(length * MIX_SR)) - len(y)))
    return y


# ---------------------------------------------------------------- 雑音・残響・歪み

def synth_crowd(n: int, sr: int, rng: np.random.Generator) -> np.ndarray:
    """話し声・歓声相当の雑音(合成)。母音のフォルマントを持つ声を多数重ね、歓声のうねりを足す。"""
    out = np.zeros(n, np.float32)
    vowels = [(730, 1090, 2440), (270, 2290, 3010), (300, 870, 2240), (530, 1840, 2480), (570, 840, 2410)]
    for _ in range(14):
        f0 = rng.uniform(95, 260)
        gain = rng.uniform(0.3, 1.0)
        pos = int(rng.uniform(0, 1) * sr)
        while pos < n:
            dur = int(rng.uniform(0.08, 0.3) * sr)
            if pos + dur > n:
                break
            f = f0 * (1 + 0.08 * rng.standard_normal()) * np.linspace(1, rng.uniform(0.85, 1.15), dur)
            ph = np.cumsum(f / sr)
            saw = (2 * (ph % 1) - 1) + 0.3 * rng.standard_normal(dur)
            fmt = vowels[rng.integers(len(vowels))]
            y = np.zeros(dur)
            for k, fc in enumerate(fmt):
                b, a = butter(2, [fc * 0.85 / (sr / 2), min(fc * 1.15, sr / 2 * 0.95) / (sr / 2)], btype="band")
                y += lfilter(b, a, saw) / (k + 1)
            out[pos:pos + dur] += (gain * y * np.hanning(dur)).astype(np.float32)
            pos += dur + int(rng.exponential(0.12) * sr)
    # 歓声: 帯域を絞ったピンク雑音 + ときどき盛り上がる
    w = rng.standard_normal(n)
    pink = np.cumsum(w)
    pink = pink - np.convolve(pink, np.ones(2048) / 2048, mode="same")
    sos = butter(4, [300 / (sr / 2), 7000 / (sr / 2)], btype="band", output="sos")
    pink = sosfilt(sos, pink)
    env = np.full(n, 0.4)
    t = 0
    while t < n:
        t += int(rng.uniform(15, 40) * sr)
        d = int(rng.uniform(2, 7) * sr)
        if t + d < n:
            env[t:t + d] += 2.5 * np.hanning(d)
    cheer = pink * env
    cheer *= np.sqrt(np.mean(out ** 2) + 1e-12) / (np.sqrt(np.mean(cheer ** 2)) + 1e-12)
    return (out + cheer).astype(np.float32)


def rms(x):
    return float(np.sqrt(np.mean(np.asarray(x, np.float64) ** 2)) + 1e-12)


def cond_reverb_noise(x: np.ndarray, rng: np.random.Generator, snr_db: float) -> np.ndarray:
    from pedalboard import Pedalboard, Reverb

    y = Pedalboard([Reverb(room_size=0.85, damping=0.4, wet_level=0.45, dry_level=0.7, width=1.0)])(
        x[None, :].astype(np.float32), MIX_SR)[0]
    noise = synth_crowd(len(y), MIX_SR, rng)
    noise *= rms(y) / rms(noise) * 10 ** (-snr_db / 20)
    return y + noise


def cond_bass_dist(x: np.ndarray) -> np.ndarray:
    from pedalboard import Distortion, LowShelfFilter, Pedalboard

    x = x / (np.abs(x).max() + 1e-9) * 0.5
    return Pedalboard([LowShelfFilter(cutoff_frequency_hz=150, gain_db=12, q=0.7),
                       Distortion(drive_db=20)])(x[None, :].astype(np.float32), MIX_SR)[0]


def normalize(x: np.ndarray) -> np.ndarray:
    return (x / (np.abs(x).max() + 1e-9) * 0.9).astype(np.float32)


# ---------------------------------------------------------------- ミックスの計画

def plan_mix(mode: str, lib_srcs: list[dict], ool_srcs: list[dict], rng: np.random.Generator,
             n_lib: int = 10, n_ool: int = 2) -> list[dict]:
    pool = []
    while len(pool) < n_lib:
        pool += list(rng.permutation(len(lib_srcs)))
    order = [("lib", int(i)) for i in pool[:n_lib]]
    if ool_srcs:
        for j in range(n_ool):
            order.insert(int(rng.integers(1, len(order))), ("ool", j % len(ool_srcs)))
    # 同じ曲が続かないよう並べ替え
    for _ in range(200):
        bad = [i for i in range(1, len(order)) if order[i] == order[i - 1]]
        if not bad:
            break
        i = bad[0]
        j = int(rng.integers(0, len(order)))
        order[i], order[j] = order[j], order[i]

    speeds = list(rng.permutation(SPEEDS * 3))
    semis = list(rng.permutation(SEMIS * 3))
    n = len(order)
    ab_idx = set(rng.choice(n, size=3, replace=False).tolist()) if mode == "B" else set()
    segs = []
    for i, (typ, j) in enumerate(order):
        src = lib_srcs[j] if typ == "lib" else ool_srcs[j]
        if mode == "A":
            kind, sp, st = "A", float(speeds[i]), 0.0
        elif mode == "B":
            if i in ab_idx:
                kind, sp, st = "AB", float([0.94, 0.97, 1.03, 1.06][rng.integers(4)]), float(semis[i])
            else:
                kind, sp, st = "B", 1.0, float(semis[i])
        else:
            sp = float(speeds[i])
            kind, st = "C", float(12 * np.log2(sp))
        segs.append({"src": src, "kind": kind, "speed": sp, "semis": st, "in_library": typ == "lib"})
    return segs


def choose_src_start(src: dict, length: float, speed: float, rng: np.random.Generator, from_head: bool) -> float | None:
    dur = src["duration"]
    need = length * speed + 2.5
    bad = src.get("bad_ranges", [])

    def ok(s):
        if s + need > dur:
            return False
        return all(not (s < b1 and s + need > b0) for b0, b1 in bad)

    if from_head and ok(0.0):
        return 0.0
    for _ in range(200):
        s = float(rng.uniform(10, max(10.0, dur - need)))
        if ok(s):
            return s
    return None


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("material", type=Path)
    ap.add_argument("work", type=Path)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--modes", nargs="*", default=["A", "B", "C"])
    ap.add_argument("--snr", type=float, default=5.0, help="残響+雑音版の 音楽:雑音 比 [dB]")
    ap.add_argument("--no-original", action="store_true", help="原曲を使わず、常に MV 音声から作る")
    args = ap.parse_args()

    lib = json.loads((args.work / "library" / "songs.json").read_text(encoding="utf-8"))
    excl = json.loads((args.work / "library" / "excluded.json").read_text(encoding="utf-8"))
    videos = [Path(s["path"]) for s in lib] + [Path(e["path"]) for e in excl]
    audios = C.list_media(args.material, C.AUDIO_EXT)
    pairs, notes = pair_audio(videos, audios)
    for n in notes:
        print("[対応]", n)

    def make_src(name: str, path: str, song_id: int | None) -> dict:
        mv44 = C.load_audio(path, MIX_SR)
        d = {"name": name, "song_id": song_id, "mv_path": path, "kind": "mv_audio", "c0": 0.0, "r": 1.0}
        if name in pairs and not args.no_original:
            ap_ = pairs[name]
            o44 = C.load_audio(ap_, MIX_SR)
            al = align(C.load_audio(ap_, C.SR), C.load_audio(path, C.SR))
            d["original_path"] = str(ap_)
            d["align"] = {k: v for k, v in al.items() if k != "chunks"}
            d["align_chunks"] = al["chunks"]
            d["original_duration"] = len(o44) / MIX_SR
            d["mv_duration"] = len(mv44) / MIX_SR
            print(f"[時刻合わせ] {name}: 原曲 {len(o44) / MIX_SR:.2f}s / MV {len(mv44) / MIX_SR:.2f}s, "
                  f"t_mv = {al.get('c0', float('nan')):+.4f} + {al.get('r', float('nan')):.6f} t_orig, "
                  f"残差 中央値 {al.get('resid_ms_med', float('nan')):.1f}ms 最大 {al.get('resid_ms_max', float('nan')):.1f}ms, "
                  f"良い区間 {al.get('n_good', 0)}/{al.get('n_chunks', 0)} → {'原曲を使う' if al['ok'] else 'MV 音声を使う'}")
            if al["ok"]:
                d.update(kind="original", c0=al["c0"], r=al["r"], bad_ranges=al["bad_ranges"])
                d["audio"] = o44
            else:
                d["audio"] = mv44
        else:
            d["audio"] = mv44
        d["duration"] = len(d["audio"]) / MIX_SR
        return d

    lib_srcs = [make_src(s["name"], s["path"], s["id"]) for s in lib]
    ool_srcs = [make_src(e["name"], e["path"], None) for e in excl]
    mixdir = args.work / "mixes"
    mixdir.mkdir(parents=True, exist_ok=True)
    (mixdir / "sources.json").write_text(json.dumps(
        [{k: v for k, v in s.items() if k != "audio"} for s in lib_srcs + ool_srcs],
        ensure_ascii=False, indent=1), encoding="utf-8")

    for mi, mode in enumerate(args.modes):
        rng = np.random.default_rng(args.seed * 100 + mi)
        plan = plan_mix(mode, lib_srcs, ool_srcs, rng)
        segs, t = [], 0.0
        n = len(plan)
        xf = [float(rng.uniform(10, 20)) for _ in range(n - 1)]
        for i, p in enumerate(plan):
            L = float(rng.uniform(40, 65))
            # 頭から始まる区間を必ず 1 つ以上含める(最初のライブラリ曲)
            first_lib = next(k for k, q in enumerate(plan) if q["in_library"])
            from_head = (rng.uniform() < 0.3) or i == first_lib
            s0 = choose_src_start(p["src"], L, p["speed"], rng, from_head)
            while s0 is None and L > 25:
                L -= 5
                s0 = choose_src_start(p["src"], L, p["speed"], rng, from_head)
            if s0 is None:
                raise SystemExit(f"曲が短すぎる: {p['src']['name']}")
            fin = xf[i - 1] if i > 0 else 0.0
            fout = xf[i] if i < n - 1 else 0.0
            src = p["src"]
            segs.append({
                "idx": i, "kind": p["kind"] if p["in_library"] else "none", "transform": p["kind"],
                "in_library": p["in_library"], "song_id": src["song_id"], "name": src["name"],
                "source": src["kind"],
                "start": t, "end": t + L, "fade_in_end": t + fin, "fade_out_start": t + L - fout,
                "src_start_source": s0, "speed_source": p["speed"], "semis": p["semis"],
                # MV(照合データ)の時刻に直した正解: pos(t) = src_start + speed * (t - start)
                "src_start": src["c0"] + src["r"] * s0, "speed": p["speed"] * src["r"],
            })
            t += L - fout
        total = segs[-1]["end"]
        mix = np.zeros(int(np.ceil(total * MIX_SR)) + 1, np.float32)
        for sg, p in zip(segs, plan):
            L = sg["end"] - sg["start"]
            y = render(p["src"]["audio"], sg["src_start_source"], L, p["kind"], p["speed"], p["semis"])
            y = y / rms(y[: len(y)]) * 0.1
            g = np.ones(len(y), np.float32)
            nin = int(round((sg["fade_in_end"] - sg["start"]) * MIX_SR))
            nout = int(round((sg["end"] - sg["fade_out_start"]) * MIX_SR))
            if nin:
                g[:nin] = np.sin(np.linspace(0, np.pi / 2, nin))
            if nout:
                g[-nout:] = np.cos(np.linspace(0, np.pi / 2, nout))
            a = int(round(sg["start"] * MIX_SR))
            mix[a:a + len(y)] += y * g
            print(f"  [{mode}] {sg['idx']:2d} {sg['start']:6.1f}-{sg['end']:6.1f}s {sg['kind']:4s} "
                  f"speed {sg['speed_source']:.2f} semis {sg['semis']:+.2f} from {sg['src_start_source']:6.1f}s  {sg['name'][:40]}")
        out = mixdir / mode
        out.mkdir(parents=True, exist_ok=True)
        truth = {"mode": mode, "sr": MIX_SR, "duration": total, "segments": segs,
                 "conditions": {"clean": "なし", "reverb_noise": f"残響(pedalboard Reverb room 0.85 wet 0.45)+合成した話し声・歓声 SNR {args.snr} dB",
                                "bass_dist": "低音 +12dB(150Hz シェルフ)+ Distortion drive 20dB"}}
        (out / "truth.json").write_text(json.dumps(truth, ensure_ascii=False, indent=1), encoding="utf-8")
        C.save_wav(out / "clean.wav", normalize(mix), MIX_SR)
        C.save_wav(out / "reverb_noise.wav", normalize(cond_reverb_noise(mix, rng, args.snr)), MIX_SR)
        C.save_wav(out / "bass_dist.wav", normalize(cond_bass_dist(mix)), MIX_SR)
        print(f"[{mode}] {total:.1f}s, 区間 {len(segs)} → {out}")


if __name__ == "__main__":
    main()
