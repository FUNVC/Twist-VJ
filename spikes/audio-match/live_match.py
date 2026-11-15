"""マイク(またはライン入力)から聴いて照合し、候補を標準出力に JSON で 1 行ずつ書く(005)。

使い方(Windows の PowerShell。詳しくは README の「本番用の照合(005)」):
  python live_match.py <作業フォルダ> --list-devices
  python live_match.py <作業フォルダ> [--device <番号 または 名前の一部>] [--channel 1|2|mean]
  python live_match.py <作業フォルダ> --simulate <テスト音声.wav>     # マイクの代わりに wav を実時間で流す(音は出さない)

<作業フォルダ>/library/ の照合データ(build_library.py で作る)を使う。

出力(標準出力。docs/tasks/005-live-quick-build.md の「プロセス間の約束」):
  {"t": 入力開始からの秒, "epoch": その時刻の音がマイクに入った UNIX 秒,
   "cands": [{"song", "file", "pos", "speed", "conf"}, ...最大 3]}
  0.5 秒の塊を処理するたびに 1 行(候補がなくても)。ログ・警告は標準エラーだけに書く。

epoch の求め方
  録音コールバックの inputBufferAdcTime(塊の先頭サンプルが AD 変換された時刻。PortAudio のストリーム時計)を、
  同じコールバックの中で読んだ currentTime とシステム時刻の差でシステム時刻(UNIX 秒)に直す。
  塊ごとの (通しのサンプル番号, 時刻) に直近 60 秒で直線を当て(傾き = 実際のサンプリング周波数、切片は中央値)、
  コールバックの揺れを均す。出力する行の epoch は、その行の最後のサンプル(境界)の番号をこの直線に入れた値。
  照合にかかった時間は入らない(何秒遅れて処理しても、同じサンプルには同じ epoch がつく)。
"""
from __future__ import annotations

import argparse
import collections
import json
import math
import queue
import sys
import threading
import time
import traceback
from pathlib import Path

import numpy as np

import common as C
from matcher import StreamingMatcher

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(errors="backslashreplace")
    except Exception:
        pass


def log(msg: str) -> None:
    try:
        print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)
    except Exception:
        pass


# ---------------------------------------------------------------- 時刻

def _make_wall_clock():
    """高精度のシステム時刻(UNIX 秒)。Python 3.11 の Windows の time.time() は 15.6 ms 刻みなので、
    Windows では GetSystemTimePreciseAsFileTime を直接呼ぶ。"""
    if sys.platform == "win32":
        try:
            import ctypes
            from ctypes import wintypes

            f = ctypes.windll.kernel32.GetSystemTimePreciseAsFileTime
            f.argtypes = [ctypes.POINTER(wintypes.FILETIME)]
            f.restype = None
            ft = wintypes.FILETIME()

            def now() -> float:
                f(ctypes.byref(ft))
                v = (ft.dwHighDateTime << 32) | ft.dwLowDateTime
                return v / 1e7 - 11644473600.0

            now()
            return now
        except Exception:
            pass
    return time.time


wall_now = _make_wall_clock()


class ClockModel:
    """通しのサンプル番号 n → その サンプルが AD 変換された UNIX 秒。"""

    WIN_SEC = 60.0

    def __init__(self, sr: float) -> None:
        self.sr = sr
        self.pts: collections.deque = collections.deque()  # (n, epoch)
        self.fit: tuple[float, float, float] | None = None  # (n_ref, e_ref, sec_per_sample)

    def add(self, n: int, epoch: float) -> None:
        self.pts.append((n, epoch))
        while self.pts and self.pts[-1][0] - self.pts[0][0] > self.WIN_SEC * self.sr:
            self.pts.popleft()

    def refit(self) -> None:
        if not self.pts:
            return
        a = np.array(self.pts, dtype=np.float64)
        n, e = a[:, 0], a[:, 1]
        n_ref, e_ref0 = n[-1], e[-1]
        x, y = n - n_ref, e - e_ref0
        k = 1.0 / self.sr
        if len(x) >= 50 and x[-1] - x[0] > 10 * self.sr:
            kk = np.polyfit(x, y, 1)[0]
            if abs(kk * self.sr - 1.0) < 1e-3:  # ±1000 ppm を超えるものは信じない
                k = kk
        c = float(np.median(y - k * x))
        self.fit = (n_ref, e_ref0 + c, k)

    def epoch(self, n: float) -> float | None:
        if self.fit is None:
            return None
        n_ref, e_ref, k = self.fit
        return e_ref + (n - n_ref) * k


