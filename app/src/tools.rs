//! 補助の実行ファイル(照合データ作成、入力デバイス一覧、サムネイル、ファイル選択)を裏で動かす。
use crate::bg::{self, Bg, LibEvent};
use crate::engine::hidden;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// build_library の終了コード: MV が見つからないので照合データを書かなかった
const EXIT_MISSING: i32 = 3;

/// 照合データを out_dir に作り、できたら install に差し替える(None なら差し替えずに捨てる)。
/// reuse があれば、変わっていない MV は前の照合データを使い回す。list は動画のパスを 1 行ずつ書いた .txt
pub fn build_library(builder: PathBuf, ffmpeg: PathBuf, list: PathBuf, total: usize, reuse: Option<PathBuf>, out_dir: PathBuf, install: Option<PathBuf>) {
    std::thread::spawn(move || {
        bg::send(Bg::Library(LibEvent::Started { total }));
        if !builder.is_file() {
            bg::send(Bg::Library(LibEvent::Finished { ok: false, missing: false, message: format!("見つかりません: {}", builder.display()) }));
            return;
        }
        let _ = std::fs::remove_dir_all(&out_dir);
        let run = |json: bool| -> (Option<i32>, usize, String) {
            let mut c = Command::new(&builder);
            c.arg(&list).arg(&out_dir);
            if let Some(d) = &reuse {
                c.arg("--reuse").arg(d);
            }
            if json {
                c.arg("--json");
            }
            c.env("FFMPEG", &ffmpeg).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut child = match hidden(&mut c).spawn() {
                Ok(ch) => ch,
                Err(e) => return (None, 0, e.to_string()),
            };
            let mut err = child.stderr.take().unwrap();
            let et = std::thread::spawn(move || {
                let mut s = Vec::new();
                let _ = err.read_to_end(&mut s);
                String::from_utf8_lossy(&s).into_owned()
            });
            let mut n = 0;
            for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                    if let Some(f) = v.get("file").and_then(|x| x.as_str()) {
                        n += 1;
                        bg::send(Bg::Library(LibEvent::Item {
                            file: f.to_string(),
                            status: v.get("status").and_then(|x| x.as_str()).unwrap_or("done").to_string(),
                            error: v.get("error").and_then(|x| x.as_str()).map(|s| s.to_string()),
                        }));
                    }
                }
            }
            let code = child.wait().ok().and_then(|s| s.code());
            let e = et.join().unwrap_or_default();
            let last = e.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
            (code, n, last)
        };
        let (mut code, n, mut msg) = run(true);
        if code != Some(0) && n == 0 {
            // --json を知らない古い版
            let r = run(false);
            code = r.0;
            msg = r.2;
        }
        let mut ok = code == Some(0);
        if ok {
            match &install {
                Some(dst) => {
                    if let Err(e) = swap_dir(&out_dir, dst) {
                        ok = false;
                        msg = format!("照合データを差し替えられません: {e}");
                    }
                }
                None => {
                    let _ = std::fs::remove_dir_all(&out_dir);
                }
            }
        }
        bg::send(Bg::Library(LibEvent::Finished { ok, missing: code == Some(EXIT_MISSING), message: msg }));
    });
}

