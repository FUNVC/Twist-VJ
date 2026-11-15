"""マイク入力の検証(002)で鳴らす音の組み立てと、時刻合わせの合図。

Windows(play_record.py)と WSL(align_recording.py, make_sim_recording.py)の両方から使う。
numpy だけに依存する(Windows 側の仮想環境を小さくするため)。

鳴らす音の並び(時刻は再生側の時計、テスト音声のサンプリング周波数で数える):

  無音 LEAD | 合図(前) | 無音 GAP | テスト音声 | 無音 GAP | 合図(後) | 無音 TAIL

合図は上昇する指数スイープ(チャープ)を 3 つ、間隔をわざと不揃いにして並べたもの。
不揃いにするのは、合図全体の相関で偽の山(1 つずれた位置)が立たないようにするため。
チャープは時間の連続関数として定義するので、どのサンプリング周波数でも同じ形で作れる
(録音側の周波数で型を作り直して相関を取る)。
"""
from __future__ import annotations

import numpy as np

# 合図の形(変えると古い録音の合わせ方が変わるので、録音の記録 JSON にも書き出す)
MARKER = {
    "f0": 300.0,         # スイープの始まり [Hz]
    "f1": 6000.0,        # 終わり [Hz](内蔵マイクの音声向け加工で 8 kHz 以上が落ちても残るように)
    "dur": 0.5,          # 1 つのチャープの長さ [s]
    "taper": 0.02,       # 両端のなだらかな立ち上がり・立ち下がり [s]
    "amp": 0.3,          # 振幅(フルスケール 1.0 に対して)
    "offsets": [0.0, 0.8, 2.0],  # 合図の中の各チャープの開始 [s]
}
LEAD = 1.0   # 先頭の無音 [s]
GAP = 1.5    # 合図とテスト音声の間 [s]
TAIL = 1.5   # 末尾の無音 [s]


def marker_block_len(m: dict = MARKER) -> float:
    return max(m["offsets"]) + m["dur"]


def chirp(sr: float, m: dict = MARKER) -> np.ndarray:
    """1 つのチャープ(指数スイープ)。sr は実数でもよい(時刻 n/sr で標本化する)。"""
    n = int(round(m["dur"] * sr))
    t = np.arange(n) / sr
    T, f0, f1 = m["dur"], m["f0"], m["f1"]
    k = np.log(f1 / f0)
    phase = 2 * np.pi * f0 * T / k * (np.exp(t / T * k) - 1.0)
    x = np.sin(phase)
    nt = max(1, int(round(m["taper"] * sr)))
    w = np.ones(n)
    ramp = 0.5 - 0.5 * np.cos(np.pi * np.arange(nt) / nt)
    w[:nt] = ramp
    w[-nt:] = ramp[::-1]
    return (m["amp"] * x * w).astype(np.float64)


def marker_block(sr: float, m: dict = MARKER) -> np.ndarray:
    """合図 1 組(チャープ 3 つ)。"""
    c = chirp(sr, m)
    n = max(int(round(off * sr)) for off in m["offsets"]) + len(c)  # sr が実数でも丸めがそろうように
    out = np.zeros(n)
    for off in m["offsets"]:
        i = int(round(off * sr))
        out[i:i + len(c)] += c
    return out


def build_playback(x: np.ndarray, sr: int, limit: float | None = None, gain_db: float = 0.0
                   ) -> tuple[np.ndarray, dict]:
    """テスト音声 x(モノラルまたは (n, ch))の前後に合図をつけた再生用の音を作る。

    返り値の layout は、再生側のサンプル番号で各部分の位置を持つ。録音の記録 JSON に入れ、
    時刻合わせはこれだけを頼りに行う。
    """
    if x.ndim == 1:
        x = x[:, None]
    if limit is not None:
        x = x[: int(round(limit * sr))]
    g = 10 ** (gain_db / 20)
    x = x.astype(np.float32) * g
    ch = x.shape[1]
    mb = (marker_block(sr) * g).astype(np.float32)  # 合図も同じだけ下げる
    nl, ng, nt = (int(round(s * sr)) for s in (LEAD, GAP, TAIL))
    parts = [np.zeros(nl, np.float32), mb, np.zeros(ng, np.float32)]
    start_marker = nl
    test_start = nl + len(mb) + ng
    test_len = len(x)
    end_marker = test_start + test_len + ng
    total = end_marker + len(mb) + nt
    y = np.zeros((total, ch), np.float32)
    y[start_marker:start_marker + len(mb)] += mb[:, None]
    y[test_start:test_start + test_len] = x
    y[end_marker:end_marker + len(mb)] += mb[:, None]
    layout = {
        "sr_play": sr,
        "channels": ch,
        "start_marker": start_marker,
        "test_start": test_start,
        "test_len": test_len,
        "end_marker": end_marker,
        "total": total,
        "gain_db": gain_db,
        "limit_sec": limit,
        "marker": dict(MARKER),
        "lead": LEAD, "gap": GAP, "tail": TAIL,
    }
    return y, layout
