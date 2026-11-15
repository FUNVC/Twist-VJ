"""共通部品: 音声の読み込み(ffmpeg)、スペクトルのピーク抽出、ハッシュ、照合データの読み書き。

設計の要点
- 照合用の音声は 16 kHz モノラル。STFT は n_fft=1024, hop=128(8 ms)。
- ピークは (フレーム番号, 対数周波数[1/3 半音単位, 実数]) で持つ。周波数は放物線補間で
  ビン以下の精度を出す。こうしておくと、照合時に「音の高さ k 半音ずれ」の仮説を
  対数周波数の平行移動として、「テンポ α 倍」の仮説を時間差の拡大縮小として、
  ハッシュを作る直前に当てられる(照合データは 1 通りで済む)。
- ハッシュは (アンカーの周波数, 相手との周波数差, 時間差) のピーク対。
- ライブラリ側も入力側も、同じ StreamingPeakExtractor を通す(全体を一度に渡すか、
  小さな塊で渡すかだけが違う)。
"""
from __future__ import annotations

import json
import os
import subprocess
from dataclasses import dataclass
from pathlib import Path

import numpy as np
from scipy.ndimage import maximum_filter

SR = 16000
N_FFT = 1024
HOP = 128
FRAME_SEC = HOP / SR
FMIN = 120.0
FMAX = 5000.0
BPO = 36  # 対数周波数の刻み(1オクターブあたり)。36 = 1/3 半音
LOGF_REF = 100.0  # 対数周波数の原点 [Hz]

# ピーク抽出
PEAK_T = 6  # 時間方向の近傍 ±6 フレーム(±48 ms)
PEAK_F = 8  # 周波数方向の近傍 ±8 ビン
PEAK_SAL_DB = 12.0  # フレームの中央値より何 dB 上ならピーク候補にするか
PEAK_PER_FRAME = 3  # 1 フレームあたりの最大ピーク数
SILENCE_DB = -70.0

# ピーク対
DT_MAX_LIB = 63  # ライブラリ側の時間差の上限 [フレーム]
DQ_MAX = 31  # 周波数差の上限 [1/3 半音]
MAX_ALPHA = 1.09  # 想定するテンポ倍率の上限。入力側の時間差上限を DT_MAX_LIB / MAX_ALPHA にする
DT_MAX_QUERY = int(DT_MAX_LIB / MAX_ALPHA)
HASH_BITS = 20

AUDIO_EXT = {".wav", ".mp3", ".flac", ".m4a", ".aac", ".ogg", ".opus"}
VIDEO_EXT = {".mp4", ".mkv", ".mov", ".webm", ".avi", ".m4v"}


# ---------------------------------------------------------------- ffmpeg

def ffmpeg_exe() -> str:
    exe = os.environ.get("FFMPEG")
    if exe:
        return exe
    import imageio_ffmpeg

    return imageio_ffmpeg.get_ffmpeg_exe()


def load_audio(path: str | Path, sr: int = SR) -> np.ndarray:
    """ffmpeg で任意の音声/動画ファイルからモノラル float32 を取り出す。"""
    cmd = [
        ffmpeg_exe(), "-v", "error", "-nostdin", "-i", str(path),
        "-vn", "-ac", "1", "-ar", str(sr), "-f", "f32le", "-",
    ]
    out = subprocess.run(cmd, check=True, capture_output=True).stdout
    return np.frombuffer(out, dtype=np.float32).copy()


def save_wav(path: str | Path, x: np.ndarray, sr: int) -> None:
    import soundfile as sf

    Path(path).parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(path), np.asarray(x, dtype=np.float32), sr, subtype="PCM_16")


def read_wav(path: str | Path) -> tuple[np.ndarray, int]:
    import soundfile as sf

    x, sr = sf.read(str(path), dtype="float32", always_2d=True)
    return x.mean(axis=1), sr