/// 照合データを new のものに差し替える。失敗したら、前の照合データに戻して Err を返す。
///
/// Windows では、照合の側が pairs.bin を開いている間、それが入ったフォルダの名前を変えられない。
/// 開いているファイルそのものの名前は変えられるので、フォルダは残してファイルを 1 つずつ移す。
/// ウイルス対策ソフトなどが一時的に開いていて失敗することもあるので、少し待ってやり直す
fn swap_dir(new: &Path, dst: &Path) -> std::io::Result<()> {
    let mut old = dst.as_os_str().to_owned();
    old.push(".old");
    let old = PathBuf::from(old);
    let mut last = Ok(());
    for _ in 0..40 {
        last = try_swap(new, dst, &old);
        if last.is_ok() {
            // 照合の側が前の pairs.bin をまだ開いていて消せないときは、次の差し替えで消す
            let _ = std::fs::remove_dir_all(&old);
            let _ = std::fs::remove_dir_all(new);
            break;
        }
        // 前のファイルを戻し切れなかった。やり直すと new と混ざるので、old に残したまま終わる(次の差し替えで戻す)
        if stranded(dst, &old) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    last
}

/// 前の照合データが old にしかない(songs.json は最初に外して最後に戻すので、これだけ見ればよい)
fn stranded(dst: &Path, old: &Path) -> bool {
    !dst.join("songs.json").exists() && old.join("songs.json").exists()
}

fn try_swap(new: &Path, dst: &Path, old: &Path) -> std::io::Result<()> {
    if stranded(dst, old) {
        let mut back = names(old)?;
        back.sort_by_key(|n| n == "songs.json");
        for n in back {
            std::fs::rename(old.join(&n), dst.join(&n))?;
        }
    }
    if old.exists() {
        std::fs::remove_dir_all(old)?;
    }
    std::fs::create_dir_all(old)?;
    std::fs::create_dir_all(dst)?;
    // 照合の側は songs.json で差し替えに気づくので、最初に外して最後に置く
    let is_list = |n: &std::ffi::OsString| n == "songs.json";
    let mut out = names(dst)?;
    out.sort_by_key(|n| !is_list(n));
    let mut put = names(new)?;
    put.sort_by_key(is_list);
    let moves = out.iter().map(|n| (dst.join(n), old.join(n))).chain(put.iter().map(|n| (new.join(n), dst.join(n))));
    let mut done = Vec::new();
    for (from, to) in moves {
        if let Err(e) = std::fs::rename(&from, &to) {
            for (from, to) in done.iter().rev() {
                let mut n = 0;
                while let Err(e) = std::fs::rename(to, from) {
                    n += 1;
                    if n == 20 {
                        return Err(e);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            return Err(e);
        }
        done.push((from, to));
    }
    Ok(())
}

fn names(dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
    std::fs::read_dir(dir)?.map(|e| e.map(|e| e.file_name())).collect()
}

/// 照合データに入っている MV の一覧(songs.json の path)
pub fn library_files(lib: &Path) -> Vec<String> {
    let Ok(s) = std::fs::read_to_string(lib.join("songs.json")) else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    let arr = v.as_array().cloned().or_else(|| v.get("songs").and_then(|x| x.as_array()).cloned()).unwrap_or_default();
    arr.iter().filter_map(|x| x.get("path").and_then(|p| p.as_str()).map(|p| p.to_string())).collect()
}

/// 音声入力の機器(matcher-live --list-devices の 1 行)
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub name: String,
    pub default: bool,
}

/// 一覧を取る。--json を知らない古い版は、人向けの表示(「  4: 名前  (2ch, …) [既定の入力]」)から読む
pub fn list_devices(matcher: PathBuf) {
    std::thread::spawn(move || {
        let run = |json: bool| -> Result<String, String> {
            let mut c = Command::new(&matcher);
            c.arg("--list-devices");
            if json {
                c.arg("--json");
            }
            c.stdin(Stdio::null()).stderr(Stdio::null());
            hidden(&mut c).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).map_err(|e| e.to_string())
        };
        let res = run(true).map(|out| {
            let mut v = parse_devices_json(&out);
            if v.is_empty() {
                v = run(false).map(|o| parse_devices_text(&o)).unwrap_or_default();
            }
            v
        });
        bg::send(Bg::Devices(res));
    });
}

pub fn parse_devices_json(out: &str) -> Vec<Device> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .filter_map(|v| {
            Some(Device {
                name: v.get("name")?.as_str()?.to_string(),
                default: v.get("default").and_then(|x| x.as_bool()).unwrap_or(false),
            })
        })
        .collect()
}

pub fn parse_devices_text(out: &str) -> Vec<Device> {
    out.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (num, rest) = l.split_once(':')?;
            num.trim().parse::<usize>().ok()?;
            let default = rest.contains("[既定の入力]");
            let name = rest.rsplit_once("  (").map(|(n, _)| n).unwrap_or(rest).trim().to_string();
            Some(Device { name, default })
        })
        .collect()
}