# ---------------------------------------------------------------- 照合と出力

class Engine:
    """16 kHz の音を受け取り、chunk 秒ごとに照合して 1 行書く。音の途切れは無音で埋めて時刻をそろえる。"""

    def __init__(self, lib: C.Library, method: str, chunk: float, out) -> None:
        self.lib, self.method, self.out = lib, method, out
        self.n_chunk = int(round(chunk * C.SR))
        self.matcher = StreamingMatcher(lib, method)
        self.t_base = 0.0  # matcher を作り直したときの時刻のずれ
        self.pending = np.zeros(0, np.float32)
        self.songs = lib.songs
        self.proc_sec = collections.deque(maxlen=120)
        self.age_sec = collections.deque(maxlen=120)  # 行を書いた時点で、その行の最後の音がどれだけ前にマイクに入ったか
        self.n_lines = 0
        self.n_errors = 0

    @property
    def t_pushed(self) -> float:
        return self.t_base + self.matcher.ex.samples_in / C.SR

    @property
    def t_buffered(self) -> float:
        return self.t_pushed + len(self.pending) / C.SR

    def feed(self, x16: np.ndarray, epoch_of_t) -> None:
        """x16 を足し、chunk ぶん溜まるたびに照合して出力する。epoch_of_t(t) → UNIX 秒 または None。"""
        self.pending = np.concatenate([self.pending, x16.astype(np.float32)])
        while len(self.pending) >= self.n_chunk:
            c, self.pending = self.pending[: self.n_chunk], self.pending[self.n_chunk:]
            self._step(c, epoch_of_t)

    def _step(self, c: np.ndarray, epoch_of_t) -> None:
        t0 = time.perf_counter()
        try:
            est = self.matcher.push(c)
        except Exception:
            self.n_errors += 1
            log("照合で例外(照合器を作り直す):\n" + traceback.format_exc())
            self._reset_matcher(self.t_pushed + len(c) / C.SR)
            est = []
        t = self.t_pushed
        ep = epoch_of_t(t)
        cands = []
        for e in est[:3]:
            s = self.songs[e.song] if 0 <= e.song < len(self.songs) else {}
            cands.append({"song": s.get("name", str(e.song)), "file": s.get("path", ""),
                          "pos": round(e.pos, 4), "speed": round(e.speed, 6), "conf": round(e.conf, 2)})
        rec = {"t": round(t, 4), "epoch": round(ep, 6) if ep is not None else None, "cands": cands}
        line = json.dumps(rec, ensure_ascii=True)
        try:
            self.out.write(line + "\n")
            self.out.flush()
        except (BrokenPipeError, OSError):
            log("標準出力に書けない(読む側が終了した)。終わる")
            raise SystemExit(0)
        self.n_lines += 1
        self.proc_sec.append(time.perf_counter() - t0)
        if ep is not None:
            self.age_sec.append(wall_now() - ep)

    def _reset_matcher(self, t_now: float) -> None:
        self.matcher = StreamingMatcher(self.lib, self.method)
        self.t_base = t_now
        self.pending = np.zeros(0, np.float32)

    def gap(self, sec: float, why: str) -> None:
        """入力の途切れ(捨てた音・再接続)。sec 秒を無音で埋めて時刻を保つ。長ければ照合器を作り直す。"""
        t_now = self.t_buffered + max(sec, 0.0)
        self.pending = np.zeros(0, np.float32)
        if sec <= 0:
            return
        if sec > 20.0:
            log(f"{why}: {sec:.1f} 秒の途切れ。照合器を作り直す")
            self._reset_matcher(t_now)
            return
        log(f"{why}: {sec:.2f} 秒を無音で埋める")
        n = int(round((t_now - self.t_pushed) * C.SR))
        try:
            if n > 0:
                self.matcher.push(np.zeros(n, np.float32))
        except Exception:
            log("無音で埋めるときに例外(照合器を作り直す):\n" + traceback.format_exc())
            self._reset_matcher(t_now)

    def load_stats(self) -> str:
        if not self.proc_sec:
            return "処理 —"
        a = np.array(self.proc_sec)
        ch = self.n_chunk / C.SR
        s = f"処理 平均 {a.mean() * 1000:.0f} ms / 最大 {a.max() * 1000:.0f} ms(塊 {ch:.2f} 秒の {a.mean() / ch * 100:.0f}%)"
        if self.age_sec:
            g = np.array(self.age_sec) * 1000
            s += f"  行を書いたときの音の古さ 平均 {g.mean():.0f} ms / 最大 {g.max():.0f} ms"
        return s