def to_match_sr(x: np.ndarray, sr: int) -> np.ndarray:
    if sr == SR:
        return x.astype(np.float32)
    from fractions import Fraction
    from scipy.signal import resample_poly

    fr = Fraction(SR, sr).limit_denominator(1000)
    return resample_poly(x, fr.numerator, fr.denominator).astype(np.float32)


# ---------------------------------------------------------------- ピーク抽出

_K_LO = int(np.floor(FMIN * N_FFT / SR))
_K_HI = int(np.ceil(FMAX * N_FFT / SR))
_WINDOW = np.hanning(N_FFT).astype(np.float32)


@dataclass
class Peaks:
    t: np.ndarray  # int64 フレーム番号
    logf: np.ndarray  # float32 対数周波数(BPO 刻み, LOGF_REF 基準)
    sal: np.ndarray  # float32 顕著さ [dB]


class StreamingPeakExtractor:
    """音声を小さな塊で受け取り、確定したピークを返す。未来の音は使わない
    (ピークの確定には PEAK_T フレーム = 48 ms の遅れが出る)。"""

    def __init__(self) -> None:
        self.buf = np.zeros(0, dtype=np.float32)
        self.buf_start = 0  # buf[0] の絶対サンプル位置
        self.next_frame = 0  # 次に計算するフレーム
        self.spec = np.zeros((0, _K_HI - _K_LO + 3), dtype=np.float32)  # dB(前後 1 ビンずつ余分に持つ)
        self.spec_start = 0  # spec[0] の絶対フレーム番号
        self.decided = 0  # このフレーム未満はピーク判定済み
        self.samples_in = 0

    def push(self, x: np.ndarray, final: bool = False) -> Peaks:
        self.samples_in += len(x)
        self.buf = np.concatenate([self.buf, x.astype(np.float32)])
        # 計算できるフレーム
        n_avail = (self.buf_start + len(self.buf) - N_FFT) // HOP + 1
        if n_avail > self.next_frame:
            idx0 = self.next_frame * HOP - self.buf_start
            nf = n_avail - self.next_frame
            frames = np.lib.stride_tricks.sliding_window_view(
                self.buf[idx0: idx0 + (nf - 1) * HOP + N_FFT], N_FFT)[::HOP]
            mag = np.abs(np.fft.rfft(frames * _WINDOW, axis=1))[:, _K_LO - 1: _K_HI + 2]
            db = 20 * np.log10(mag + 1e-7).astype(np.float32)
            self.spec = np.concatenate([self.spec, db])
            self.next_frame = n_avail
            keep_from = self.next_frame * HOP - self.buf_start
            self.buf = self.buf[keep_from:]
            self.buf_start += keep_from
        # ピーク判定できるフレーム: [decided, last_ready)
        n_spec_end = self.spec_start + len(self.spec)
        last_ready = n_spec_end if final else n_spec_end - PEAK_T
        peaks = self._pick(self.decided, last_ready)
        self.decided = max(self.decided, last_ready)
        # 古いスペクトルを捨てる
        drop = (self.decided - PEAK_T) - self.spec_start
        if drop > 0:
            self.spec = self.spec[drop:]
            self.spec_start += drop
        return peaks

    def _pick(self, f0: int, f1: int) -> Peaks:
        if f1 <= f0:
            return Peaks(np.zeros(0, np.int64), np.zeros(0, np.float32), np.zeros(0, np.float32))
        a = max(f0 - PEAK_T, self.spec_start)
        b = min(f1 + PEAK_T, self.spec_start + len(self.spec))
        S = self.spec[a - self.spec_start: b - self.spec_start]  # (frames, bins+2)
        core = S[:, 1:-1]
        mx = maximum_filter(core, size=(2 * PEAK_T + 1, 2 * PEAK_F + 1), mode="constant", cval=-1e9)
        med = np.median(core, axis=1, keepdims=True)
        sal = core - med
        ok = (core >= mx) & (sal > PEAK_SAL_DB) & (core > SILENCE_DB)
        lo, hi = f0 - a, f1 - a
        ok[:lo] = False
        ok[hi:] = False
        ti, ki = np.nonzero(ok)
        if len(ti) == 0:
            return Peaks(np.zeros(0, np.int64), np.zeros(0, np.float32), np.zeros(0, np.float32))
        s = sal[ti, ki]
        # 1 フレームあたり PEAK_PER_FRAME 個まで(顕著な順)
        order = np.lexsort((-s, ti))
        ti, ki, s = ti[order], ki[order], s[order]
        first = np.r_[0, np.nonzero(np.diff(ti))[0] + 1]
        rank = np.arange(len(ti)) - np.repeat(first, np.diff(np.r_[first, len(ti)]))
        sel = rank < PEAK_PER_FRAME
        ti, ki, s = ti[sel], ki[sel], s[sel]
        # 周波数の放物線補間
        ym, y0, yp = S[ti, ki], S[ti, ki + 1], S[ti, ki + 2]
        den = ym - 2 * y0 + yp
        delta = np.where(np.abs(den) > 1e-9, 0.5 * (ym - yp) / den, 0.0)
        delta = np.clip(delta, -0.5, 0.5)
        k = (ki + _K_LO) + delta
        hz = k * SR / N_FFT
        logf = (BPO * np.log2(hz / LOGF_REF)).astype(np.float32)
        return Peaks((ti + a).astype(np.int64), logf, s.astype(np.float32))


