//! examples/ の共通部品: 音声ファイルの読み込み(wav は hound、ほかは ffmpeg.exe)、JSON の文字列、引数。
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

use matcher::dsp::resample;
use matcher::SR;

/// ffmpeg の実行ファイル(環境変数 FFMPEG があればそれ、なければ PATH の ffmpeg)
pub fn ffmpeg_exe() -> String {
    std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".to_string())
}

/// 任意の音声・動画ファイルから 16 kHz モノラルを ffmpeg で取り出す
pub fn load_ffmpeg_16k(path: &Path) -> Result<Vec<f32>, String> {
    let out = Command::new(ffmpeg_exe())
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", &SR.to_string(), "-f", "f32le", "-"])
        .output()
        .map_err(|e| format!("ffmpeg を起動できない({}): {e}", ffmpeg_exe()))?;
    if !out.status.success() {
        return Err(format!("ffmpeg が失敗: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

/// wav を読む(複数チャンネルは平均)。戻り値 (モノラル, サンプリング周波数)
pub fn read_wav_mono(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let mut r = hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    let inter: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap_or(0) as f32 * scale).collect()
        }
    };
    let mono = inter
        .chunks_exact(ch)
        .map(|f| if ch == 1 { f[0] } else { f.iter().sum::<f32>() / ch as f32 })
        .collect();
    Ok((mono, spec.sample_rate))
}

/// テスト音声を 16 kHz モノラルで読む。
/// - `.f32`: 16 kHz モノラルの f32le(Python の to_match_sr の出力をそのまま渡して突き合わせる用)
/// - `.wav`: hound で読み、resample_poly と同じ式で 16 kHz にする(Python の run_match.py と同じ)
/// - そのほか: ffmpeg で 16 kHz にする
pub fn load_input_16k(path: &Path) -> Result<Vec<f32>, String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "f32" => {
            let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(b.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
        }
        "wav" => {
            let (x, sr) = read_wav_mono(path)?;
            Ok(resample(&x, sr, SR))
        }
        _ => load_ffmpeg_16k(path),
    }
}

/// JSON の文字列(ASCII だけで書く。Python の json.dumps(ensure_ascii=True) と同じ)
pub fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    o.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// 小数 d 桁に丸めた数(JSON 用)
pub fn num(x: f64, d: i32) -> String {
    if !x.is_finite() {
        return "null".into();
    }
    let p = 10f64.powi(d);
    let v = (x * p).round() / p;
    let s = format!("{v}");
    if s.contains('.') || s.contains('e') { s } else { format!("{s}.0") }
}

/// 簡単な引数: 位置引数と --名前 値 / --フラグ
pub struct Args {
    pub pos: Vec<String>,
    pub opts: Vec<(String, Option<String>)>,
}

impl Args {
    /// flags: 値を取らない --名前 の一覧
    pub fn parse(flags: &[&str]) -> Args {
        let mut pos = Vec::new();
        let mut opts = Vec::new();
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            if let Some(name) = a.strip_prefix("--") {
                if flags.contains(&name) {
                    opts.push((name.to_string(), None));
                } else {
                    opts.push((name.to_string(), it.next()));
                }
            } else {
                pos.push(a);
            }
        }
        Args { pos, opts }
    }
    pub fn get(&self, name: &str) -> Option<&str> {
        self.opts.iter().rev().find(|(n, _)| n == name).and_then(|(_, v)| v.as_deref())
    }
    pub fn all(&self, name: &str) -> Vec<String> {
        self.opts.iter().filter(|(n, _)| n == name).filter_map(|(_, v)| v.clone()).collect()
    }
    pub fn flag(&self, name: &str) -> bool {
        self.opts.iter().any(|(n, _)| n == name)
    }
    pub fn f64_or(&self, name: &str, d: f64) -> f64 {
        self.get(name).and_then(|v| v.parse().ok()).unwrap_or(d)
    }
}