# ---------------------------------------------------------------- 入力: wav を実時間で

def run_simulate(args, eng: Engine) -> None:
    x, sr = C.read_wav(args.simulate)  # 複数チャンネルは平均
    x16 = C.to_match_sr(x, sr)
    if args.limit:
        x16 = x16[: int(args.limit * C.SR)]
    dur = len(x16) / C.SR
    log(f"--simulate: {args.simulate}({dur:.1f} 秒)を実時間で流す(音は出さない)")
    start_wall = wall_now()
    start_perf = time.perf_counter()
    n = eng.n_chunk
    i = 0
    last_stat = time.perf_counter()
    while i < len(x16):
        due = start_perf + (i + n) / C.SR  # この塊の最後のサンプルが「届く」時刻
        wait = due - time.perf_counter()
        if wait > 0:
            time.sleep(wait)
        late = time.perf_counter() - due
        if late > args.max_lag:
            # 追いつけていない: 今の時刻まで飛ばす(捨てた分は無音で埋めて時刻を保つ)
            j = int((time.perf_counter() - start_perf) * C.SR) - n
            j = min(max(j - j % n, i), len(x16) - n)
            if j > i:
                log(f"警告: 処理が {late:.2f} 秒遅れた。{(j - i) / C.SR:.1f} 秒の音を捨てて追いつく")
                eng.gap((j - i) / C.SR, "遅れ")
                i = j
        eng.feed(x16[i:i + n], lambda t: start_wall + t)
        i += n
        if time.perf_counter() - last_stat > args.stat_every:
            last_stat = time.perf_counter()
            log(f"t={eng.t_pushed:.1f}s  {eng.load_stats()}")
    log(f"--simulate 終わり: {eng.n_lines} 行。{eng.load_stats()}")


# ---------------------------------------------------------------- 入力: マイク

def list_devices(sd, hostapi: str | None) -> None:
    devs = sd.query_devices()
    print(f"PortAudio: {sd.get_portaudio_version()[1]}")
    for ha_i, ha in enumerate(sd.query_hostapis()):
        if hostapi and hostapi.lower() not in ha["name"].lower():
            continue
        print(f"\n== {ha['name']}  (既定の入力: {ha['default_input_device']})")
        for i, d in enumerate(devs):
            if d["hostapi"] != ha_i or d["max_input_channels"] <= 0:
                continue
            mark = " [既定の入力]" if i == ha["default_input_device"] else ""
            print(f"  {i:3d}: {d['name']}  (入力 {d['max_input_channels']}ch, {d['default_samplerate']:.0f} Hz){mark}")