def extract_peaks(x: np.ndarray) -> Peaks:
    ex = StreamingPeakExtractor()
    return ex.push(x, final=True)


def concat_peaks(ps: list[Peaks]) -> Peaks:
    if not ps:
        return Peaks(np.zeros(0, np.int64), np.zeros(0, np.float32), np.zeros(0, np.float32))
    return Peaks(np.concatenate([p.t for p in ps]), np.concatenate([p.logf for p in ps]),
                 np.concatenate([p.sal for p in ps]))


# ---------------------------------------------------------------- ピーク対とハッシュ

@dataclass
class Pairs:
    t1: np.ndarray  # アンカーのフレーム
    l1: np.ndarray  # アンカーの対数周波数(実数)
    l2: np.ndarray  # 相手の対数周波数(実数)
    dt: np.ndarray  # 時間差 [フレーム, 整数]


def make_pairs(p: Peaks, dt_max: int, anchor_range: tuple[int, int] | None = None) -> Pairs:
    """アンカー(anchor_range 内)から、時間差 1..dt_max、|周波数差| <= DQ_MAX+1 の全ピークと対を作る。
    ピークは時刻順であること。"""
    t, lf = p.t, p.logf
    n = len(t)
    if n == 0:
        z = np.zeros(0)
        return Pairs(z.astype(np.int64), z.astype(np.float32), z.astype(np.float32), z.astype(np.int64))
    if anchor_range is None:
        ai = np.arange(n)
    else:
        ai = np.nonzero((t >= anchor_range[0]) & (t < anchor_range[1]))[0]
    lo = np.searchsorted(t, t[ai] + 1, side="left")
    hi = np.searchsorted(t, t[ai] + dt_max, side="right")
    cnt = hi - lo
    tot = int(cnt.sum())
    if tot == 0:
        z = np.zeros(0)
        return Pairs(z.astype(np.int64), z.astype(np.float32), z.astype(np.float32), z.astype(np.int64))
    a_idx = np.repeat(ai, cnt)
    offs = np.arange(tot) - np.repeat(np.cumsum(cnt) - cnt, cnt)
    b_idx = np.repeat(lo, cnt) + offs
    keep = np.abs(lf[b_idx] - lf[a_idx]) <= DQ_MAX + 1
    a_idx, b_idx = a_idx[keep], b_idx[keep]
    return Pairs(t[a_idx], lf[a_idx], lf[b_idx], t[b_idx] - t[a_idx])


