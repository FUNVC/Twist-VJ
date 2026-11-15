//! 補助の実行ファイル(照合データ作成、入力デバイス一覧、サムネイル、ファイル選択)を裏で動かす。
use crate::bg::{self, Bg, LibEvent};
use crate::engine::hidden;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 照合データを作る。出来たら tmp → 本番の場所に差し替える(差し替えはエンジンを止めてから UI が行う)
pub fn build_library(builder: PathBuf, ffmpeg: PathBuf, mv_dir: String, out_dir: PathBuf) {
    std::thread::spawn(move || {
        let total = crate::config::list_videos(&mv_dir).len();
        bg::send(Bg::Library(LibEvent::Started { total }));
        if !builder.is_file() {
            bg::send(Bg::Library(LibEvent::Finished { ok: false, message: format!("見つかりません: {}", builder.display()) }));
            return;
        }
        let _ = std::fs::remove_dir_all(&out_dir);
        let run = |json: bool| -> (bool, usize, String) {
            let mut c = Command::new(&builder);
            c.arg(&mv_dir).arg(&out_dir);
            if json {
                c.arg("--json");
            }
            c.env("FFMPEG", &ffmpeg).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut child = match hidden(&mut c).spawn() {
                Ok(ch) => ch,
                Err(e) => return (false, 0, e.to_string()),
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
            let ok = child.wait().map(|s| s.success()).unwrap_or(false);
            let e = et.join().unwrap_or_default();
            let last = e.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
            (ok, n, last)
        };
        let (mut ok, n, mut msg) = run(true);
        if !ok && n == 0 {
            // --json を知らない古い版
            let r = run(false);
            ok = r.0;
            msg = r.2;
        }
        bg::send(Bg::Library(LibEvent::Finished { ok, message: msg }));
    });
}

/// 照合データに入っている MV の一覧(songs.json の path)
pub fn library_files(lib: &Path) -> Vec<String> {
    let Ok(s) = std::fs::read_to_string(lib.join("songs.json")) else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return vec![] };
    let arr = v.as_array().cloned().or_else(|| v.get("songs").and_then(|x| x.as_array()).cloned()).unwrap_or_default();
    arr.iter().filter_map(|x| x.get("path").and_then(|p| p.as_str()).map(|p| p.to_string())).collect()
}

pub fn list_devices(matcher: PathBuf) {
    std::thread::spawn(move || {
        let mut c = Command::new(&matcher);
        c.arg("--list-devices").stdin(Stdio::null()).stderr(Stdio::null());
        let out = hidden(&mut c).output();
        let list = match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.trim_start().chars().next().is_some_and(|c| c.is_ascii_digit()))
                .map(|l| l.trim().to_string())
                .collect(),
            Err(e) => vec![format!("(一覧を取れません: {e})")],
        };
        bg::send(Bg::Devices(list));
    });
}

/// PowerShell のダイアログでフォルダ・ファイルを選ぶ(新しいソフトを入れずに済ませる)
pub fn pick(purpose: &str, folder: bool, start: &str) {
    let purpose = purpose.to_string();
    let start = start.replace('\'', "''");
    std::thread::spawn(move || {
        let script = if folder {
            format!(
                "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.FolderBrowserDialog; \
                 if('{start}' -and (Test-Path '{start}')){{$d.SelectedPath='{start}'}}; \
                 $t=New-Object System.Windows.Forms.Form -Property @{{TopMost=$true}}; \
                 if($d.ShowDialog($t) -eq 'OK'){{[Console]::OutputEncoding=[Text.Encoding]::UTF8; $d.SelectedPath}}"
            )
        } else {
            format!(
                "Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect=$true; \
                 $d.Filter='動画|*.mp4;*.mkv;*.mov;*.webm;*.avi;*.m4v|すべて|*.*'; \
                 if('{start}' -and (Test-Path '{start}')){{$d.InitialDirectory='{start}'}}; \
                 $t=New-Object System.Windows.Forms.Form -Property @{{TopMost=$true}}; \
                 if($d.ShowDialog($t) -eq 'OK'){{[Console]::OutputEncoding=[Text.Encoding]::UTF8; $d.FileNames}}"
            )
        };
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-STA", "-Command", &script]).stdin(Stdio::null()).stderr(Stdio::null());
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
        if let Some(rgba) = try_at("3").or_else(|| try_at("0")) {
            bg::send(Bg::Thumb { file, w: THUMB_W, h: THUMB_H, rgba });
        }
    });
}

/// 出力プレビュー(段階3)。--preview-port に接続し、縮小画像を受け取る
pub fn preview() {
    std::thread::spawn(move || loop {
        let port = crate::engine::PREVIEW_PORT.load(std::sync::atomic::Ordering::Relaxed);
        if port == 0 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        if let Ok(s) = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_millis(300)) {
            let mut r = BufReader::new(s);
            loop {
                let mut hdr = [0u8; 8];
                if r.read_exact(&mut hdr).is_err() {
                    break;
                }
                let w = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
                let h = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
                if w == 0 || h == 0 || w > 4096 || h > 4096 {
                    break;
                }
                let mut px = vec![0u8; (w * h * 4) as usize];
                if r.read_exact(&mut px).is_err() {
                    break;
                }
                bg::send(Bg::Preview { w, h, rgba: px });
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
}