def find_device(sd, hostapi: str, spec: str | None, prev_name: str | None, fallback_default: bool = False) -> int:
    """番号 または 名前の一部。再接続のときは前に使った名前で探し直す(番号は変わることがある)。"""
    has = sd.query_hostapis()
    ha_i = next((i for i, h in enumerate(has) if hostapi.lower() in h["name"].lower()), None)
    if ha_i is None:
        raise RuntimeError(f"ホスト API '{hostapi}' が見つからない")
    devs = sd.query_devices()
    ins = [i for i, d in enumerate(devs) if d["hostapi"] == ha_i and d["max_input_channels"] > 0]
    if prev_name is not None:
        hits = [i for i in ins if devs[i]["name"] == prev_name]
        if hits:
            return hits[0]
        if spec is not None and not spec.isdigit():
            hits = [i for i in ins if spec.lower() in devs[i]["name"].lower()]
            if hits:
                return hits[0]
        i = has[ha_i]["default_input_device"]
        if i >= 0 and fallback_default:
            log(f"警告: 入力デバイス '{prev_name}' が見つからない。既定の入力 {i}: {devs[i]['name']} を使う")
            return i
        raise RuntimeError(f"入力デバイス '{prev_name}' が見つからない")
    if spec is None:
        i = has[ha_i]["default_input_device"]
        if i < 0:
            raise RuntimeError(f"{has[ha_i]['name']} に既定の入力デバイスがない")
        return i
    if spec.isdigit():
        i = int(spec)
        if i not in ins:
            raise RuntimeError(f"デバイス {i} は {has[ha_i]['name']} の入力デバイスではない(--list-devices で確かめる)")
        return i
    hits = [i for i in ins if spec.lower() in devs[i]["name"].lower()]
    if len(hits) != 1:
        raise RuntimeError(f"'{spec}' に当たる入力デバイスが {len(hits)} 個: "
                           f"{[f'{i}: ' + devs[i]['name'] for i in hits]}。番号で指定してください")
    return hits[0]