def hash_pairs(pr: Pairs, alpha: float = 1.0, shift: float = 0.0) -> tuple[np.ndarray, np.ndarray]:
    """ピーク対をハッシュにする。

    alpha: 入力のテンポ倍率の仮説(入力の時間差 × alpha = 原曲の時間差)
    shift: 入力の音の高さのずれの仮説 [BPO 単位](入力の対数周波数 - shift = 原曲の対数周波数)
    戻り値: (hash uint32, 有効フラグ)
    """
    q1 = np.rint(pr.l1 - shift).astype(np.int64)
    q2 = np.rint(pr.l2 - shift).astype(np.int64)
    dq = q2 - q1
    dt = np.rint(pr.dt * alpha).astype(np.int64)
    ok = (q1 >= 0) & (q1 < 256) & (np.abs(dq) <= DQ_MAX) & (dt >= 1) & (dt <= DT_MAX_LIB)
    h = (q1 << 12) | ((dq + 32) << 6) | dt
    return h.astype(np.uint32), ok


# ---------------------------------------------------------------- 照合データ

@dataclass
class Library:
    hashes: np.ndarray  # uint32, 昇順
    song: np.ndarray  # int32
    t: np.ndarray  # int32 原曲側のアンカーフレーム
    songs: list[dict]
    bucket_cap: int = 0

    def lookup(self, h: np.ndarray):
        """h の各要素に一致する項目を返す: (問い合わせ側の添字, 曲, 原曲フレーム)。"""
        lo = np.searchsorted(self.hashes, h, side="left")
        hi = np.searchsorted(self.hashes, h, side="right")
        cnt = hi - lo
        if self.bucket_cap:
            cnt = np.where(cnt > self.bucket_cap, 0, cnt)
        tot = int(cnt.sum())
        qi = np.repeat(np.arange(len(h)), cnt)
        offs = np.arange(tot) - np.repeat(np.cumsum(cnt) - cnt, cnt)
        li = np.repeat(lo, cnt) + offs
        return qi, self.song[li], self.t[li]


def build_song_hashes(x16: np.ndarray) -> tuple[np.ndarray, np.ndarray, int]:
    p = extract_peaks(x16)
    pr = make_pairs(p, DT_MAX_LIB)
    h, ok = hash_pairs(pr)
    return h[ok], pr.t1[ok].astype(np.int32), len(p.t)


def save_library(work: Path, entries: list[tuple[np.ndarray, np.ndarray]], songs: list[dict]) -> None:
    hs, ss, ts = [], [], []
    for i, (h, t) in enumerate(entries):
        hs.append(h)
        ts.append(t)
        ss.append(np.full(len(h), i, np.int32))
    h = np.concatenate(hs) if hs else np.zeros(0, np.uint32)
    s = np.concatenate(ss) if ss else np.zeros(0, np.int32)
    t = np.concatenate(ts) if ts else np.zeros(0, np.int32)
    order = np.argsort(h, kind="stable")
    d = work / "library"
    d.mkdir(parents=True, exist_ok=True)
    np.savez(d / "fingerprints.npz", hashes=h[order], song=s[order], t=t[order])
    (d / "songs.json").write_text(json.dumps(songs, ensure_ascii=False, indent=1), encoding="utf-8")


def load_library(work: Path, bucket_cap: int = 0) -> Library:
    d = Path(work) / "library"
    z = np.load(d / "fingerprints.npz")
    songs = json.loads((d / "songs.json").read_text(encoding="utf-8"))
    return Library(z["hashes"], z["song"], z["t"], songs, bucket_cap)


def frame_to_sec(f):
    """フレーム番号 → そのフレームの中心時刻 [s]。"""
    return (np.asarray(f) * HOP + N_FFT / 2) / SR


def sec_to_frame(s):
    return (np.asarray(s) * SR - N_FFT / 2) / HOP


def list_media(folder: Path, exts: set[str], exclude_dirs: set[str] = frozenset()) -> list[Path]:
    out = []
    for p in sorted(Path(folder).rglob("*")):
        if p.is_file() and p.suffix.lower() in exts:
            rel = p.relative_to(folder).parts
            if any(r.lower() in exclude_dirs for r in rel[:-1]):
                continue
            out.append(p)
    return out
