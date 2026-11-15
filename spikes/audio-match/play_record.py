"""テスト音声をスピーカーで鳴らしながら、マイクで同時に録音する(Windows で動かす)。

使い方(PowerShell。詳しくは README の「マイク入力の検証(002)」):
  python play_record.py --list                       # 入力・出力デバイスの一覧
  python play_record.py <テスト音声.wav> <録音.wav> --input <番号 または 名前の一部> [--limit 20]
  python play_record.py <テスト音声.wav> <録音.wav> --input <...> --dry-run   # 鳴らさずに設定だけ確かめる

- テスト音声の前後に時刻合わせの合図(チャープ 3 つ)をつけて鳴らす(mic_signal.py)。
- 録音は入力デバイスの既定のサンプリング周波数のまま、24 ビット WAV で保存する。
- 録音と同じ名前の .json に、デバイス・サンプリング周波数・合図の位置・タイムスタンプ・
  音量の統計を書く。時刻合わせ(align_recording.py、WSL 側)はこの JSON を読む。
- 既定のホスト API は WASAPI(共有モード)。Windows の「オーディオの強化」などの加工は
  共有モードでかかる(本番と同じ経路)。
- 鳴らす前に Enter を待つ(--yes で省く)。
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import platform
import queue
import sys
import threading
import time
from pathlib import Path

import numpy as np
import sounddevice as sd
import soundfile as sf

import mic_signal as MS


def hostapi_name(i: int) -> str:
    return sd.query_hostapis(i)["name"]


def list_devices(hostapi: str | None) -> None:
    devs = sd.query_devices()
    print(f"PortAudio: {sd.get_portaudio_version()[1]}")
    for ha_i, ha in enumerate(sd.query_hostapis()):
        if hostapi and hostapi.lower() not in ha["name"].lower():
            continue
        print(f"\n== {ha['name']}  (既定の入力: {ha['default_input_device']}, 既定の出力: {ha['default_output_device']})")
        for i, d in enumerate(devs):
            if d["hostapi"] != ha_i:
                continue
            kind = []
            if d["max_input_channels"] > 0:
                kind.append(f"入力 {d['max_input_channels']}ch")
            if d["max_output_channels"] > 0:
                kind.append(f"出力 {d['max_output_channels']}ch")
            mark = ""
            if i == ha["default_input_device"]:
                mark += " [既定の入力]"
            if i == ha["default_output_device"]:
                mark += " [既定の出力]"
            print(f"  {i:3d}: {d['name']}  ({', '.join(kind)}, {d['default_samplerate']:.0f} Hz){mark}")


def find_hostapi(name: str) -> int:
    for i, ha in enumerate(sd.query_hostapis()):
        if name.lower() in ha["name"].lower():
            return i
    raise SystemExit(f"ホスト API '{name}' が見つからない。--list で確かめてください")


def resolve_device(spec: str | None, ha_i: int, kind: str) -> int:
    """番号、または名前の一部(指定したホスト API の中で一意に決まるとき)。"""
    ha = sd.query_hostapis(ha_i)
    key = "max_input_channels" if kind == "input" else "max_output_channels"
    if spec is None:
        i = ha["default_input_device" if kind == "input" else "default_output_device"]
        if i < 0:
            raise SystemExit(f"{ha['name']} に既定の{kind}デバイスがない")
        return i
    if spec.isdigit():
        i = int(spec)
        d = sd.query_devices(i)
        if d[key] <= 0:
            raise SystemExit(f"デバイス {i} ({d['name']}) は {kind} に使えない")
        return i
    hits = [i for i, d in enumerate(sd.query_devices())
            if d["hostapi"] == ha_i and d[key] > 0 and spec.lower() in d["name"].lower()]
    if len(hits) != 1:
        names = [f"{i}: {sd.query_devices(i)['name']}" for i in hits]
        raise SystemExit(f"'{spec}' に当たる {ha['name']} の {kind} デバイスが {len(hits)} 個: {names}。番号で指定してください")
    return hits[0]


def dev_info(i: int) -> dict:
    d = sd.query_devices(i)
    return {"index": i, "name": d["name"], "hostapi": hostapi_name(d["hostapi"]),
            "max_input_channels": d["max_input_channels"], "max_output_channels": d["max_output_channels"],
            "default_samplerate": d["default_samplerate"],
            "default_low_input_latency": d["default_low_input_latency"],
            "default_high_input_latency": d["default_high_input_latency"],
            "default_low_output_latency": d["default_low_output_latency"],
            "default_high_output_latency": d["default_high_output_latency"]}


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("test_wav", nargs="?", type=Path, help="鳴らすテスト音声(001 の mixes/<モード>/clean.wav)")
    ap.add_argument("out_wav", nargs="?", type=Path, help="録音の保存先(.wav)。同じ名前の .json も書く")
    ap.add_argument("--list", action="store_true", help="デバイスの一覧を出して終わる")
    ap.add_argument("--hostapi", default="WASAPI", help="ホスト API(既定 WASAPI。MME なども可)")
    ap.add_argument("--input", help="入力デバイス(番号 または 名前の一部)。省くとホスト API の既定")
    ap.add_argument("--output", help="出力デバイス(番号 または 名前の一部)。省くとホスト API の既定")
    ap.add_argument("--samplerate", type=int, help="録音のサンプリング周波数。省くと入力デバイスの既定")
    ap.add_argument("--channels", type=int, help="録音のチャンネル数。省くと min(デバイスの最大, 2)")
    ap.add_argument("--latency", default="high", help="PortAudio の latency(high / low / 秒数)。既定 high")
    ap.add_argument("--preroll", type=float, default=2.0, help="鳴らし始める前に録る秒数(部屋の雑音の測定)")
    ap.add_argument("--postroll", type=float, default=2.0, help="鳴らし終えた後に録る秒数")
    ap.add_argument("--limit", type=float, help="テスト音声の先頭この秒数だけ鳴らす(音量の確認用)")
    ap.add_argument("--gain-db", type=float, default=0.0, help="テスト音声と合図にかける音量 [dB](既定 0、上げる方向は非推奨)")
    ap.add_argument("--note", default="", help="条件のメモ(マイクの位置、オーディオの強化のオン/オフなど)。JSON に残る")
    ap.add_argument("--dry-run", action="store_true", help="デバイスと音を準備して計画を表示するだけ。鳴らさない・録らない")
    ap.add_argument("--yes", action="store_true", help="開始前の確認(Enter)を省く")
    ap.add_argument("--force", action="store_true", help="録音ファイルが既にあっても上書きする")
    args = ap.parse_args()

    if args.list:
        list_devices(None if args.hostapi.lower() == "all" else args.hostapi)
        return
    if args.test_wav is None or args.out_wav is None:
        ap.error("テスト音声と録音の保存先を指定してください(一覧は --list)")
    if args.out_wav.suffix.lower() != ".wav":
        ap.error("録音の保存先は .wav にしてください")
    meta_path = args.out_wav.with_suffix(".json")
    if not args.force and not args.dry_run and (args.out_wav.exists() or meta_path.exists()):
        raise SystemExit(f"{args.out_wav} または {meta_path} が既にある。別の名前にするか --force")
    if not args.test_wav.exists():
        raise SystemExit(f"テスト音声がない: {args.test_wav}")

    ha_i = find_hostapi(args.hostapi)
    in_i = resolve_device(args.input, ha_i, "input")
    out_i = resolve_device(args.output, ha_i, "output")
    in_d, out_d = sd.query_devices(in_i), sd.query_devices(out_i)
    sr_in = int(args.samplerate or in_d["default_samplerate"])
    ch_in = int(args.channels or min(in_d["max_input_channels"], 2))
    latency = args.latency if args.latency in ("high", "low") else float(args.latency)
    is_wasapi = "wasapi" in hostapi_name(ha_i).lower()
    extra = sd.WasapiSettings(auto_convert=True) if is_wasapi else None

    x, sr_play = sf.read(str(args.test_wav), dtype="float32", always_2d=True)
    play, layout = MS.build_playback(x, sr_play, limit=args.limit, gain_db=args.gain_db)
    if play.shape[1] == 1 and out_d["max_output_channels"] >= 2:
        play = np.repeat(play, 2, axis=1)  # モノラルのテスト音声は左右の両方から鳴らす
    peak_play = float(np.abs(play).max())
    dur_play = len(play) / sr_play
    total_rec = args.preroll + dur_play + args.postroll

    sd.check_input_settings(device=in_i, channels=ch_in, samplerate=sr_in, dtype="float32", extra_settings=extra)
    sd.check_output_settings(device=out_i, channels=play.shape[1], samplerate=sr_play, dtype="float32",
                             extra_settings=extra)

    print(f"ホスト API : {hostapi_name(ha_i)}")
    print(f"入力       : {in_i}: {in_d['name']}  {sr_in} Hz, {ch_in}ch(デバイスの既定 {in_d['default_samplerate']:.0f} Hz)")
    print(f"出力       : {out_i}: {out_d['name']}  {sr_play} Hz, {play.shape[1]}ch(デバイスの既定 {out_d['default_samplerate']:.0f} Hz)")
    print(f"テスト音声 : {args.test_wav}  {len(x) / sr_play:.1f} 秒" + (f"(先頭 {args.limit:g} 秒だけ鳴らす)" if args.limit else ""))
    print(f"鳴らす長さ : {dur_play:.1f} 秒(合図込み)。録音は約 {total_rec:.0f} 秒 ≒ {total_rec / 60:.1f} 分")
    print(f"音の最大値 : {peak_play:.3f}(フルスケール 1.0、音量 {args.gain_db:+.1f} dB)")
    print(f"保存先     : {args.out_wav}(+ {meta_path.name})")
    if args.note:
        print(f"メモ       : {args.note}")
    if peak_play >= 1.0:
        print("注意: 鳴らす音がフルスケールを超えている。--gain-db を下げてください")
    if args.dry_run:
        print("--dry-run: ここで終わる(鳴らしていない・録っていない)")
        return
    if not args.yes:
        input("スピーカーの音量を確かめてから Enter で開始(やめるときは Ctrl+C)... ")

    args.out_wav.parent.mkdir(parents=True, exist_ok=True)
    q: queue.Queue = queue.Queue()
    st = {"in_frames": 0, "in_first": None, "in_status": [], "out_first": None, "out_status": [],
          "out_pos": 0, "peak": 0.0, "clip": 0}
    done = threading.Event()

    def in_cb(indata, frames, t, status):
        if st["in_first"] is None:
            st["in_first"] = {"adc": t.inputBufferAdcTime, "current": t.currentTime, "frames_before": st["in_frames"],
                              "perf": time.perf_counter()}
        if status:
            st["in_status"].append({"frame": st["in_frames"], "status": str(status)})
        q.put(indata.copy())
        st["in_frames"] += frames

    def out_cb(outdata, frames, t, status):
        if st["out_first"] is None:
            st["out_first"] = {"dac": t.outputBufferDacTime, "current": t.currentTime, "perf": time.perf_counter(),
                               "in_frames_at_first_out_cb": st["in_frames"]}
        if status:
            st["out_status"].append({"pos": st["out_pos"], "status": str(status)})
        p = st["out_pos"]
        n = min(frames, len(play) - p)
        outdata[:n] = play[p:p + n]
        outdata[n:] = 0
        st["out_pos"] = p + n
        if p + n >= len(play):
            raise sd.CallbackStop

    def writer(f: sf.SoundFile):
        while True:
            b = q.get()
            if b is None:
                return
            a = np.abs(b)
            st["peak"] = max(st["peak"], float(a.max()))
            st["clip"] += int((a >= 0.999).sum())
            f.write(b)

    started = dt.datetime.now().astimezone().isoformat(timespec="seconds")
    with sf.SoundFile(str(args.out_wav), "w", samplerate=sr_in, channels=ch_in, subtype="PCM_24") as f:
        wt = threading.Thread(target=writer, args=(f,), daemon=True)
        wt.start()
        ist = sd.InputStream(device=in_i, channels=ch_in, samplerate=sr_in, dtype="float32", latency=latency,
                             extra_settings=extra, callback=in_cb)
        ost = sd.OutputStream(device=out_i, channels=play.shape[1], samplerate=sr_play, dtype="float32",
                              latency=latency, extra_settings=extra, callback=out_cb, finished_callback=done.set)
        try:
            with ist:
                time.sleep(args.preroll)
                out_start = {"in_frames": st["in_frames"], "in_stream_time": ist.time, "perf": time.perf_counter()}
                with ost:
                    print(f"再生中…(約 {dur_play:.0f} 秒。Ctrl+C で中止)")
                    t0 = time.perf_counter()
                    while not done.wait(1.0):
                        el = time.perf_counter() - t0
                        print(f"\r  {el:6.0f} / {dur_play:.0f} 秒  入力の最大 {20 * np.log10(st['peak'] + 1e-12):6.1f} dBFS"
                              f"  クリップ {st['clip']}", end="", flush=True)
                    print()
                    out_latency = ost.latency
                time.sleep(args.postroll)
                in_latency = ist.latency
        finally:
            q.put(None)
            wt.join()

    peak_db = 20 * np.log10(st["peak"] + 1e-12)
    meta = {
        "tool": "play_record.py", "version": 1, "started": started,
        "test_wav": str(args.test_wav), "test_wav_sha256": sha256(args.test_wav),
        "test_wav_sr": sr_play, "test_wav_sec": len(x) / sr_play,
        "rec_wav": str(args.out_wav), "note": args.note, "args": vars(args) | {"test_wav": str(args.test_wav),
                                                                               "out_wav": str(args.out_wav)},
        "layout": layout,
        "hostapi": hostapi_name(ha_i),
        "input_device": dev_info(in_i), "output_device": dev_info(out_i),
        "sr_in": sr_in, "channels_in": ch_in, "sr_out_stream": sr_play, "wasapi_auto_convert": bool(extra),
        "latency_setting": args.latency, "input_latency_reported": in_latency, "output_latency_reported": out_latency,
        "preroll": args.preroll, "postroll": args.postroll,
        "in_frames_total": st["in_frames"], "out_start": out_start,
        "in_first_callback": st["in_first"], "out_first_callback": st["out_first"],
        "in_status": st["in_status"][:100], "in_status_count": len(st["in_status"]),
        "out_status": st["out_status"][:100], "out_status_count": len(st["out_status"]),
        "rec_peak": st["peak"], "rec_peak_dbfs": peak_db, "rec_clip_samples": st["clip"],
        "python": sys.version, "platform": platform.platform(),
        "sounddevice": sd.__version__, "portaudio": sd.get_portaudio_version()[1], "soundfile": sf.__version__,
    }
    meta_path.write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"保存した: {args.out_wav}({st['in_frames'] / sr_in:.1f} 秒)と {meta_path.name}")
    print(f"入力の最大 {peak_db:.1f} dBFS、クリップしたサンプル {st['clip']}、"
          f"入力の取りこぼし {len(st['in_status'])} 回、出力の途切れ {len(st['out_status'])} 回")
    if peak_db < -40:
        print("注意: 録音がかなり小さい(最大 -40 dBFS 未満)。マイクの位置や音量を見直してください")
    if st["clip"] > 0:
        print("注意: 録音がクリップしている(条件「大きめ」でなければ音量を下げてください)")
    if st["in_status"] or st["out_status"]:
        print("注意: 音の取りこぼし・途切れがあった。時刻合わせの残差を確かめます(WSL 側)")


if __name__ == "__main__":
    main()