def run_live(args, eng: Engine) -> None:
    import sounddevice as sd
    import soxr

    dev_name: str | None = None
    first = True
    fail_count = 0
    t_end = time.perf_counter() + args.duration if args.duration else None
    last_epoch_end: float | None = None  # 照合に渡し終えた音の終わりの epoch(再接続の途切れの長さに使う)
    while True:
        if t_end and time.perf_counter() > t_end:
            return
        stream = None
        try:
            if not first:
                # デバイスの抜き差しを反映するため PortAudio を初期化し直す
                try:
                    sd._terminate()
                except Exception:
                    pass
                sd._initialize()
            dev = find_device(sd, args.hostapi, args.device, dev_name,
                              fallback_default=fail_count >= args.fallback_after)
            d = sd.query_devices(dev)
            dev_name = d["name"]
            sr_in = int(args.samplerate or d["default_samplerate"])
            ch_n = int(min(d["max_input_channels"], 2))
            ch_sel = args.channel
            if ch_sel != "mean" and int(ch_sel) > ch_n:
                log(f"警告: --channel {ch_sel} がない({ch_n}ch)。1 を使う")
                ch_sel = "1"
            is_wasapi = "wasapi" in sd.query_hostapis(d["hostapi"])["name"].lower()
            extra = sd.WasapiSettings(auto_convert=True) if is_wasapi else None
            latency = args.latency if args.latency in ("high", "low") else float(args.latency)

            q: queue.Queue = queue.Queue()
            st = {"n": 0, "status": 0, "last_cb": time.perf_counter(), "off": collections.deque(maxlen=3000)}

            def cb(indata, frames, ti, status):
                w = wall_now()
                try:
                    if status:
                        st["status"] += 1
                    cur = ti.currentTime
                    adc = ti.inputBufferAdcTime
                    if cur > 0:
                        st["off"].append(w - cur)
                    if ch_sel == "mean":
                        mono = indata.mean(axis=1)
                    else:
                        mono = indata[:, int(ch_sel) - 1].copy()
                    q.put((st["n"], adc, cur, w, mono.astype(np.float32)))
                    st["n"] += frames
                    st["last_cb"] = time.perf_counter()
                except Exception:
                    pass

            stream = sd.InputStream(device=dev, channels=ch_n, samplerate=sr_in, dtype="float32",
                                    latency=latency, extra_settings=extra, callback=cb)
            stream.start()
            log(f"入力: {dev}: {dev_name}  {sr_in} Hz, {ch_n}ch, チャンネル {ch_sel}, "
                f"報告された入力の遅れ {stream.latency * 1000:.1f} ms")
            first = False
            fail_count = 0
            rs = soxr.ResampleStream(sr_in, C.SR, 1, dtype="float32", quality="HQ")
            clock = ClockModel(sr_in)
            n_seg0 = 0  # このリサンプラが始まった入力サンプル番号
            t_seg0 = eng.t_buffered  # そのときの照合の時刻
            out16 = 0  # このリサンプラが出したサンプル数
            got_any = False
            no_adc_warned = False
            last_stat = time.perf_counter()
            peak = 0.0

            def epoch_of_t(t: float) -> float | None:
                n = n_seg0 + (t - t_seg0) * sr_in
                return clock.epoch(n)

            while True:
                if t_end and time.perf_counter() > t_end:
                    return
                try:
                    item = q.get(timeout=0.2)
                except queue.Empty:
                    item = None
                if time.perf_counter() - st["last_cb"] > args.stall_sec:
                    raise RuntimeError(f"入力が {args.stall_sec:g} 秒止まった")
                if not stream.active:
                    raise RuntimeError("入力のストリームが止まった")
                if item is None:
                    continue
                items = [item]
                while True:
                    try:
                        items.append(q.get_nowait())
                    except queue.Empty:
                        break
                # 時計: ストリーム時計 → UNIX 秒(同じコールバック内で読んだ差の最小値を使う)
                off = min(st["off"]) if st["off"] else None
                for (n, adc, cur, w, _) in items:
                    if adc > 0 and off is not None:
                        clock.add(n, adc + off)
                    else:
                        if not no_adc_warned:
                            log("警告: ドライバーが ADC の時刻を返さない。コールバックの時刻で代える(精度が落ちる)")
                            no_adc_warned = True
                        clock.add(n, w)
                clock.refit()
                # 遅れ: 溜まった音が多すぎたら古いものを捨てる
                backlog = sum(len(it[4]) for it in items) / sr_in
                if backlog > args.max_lag:
                    keep = []
                    acc = 0
                    for it in reversed(items):
                        keep.append(it)
                        acc += len(it[4])
                        if acc >= eng.n_chunk / C.SR * sr_in:
                            break
                    keep.reverse()
                    n_new = keep[0][0]
                    log(f"警告: 処理が {backlog:.2f} 秒遅れた。古い音を捨てて追いつく")
                    t_new = t_seg0 + (n_new - n_seg0) / sr_in
                    eng.gap(t_new - eng.t_buffered, "遅れ")
                    rs = soxr.ResampleStream(sr_in, C.SR, 1, dtype="float32", quality="HQ")
                    n_seg0, t_seg0, out16 = n_new, eng.t_buffered, 0
                    items = keep
                elif not got_any:
                    # 再接続の後の最初の音: 前の音の終わりから途切れた分を無音で埋める
                    if last_epoch_end is not None:
                        e0 = clock.epoch(items[0][0])
                        if e0 is not None:
                            eng.gap(e0 - last_epoch_end, "再接続")
                    n_seg0, t_seg0 = items[0][0], eng.t_buffered
                got_any = True
                x = np.concatenate([it[4] for it in items])
                peak = max(peak, float(np.abs(x).max()) if len(x) else 0.0)
                y = rs.resample_chunk(x)
                out16 += len(y)
                eng.feed(y, epoch_of_t)
                last_epoch_end = epoch_of_t(eng.t_buffered)
                if time.perf_counter() - last_stat > args.stat_every:
                    last_stat = time.perf_counter()
                    log(f"t={eng.t_pushed:.1f}s  入力の最大 {20 * math.log10(peak + 1e-12):.1f} dBFS  "
                        f"{eng.load_stats()}  入力の異常 {st['status']} 回")
                    peak = 0.0
                    if eng.t_pushed > 10 and clock.fit:
                        ppm = (clock.fit[2] * sr_in - 1) * 1e6
                        log(f"  時計: 録音機器とシステム時刻の速さの違い {ppm:+.0f} ppm")
        except SystemExit:
            raise
        except KeyboardInterrupt:
            raise
        except Exception as e:
            fail_count += 1
            log(f"入力のエラー: {e}。1 秒後に再接続する({fail_count} 回目)")
            if args.debug:
                log(traceback.format_exc())
            time.sleep(1.0)
        finally:
            if stream is not None:
                try:
                    stream.abort()
                    stream.close()
                except Exception:
                    pass


