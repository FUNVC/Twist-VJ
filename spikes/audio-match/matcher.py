"""ストリーミング照合と再解析。

照合の流れ(1 ステップ = 入力の小さな塊ごと)
1. 塊を StreamingPeakExtractor に渡し、確定したピークを得る
2. 新しく確定したアンカーからピーク対を作る(入力側の時間差は DT_MAX_QUERY まで)
3. 仮説 (テンポ倍率 alpha, 音の高さのずれ shift) ごとにハッシュを作って照合データを引く
   - 方式 A  : alpha のみ(shift=0)
   - 方式 AB : alpha × shift(±3 半音まで 1 半音刻み)
   - 方式 ABC: AB に、テンポと音の高さが一緒にずれる線(shift = 36*log2(alpha))を足す
4. 一致 (曲, 原曲フレーム, 入力フレーム) を貯め、直近 DET_WIN 秒について
   (仮説, 曲, 切片 = 原曲フレーム - alpha*入力フレーム) の度数を数える
5. 度数の多い候補について、直近 FIT_WIN 秒の一致に直線を当て直す(傾き = 速度、切片 = 位置)
6. 曲ごとに最良の候補を残し、最良の曲を 曲/位置/速度/確信度 として出す
   確信度 = 直近 DET_WIN 秒で直線に乗った一致の数(入力側アンカー時刻の重複は数えない)を、
   時定数 CONF_TAU 秒で新しいものほど重く数えた値
"""
from __future__ import annotations

import time
from dataclasses import dataclass

import numpy as np

import common as C

SEMI = C.BPO / 12.0  # 1 半音 = 3 ビン


def alpha_grid(step: float = 0.01, lo: float = 0.915, hi: float = 1.085) -> np.ndarray:
    # 格子点を ±0% や ±3% などテスト速度そのものに置かない(半刻みずらす)。
    # 実際の DJ は任意の速度を使うので、格子の真ん中に落ちる最悪の場合で測る。
    n = int(round((hi - lo) / step)) + 1
    return lo + step * np.arange(n)


def hypotheses(method: str) -> list[tuple[float, float, str]]:
    """(alpha, shift[ビン], 種類) の一覧。"""
    al = alpha_grid()
    hyps: list[tuple[float, float, str]] = []
    if method == "A":
        hyps = [(a, 0.0, "A") for a in al]
    elif method in ("AB", "ABC"):
        for k in range(-3, 4):
            hyps += [(a, k * SEMI, "A" if k == 0 else "B") for a in al]
        if method == "ABC":
            hyps += [(a, C.BPO * np.log2(a), "C") for a in al]
    else:
        raise ValueError(method)
    return hyps


@dataclass
class Estimate:
    song: int
    pos: float  # 現在時刻での原曲上の位置 [s]
    speed: float  # 速度(原曲の秒 / 入力の秒)
    conf: float
    hyp: int
    a: float
    b: float