/// 照合の側のログ(matcher.log)から、いま使っている入力の名前と、既定の入力に落ちたかを読む
pub fn input_from_log(log: &Path, since: std::time::SystemTime) -> Option<(String, bool)> {
    let m = std::fs::metadata(log).ok()?;
    if m.modified().ok()? < since {
        return None;
    }
    let mut f = std::fs::File::open(log).ok()?;
    let len = m.len();
    // 先頭の数 KB に入力の行がある(再接続したときは後ろにも出る)
    let mut head = vec![0u8; len.min(16 * 1024) as usize];
    f.read_exact(&mut head).ok()?;
    let mut text = String::from_utf8_lossy(&head).into_owned();
    if len > 16 * 1024 {
        use std::io::{Seek, SeekFrom};
        let start = len.saturating_sub(16 * 1024).max(16 * 1024);
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let mut tail = Vec::new();
            let _ = f.read_to_end(&mut tail);
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&tail));
        }
    }
    let mut name = None;
    let mut fell = false;
    for l in text.lines() {
        let body = l.split_once("] ").map(|(_, b)| b).unwrap_or(l);
        if let Some(r) = body.strip_prefix("入力: ") {
            name = Some(r.split("  ").next().unwrap_or(r).trim().to_string());
        } else if body.starts_with("警告:") && body.contains("既定の入力") {
            fell = true;
        }
    }
    name.map(|n| (n, fell))
}

/// PowerShell のダイアログ(新しいソフトを入れずに済ませる)
#[cfg(windows)]
fn picker(purpose: &str, folder: bool, start: &str) -> Command {
    let start = start.replace('\'', "''");
    let script = if folder {
        format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.FolderBrowserDialog; \
             if('{start}' -and (Test-Path '{start}')){{$d.SelectedPath='{start}'}}; \
             $t=New-Object System.Windows.Forms.Form -Property @{{TopMost=$true}}; \
             if($d.ShowDialog($t) -eq 'OK'){{[Console]::OutputEncoding=[Text.Encoding]::UTF8; $d.SelectedPath}}"
        )
    } else {
        let filter = if purpose.starts_with("clips:") {
            "動画と画像|*.mp4;*.mkv;*.mov;*.webm;*.avi;*.m4v;*.png;*.jpg;*.jpeg;*.webp;*.bmp|動画|*.mp4;*.mkv;*.mov;*.webm;*.avi;*.m4v|画像|*.png;*.jpg;*.jpeg;*.webp;*.bmp|すべて|*.*"
        } else {
            "セット|*.json|すべて|*.*"
        };
        format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect=$true; \
             $d.Filter='{filter}'; \
             if('{start}' -and (Test-Path '{start}')){{$d.InitialDirectory='{start}'}}; \
             $t=New-Object System.Windows.Forms.Form -Property @{{TopMost=$true}}; \
             if($d.ShowDialog($t) -eq 'OK'){{[Console]::OutputEncoding=[Text.Encoding]::UTF8; $d.FileNames}}"
        )
    };
    let mut c = Command::new("powershell.exe");
    c.args(["-NoProfile", "-STA", "-Command", &script]).stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// AppleScript のダイアログ。キャンセルすると osascript は何も出さずに終わる