# ---------------------------------------------------------------- main

def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("work", type=Path, help="作業フォルダ(library/ がある)")
    ap.add_argument("--list-devices", action="store_true", help="入力デバイスの一覧を出して終わる")
    ap.add_argument("--hostapi", default="WASAPI", help="ホスト API(既定 WASAPI。MME なども可。--list-devices では all で全部)")
    ap.add_argument("--device", help="入力デバイス(番号 または 名前の一部)。省くとホスト API の既定の入力")
    ap.add_argument("--channel", default="1", help="使うチャンネル: 1 / 2 / mean(既定 1)")
    ap.add_argument("--samplerate", type=int, help="録音のサンプリング周波数。省くとデバイスの既定")
    ap.add_argument("--latency", default="high", help="PortAudio の latency(high / low / 秒数)。既定 high")
    ap.add_argument("--simulate", type=Path, help="マイクの代わりにこの wav を実時間の速さで流す(音は出さない)")
    ap.add_argument("--limit", type=float, help="--simulate で先頭この秒数だけ流す")
    ap.add_argument("--duration", type=float, help="マイク入力をこの秒数で終える(確認用)")
    ap.add_argument("--method", default="A", choices=["A", "AB", "ABC"], help="照合の方式(既定 A = テンポのみ。軽い)")
    ap.add_argument("--chunk", type=float, default=0.5, help="照合に渡す塊の秒数(既定 0.5)")
    ap.add_argument("--max-lag", type=float, default=1.5, help="この秒数より遅れたら古い音を捨てて追いつく(既定 1.5)")
    ap.add_argument("--stall-sec", type=float, default=2.0, help="入力がこの秒数来なければ再接続する(既定 2)")
    ap.add_argument("--fallback-after", type=int, default=10,
                    help="使っていたデバイスが見つからないまま再接続がこの回数失敗したら、既定の入力に切り替える(既定 10)")
    ap.add_argument("--stat-every", type=float, default=10.0, help="状態を標準エラーに書く間隔 [秒]")
    ap.add_argument("--debug", action="store_true")
    args = ap.parse_args()

    if args.list_devices:
        import sounddevice as sd

        list_devices(sd, None if args.hostapi.lower() == "all" else args.hostapi)
        return
    if args.channel not in ("1", "2", "mean"):
        ap.error("--channel は 1 / 2 / mean")

    lib = C.load_library(args.work)
    log(f"照合データ: {len(lib.songs)} 曲、ハッシュ {len(lib.hashes)} 件、方式 {args.method}、塊 {args.chunk:g} 秒")
    missing = [s["name"] for s in lib.songs if not Path(s.get("path", "")).exists()]
    if missing:
        log(f"警告: MV のファイルが見つからない曲が {len(missing)} 曲(照合データを作り直す): {missing[:5]}")
    eng = Engine(lib, args.method, args.chunk, sys.stdout)
    try:
        if args.simulate:
            run_simulate(args, eng)
        else:
            run_live(args, eng)
    except KeyboardInterrupt:
        log("Ctrl+C で終わる")


if __name__ == "__main__":
    main()