class StreamingMatcher:
    DET_WIN = 6.0
    FIT_WIN = 15.0
    OBIN = 8  # 切片の度数を数える幅 [フレーム]
    TOPK = 24
    CONF_TAU = 2.0

    def __init__(self, lib: C.Library, method: str = "ABC") -> None:
        self.lib = lib
        self.hyps = hypotheses(method)
        self.alpha = np.array([h[0] for h in self.hyps])
        self.shift = np.array([h[1] for h in self.hyps])
        self.ex = C.StreamingPeakExtractor()
        self.peaks: list[C.Peaks] = []
        self.hashed_until = 0
        # 一致は引いた塊(バッチ)ごとに持つ(005 で高速化。毎回の全体の連結・間引きをやめた)。
        # バッチ k の入力時刻はすべてバッチ k+1 より前(アンカーの範囲が重ならず増えていく)なので、
        # 全バッチを順に並べたものは、以前の 1 本の配列と同じ順序になる。
        # 各バッチ: (tq_min, tq_max, hyp, song, tref, tq, hs, key)
        #   hs = 仮説 × n_songs + 曲、key = 切片の度数を数えるキー(一致ごとに変わらないので引いたときに 1 度だけ計算)
        self.batches: list[tuple] = []
        self.n_songs = len(lib.songs)
        self.timing = {"extract": 0.0, "lookup": 0.0, "analyze": 0.0}

    # ------------------------------------------------------------ 入力
    def push(self, x16: np.ndarray) -> list[Estimate]:
        t0 = time.perf_counter()
        p = self.ex.push(x16)
        if len(p.t):
            self.peaks.append(p)
        allp = C.concat_peaks(self.peaks)
        # 古いピークを捨てる
        keep_from = self.hashed_until - 2
        if len(allp.t) and allp.t[0] < keep_from:
            m = allp.t >= keep_from
            allp = C.Peaks(allp.t[m], allp.logf[m], allp.sal[m])
        self.peaks = [allp]
        ready = self.ex.decided - C.DT_MAX_QUERY
        t1 = time.perf_counter()
        if ready > self.hashed_until:
            pr = C.make_pairs(allp, C.DT_MAX_QUERY, (self.hashed_until, ready))
            self.hashed_until = ready
            if len(pr.t1):
                self._lookup(pr)
        t2 = time.perf_counter()
        now_frame = C.sec_to_frame(self.ex.samples_in / C.SR)
        est = self._analyze(now_frame)
        t3 = time.perf_counter()
        self.timing["extract"] += t1 - t0
        self.timing["lookup"] += t2 - t1
        self.timing["analyze"] += t3 - t2
        return est

    def _lookup(self, pr: C.Pairs) -> None:
        hs, oks = [], []
        for a, s, _ in self.hyps:
            h, ok = C.hash_pairs(pr, a, s)
            hs.append(h)
            oks.append(ok)
        H = np.concatenate(hs)
        OK = np.concatenate(oks)
        n = len(pr.t1)
        hyp_of = np.repeat(np.arange(len(self.hyps), dtype=np.int32), n)
        tq_of = np.tile(pr.t1, len(self.hyps))
        H, hyp_of, tq_of = H[OK], hyp_of[OK], tq_of[OK]
        qi, song, tref = self.lib.lookup(H)
        hyp, tref, tq = hyp_of[qi], tref.astype(np.int64), tq_of[qi]
        hs = hyp.astype(np.int64) * self.n_songs + song
        off = tref - self.alpha[hyp] * tq
        ob = np.floor(off / self.OBIN).astype(np.int64)
        if len(tq):
            key = hs * (1 << 24) + (ob + (1 << 23))
            self.batches.append((int(tq.min()), int(tq.max()), hyp, song, tref, tq, hs, key))

    def _cat(self, j: int) -> np.ndarray:
        if not self.batches:
            return np.zeros(0, np.int64)
        return np.concatenate([b[j] for b in self.batches])

    # 以前の 1 本の配列の形(デバッグ・互換用)
    m_hyp = property(lambda self: self._cat(2))
    m_song = property(lambda self: self._cat(3))
    m_tref = property(lambda self: self._cat(4))
    m_tq = property(lambda self: self._cat(5))

    # ------------------------------------------------------------ 解析
    def _analyze(self, now_frame: float) -> list[Estimate]:
        fit_from = now_frame - self.FIT_WIN / C.FRAME_SEC
        det_from = now_frame - self.DET_WIN / C.FRAME_SEC
        # 古い一致を捨てる(以前の m_tq >= fit_from と同じ結果、同じ順序)
        nb = []
        for b in self.batches:
            if b[1] < fit_from:
                continue
            if b[0] < fit_from:
                k = b[5] >= fit_from
                arr = [a[k] for a in b[2:]]
                b = (int(arr[3].min()), b[1], *arr)
            nb.append(b)
        self.batches = nb
        keys = []
        for b in self.batches:
            if b[1] < det_from:
                continue
            keys.append(b[7] if b[0] >= det_from else b[7][b[5] >= det_from])
        if not keys or sum(len(k) for k in keys) == 0:
            return []
        uk, cnt = np.unique(np.concatenate(keys), return_counts=True)
        # 隣の切片ビンも足す
        if len(uk) > 1:
            same_prev = np.r_[False, (uk[1:] - uk[:-1] == 1)]
            same_next = np.r_[(uk[1:] - uk[:-1] == 1), False]
            c2 = cnt + np.where(same_prev, np.r_[0, cnt[:-1]], 0) + np.where(same_next, np.r_[cnt[1:], 0], 0)
        else:
            c2 = cnt
        top = np.argsort(-c2)[: self.TOPK]
        # 候補の (仮説, 曲) の一致だけを 1 回で取り出し、(仮説, 曲) ごとに分ける(元の順序を保つ)
        top_ok = top[c2[top] >= 3]
        groups: dict[int, np.ndarray] = {}
        if len(top_ok):
            lut = np.zeros(len(self.hyps) * self.n_songs, bool)
            lut[(uk[top_ok] // (1 << 24))] = True
            g_hs, g_tq, g_tr = [], [], []
            for b in self.batches:
                k = lut[b[6]]
                g_hs.append(b[6][k])
                g_tq.append(b[5][k])
                g_tr.append(b[4][k])
            ghs, gtq, gtr = np.concatenate(g_hs), np.concatenate(g_tq), np.concatenate(g_tr)
            o = np.argsort(ghs, kind="stable")
            ghs, gtq, gtr = ghs[o], gtq[o], gtr[o]
            starts = np.r_[0, np.flatnonzero(np.diff(ghs)) + 1]
            ends = np.r_[starts[1:], len(ghs)]
            for a0, a1 in zip(starts, ends):
                groups[int(ghs[a0])] = (gtq[a0:a1], gtr[a0:a1])
        best: dict[int, Estimate] = {}
        for i in top:
            if c2[i] < 3:
                break
            k = int(uk[i])
            obin = (k % (1 << 24)) - (1 << 23)
            hs = k // (1 << 24)
            h, s = hs // self.n_songs, hs % self.n_songs
            if s in best and best[s].conf >= c2[i]:
                continue
            e = self._refine(h, s, (obin + 0.5) * self.OBIN, now_frame, det_from, groups[hs])
            if e is not None and (s not in best or e.conf > best[s].conf):
                best[s] = e
        return sorted(best.values(), key=lambda e: -e.conf)

    def _refine(self, h: int, s: int, center: float, now_frame: float, det_from: float,
                sel: tuple[np.ndarray, np.ndarray] | None = None) -> Estimate | None:
        if sel is None:
            m = (self.m_hyp == h) & (self.m_song == s)
            sel = (self.m_tq[m], self.m_tref[m])
        tq = sel[0].astype(np.float64)
        tr = sel[1].astype(np.float64)
        al = self.alpha[h]
        a, b = center, al
        r = tr - (a + b * tq)
        m = np.abs(r) <= 1.5 * self.OBIN
        for tol in (6.0, 3.0, 2.0):
            if m.sum() < 3:
                return None
            x, y = tq[m], tr[m]
            span = x.max() - x.min()
            if span * C.FRAME_SEC >= 3.0 and m.sum() >= 8:
                b, a = np.polyfit(x, y, 1)
                if not (0.88 < b < 1.12):
                    b = al
                    a = np.median(y - b * x)
            else:
                b = al
                a = np.median(y - b * x)
            r = tr - (a + b * tq)
            m = np.abs(r) <= tol
        # 確信度: 直線に乗った一致(入力側アンカー時刻の重複は数えない)を、新しいものほど重く数える。
        # 終わった曲の一致が窓に残って確信度を保ち続けないようにするため(時定数 CONF_TAU 秒)。
        ut = np.unique(tq[m & (tq >= det_from)])
        if len(ut) < 3:
            return None
        conf = float(np.exp(-(now_frame - ut) * C.FRAME_SEC / self.CONF_TAU).sum())
        pos = float(C.frame_to_sec(a + b * now_frame))
        return Estimate(int(s), pos, float(b), conf, int(h), float(a), float(b))


# ---------------------------------------------------------------- 再解析

class SongIndex:
    """1 曲分の照合データ(再解析用)。"""

    def __init__(self, lib: C.Library, song: int) -> None:
        m = lib.song == song
        self.hashes = lib.hashes[m]
        self.t = lib.t[m].astype(np.int64)


def reanalyze(x16: np.ndarray, t_now: float, idx: SongIndex, prior_pos: float, prior_speed: float,
              prior_shift: float, search_sec: float = 1.5, refit_speed: bool = True) -> dict:
    """曲と大まかな位置がわかっている前提で、x16(入力の直近数秒、末尾が t_now)だけで位置と速度を求め直す。

    prior_pos: t_now における原曲上の位置の事前推定 [s]
    prior_speed: 速度の事前推定。ハッシュの時間差の変換に使う
    prior_shift: 音の高さのずれの事前推定 [ビン]
    """
    t0 = time.perf_counter()
    p = C.extract_peaks(x16)
    win_start = t_now - len(x16) / C.SR
    # 窓内のフレーム番号を入力全体の時刻に直す
    f_off = (win_start * C.SR) / C.HOP
    pr = C.make_pairs(p, C.DT_MAX_QUERY)
    h, ok = C.hash_pairs(pr, prior_speed, prior_shift)
    h, tq = h[ok], pr.t1[ok].astype(np.float64) + f_off
    lo = np.searchsorted(idx.hashes, h, "left")
    hi = np.searchsorted(idx.hashes, h, "right")
    cnt = hi - lo
    qi = np.repeat(np.arange(len(h)), cnt)
    li = np.repeat(lo, cnt) + (np.arange(cnt.sum()) - np.repeat(np.cumsum(cnt) - cnt, cnt))
    tq = tq[qi]
    tr = idx.t[li].astype(np.float64)
    now_f = C.sec_to_frame(t_now)
    prior_f = C.sec_to_frame(prior_pos)
    # 事前の直線 tr = prior_f + speed*(tq - now_f) から ±search_sec の一致だけ使う
    pred = prior_f + prior_speed * (tq - now_f)
    m = np.abs(tr - pred) <= search_sec / C.FRAME_SEC
    tq, tr = tq[m], tr[m]
    res = {"ok": False, "n_match": int(len(tq))}
    if len(tq) >= 3:
        off = tr - prior_speed * tq
        ob = np.floor(off / 4).astype(np.int64)
        u, c = np.unique(ob, return_counts=True)
        cc = c.copy()
        adj = np.diff(u) == 1
        cc[1:] += c[:-1] * adj
        cc[:-1] += c[1:] * adj
        center = (u[np.argmax(cc)] + 0.5) * 4
        a, b = center, prior_speed
        mm = np.abs(off - center) <= 8
        for tol in (4.0, 2.0, 1.5):
            if mm.sum() < 3:
                break
            x, y = tq[mm], tr[mm]
            if refit_speed and mm.sum() >= 10 and (x.max() - x.min()) * C.FRAME_SEC > 2.5:
                b, a = np.polyfit(x, y, 1)
                if abs(b - prior_speed) > 0.01:
                    b = prior_speed
                    a = np.median(y - b * x)
            else:
                b = prior_speed
                a = np.median(y - b * x)
            mm = np.abs(tr - (a + b * tq)) <= tol
        if mm.sum() >= 3:
            res = {"ok": True, "n_match": int(len(tq)), "inliers": int(len(np.unique(tq[mm]))),
                   "pos": float(C.frame_to_sec(a + b * now_f)), "speed": float(b)}
    res["sec"] = time.perf_counter() - t0
    return res