#[cfg(not(windows))]
fn picker(purpose: &str, folder: bool, start: &str) -> Command {
    const SCRIPT: &str = r#"on run argv
    set startDir to item 1 of argv
    set pickKind to item 2 of argv
    if startDir is "" then set startDir to POSIX path of (path to home folder)
    set startAt to POSIX file startDir
    activate
    if pickKind is "folder" then
        set picked to {choose folder default location startAt}
    else if pickKind is "clips" then
        set picked to choose file of type {"public.movie", "public.image", "mkv", "webm", "avi"} default location startAt with multiple selections allowed
    else
        set picked to choose file of type {"json"} default location startAt with multiple selections allowed
    end if
    set out to ""
    repeat with f in picked
        set out to out & POSIX path of f & linefeed
    end repeat
    return out
end run"#;
    let kind = if folder {
        "folder"
    } else if purpose.starts_with("clips:") {
        "clips"
    } else {
        "set"
    };
    // ないフォルダーを渡すとダイアログが開かずに失敗する
    let start = if Path::new(start).is_dir() { start } else { "" };
    let mut c = Command::new("/usr/bin/osascript");
    c.args(["-e", SCRIPT, start, kind]).stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// OS のダイアログでフォルダ・ファイルを選ぶ
pub fn pick(purpose: &str, folder: bool, start: &str) {
    let purpose = purpose.to_string();
    let mut c = picker(&purpose, folder, start);
    std::thread::spawn(move || {
        let paths = hidden(&mut c)
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(|l| l.trim().trim_start_matches('\u{feff}'))
                    .filter(|l| !l.is_empty())
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        bg::send(Bg::Picked { purpose, paths });
    });
}

pub const THUMB_W: u32 = 144;
pub const THUMB_H: u32 = 81;

/// ffmpeg で1枚取り出す(RGBA、144×81)
pub fn thumbnail(ffmpeg: PathBuf, file: String) {
    std::thread::spawn(move || {
        let vf = format!(
            "scale={THUMB_W}:{THUMB_H}:force_original_aspect_ratio=decrease,pad={THUMB_W}:{THUMB_H}:(ow-iw)/2:(oh-ih)/2"
        );
        let try_at = |ss: &str| -> Option<Vec<u8>> {
            let mut c = Command::new(&ffmpeg);
            c.args(["-v", "error", "-ss", ss, "-i", &file, "-frames:v", "1", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .stdin(Stdio::null())
                .stderr(Stdio::null());
            let o = hidden(&mut c).output().ok()?;
            (o.stdout.len() == (THUMB_W * THUMB_H * 4) as usize).then_some(o.stdout)
        };
        // 静止画は頭の 1 枚だけ(3 秒の位置はない)
        let rgba = if crate::config::is_image(&file) { try_at("0") } else { try_at("3").or_else(|| try_at("0")) };
        if let Some(rgba) = rgba {
            bg::send(Bg::Thumb { file, w: THUMB_W, h: THUMB_H, rgba });
        }
    });
}

/// 出力プレビュー(段階3)。--preview-port に接続し、縮小画像を受け取る。
/// 011:受け取る頻度は操作画面の状態と設定で決め(`pace::preview_fps`)、変わったら {"fps":N} の行をエンジンに送る。
/// 古いエンジン(行を読まない)からは 1 秒に 10 枚届くので、こちらで間引く。0 のときは受け取ったものを捨てる
pub fn preview() {
    use std::io::Write;
    std::thread::spawn(move || loop {
        let port = crate::engine::PREVIEW_PORT.load(std::sync::atomic::Ordering::Relaxed);
        if port == 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        if let Ok(s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)) {
            // 頻度の行を送る(読み取りの合間に、変わったときだけ)
            let mut wr = s.try_clone().ok();
            let mut sent_fps: Option<u32> = None;
            let send_fps = |wr: &mut Option<std::net::TcpStream>, sent: &mut Option<u32>| {
                let want = crate::pace::preview_fps();
                if *sent != Some(want) {
                    if let Some(w) = wr.as_mut() {
                        let _ = writeln!(w, "{{\"fps\":{want}}}");
                        let _ = w.flush();
                    }
                    *sent = Some(want);
                }
                want
            };
            send_fps(&mut wr, &mut sent_fps);
            // 受け取りが止まっても(頻度 0)頻度の変化に気づけるよう、読み取りは時間を区切る
            let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(250)));
            let mut r = BufReader::new(s);
            let mut last_pub: Option<std::time::Instant> = None;
            let mut hdr = [0u8; 8];
            let mut got = 0usize;
            'conn: loop {
                let want = send_fps(&mut wr, &mut sent_fps);
                // 8 バイトの頭(時間切れなら頻度を見直して続ける)
                while got < 8 {
                    match r.read(&mut hdr[got..]) {
                        Ok(0) => break 'conn,
                        Ok(n) => got += n,
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue 'conn,
                        Err(_) => break 'conn,
                    }
                }
                got = 0;
                let w = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
                let h = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                if w == 0 || h == 0 || w > 4096 || h > 4096 {
                    break;
                }
                let mut px = vec![0u8; (w * h * 4) as usize];
                let mut off = 0;
                while off < px.len() {
                    match r.read(&mut px[off..]) {
                        Ok(0) => break 'conn,
                        Ok(n) => off += n,
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                        Err(_) => break 'conn,
                    }
                }
                // 頻度より速く届いたら捨てる(古いエンジン)。0 なら全部捨てる
                let due = want > 0 && last_pub.is_none_or(|t| t.elapsed().as_secs_f64() >= 0.9 / want as f64);
                if !due {
                    crate::perf::PREVIEW_SKIPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                last_pub = Some(std::time::Instant::now());
                bg::send(Bg::Preview { w, h, rgba: px });
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        for (n, s) in files {
            std::fs::write(dir.join(n), s).unwrap();
        }
    }

    fn read(dir: &Path) -> Vec<(String, String)> {
        let mut v: Vec<_> = names(dir).unwrap().into_iter().map(|n| (n.to_string_lossy().into_owned(), std::fs::read_to_string(dir.join(&n)).unwrap())).collect();
        v.sort();
        v
    }

    #[test]
    fn swaps_while_pairs_is_open_and_restores_on_failure() {
        let root = std::env::temp_dir().join(format!("swap-test-{}", std::process::id()));
        let (dst, new) = (root.join("library"), root.join("library.new"));
        write(&dst, &[("songs.json", "1"), ("fingerprints.bin", "1"), ("pairs.bin", "1")]);
        let before = read(&dst);
        write(&new, &[("songs.json", "2"), ("fingerprints.bin", "2")]);
        // 前のファイルを外したあとで、新しいファイルを移せない
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |m| std::fs::set_permissions(&new, std::fs::Permissions::from_mode(m)).unwrap();
            mode(0o555);
            assert!(try_swap(&new, &dst, &root.join("library.old")).is_err());
            mode(0o755);
            assert_eq!(read(&dst), before);
        }

        // 前の差し替えで戻し切れなかった照合データは、消さずに戻してから始める
        let old = root.join("library.old");
        std::fs::create_dir_all(&old).unwrap();
        for n in ["songs.json", "fingerprints.bin"] {
            std::fs::rename(dst.join(n), old.join(n)).unwrap();
        }
        assert!(try_swap(&root.join("none"), &dst, &old).is_err());
        assert_eq!(read(&dst), before);

        // 照合の側と同じ開き方で、前の pairs.bin を開いたまま差し替える
        let mut open = std::fs::File::open(dst.join("pairs.bin")).unwrap();
        swap_dir(&new, &dst).unwrap();
        assert_eq!(read(&dst), [("fingerprints.bin".into(), "2".into()), ("songs.json".into(), "2".into())]);
        let mut s = String::new();
        open.read_to_string(&mut s).unwrap();
        assert_eq!(s, "1", "開いていたファイルは前の中身のまま読める");
        assert!(!new.exists());
        drop(open);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
