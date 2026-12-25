//! 011:エンジンを優先する(Windows)。出力 > プレビュー > UI のため、操作画面(UI)は標準のままにして、エンジンと ffmpeg を上げる。
//! - 優先度クラス(CPU):既定は「通常より上」
//! - 電力の調整(EcoQoS)を切る:窓が前面でない・隠れているプロセスを、Windows が省電力のために遅いコアや低いクロックで動かすことがある
//!   (ノート PC で特に)。出力の窓は操作画面の後ろに隠れることがあるので切っておく
//!   macOS では App Nap が同じように間引くので、その対象から外す(CPU と GPU の優先度は変えない)。
//!   あわせて、操作がない間もディスプレイをスリープさせない(出力が黒くなるため)
//! - GPU の優先度:前面のアプリが GPU を優先して使うので、エンジンの GPU の優先度を「通常より上」にする(できなければそのまま)

/// 優先度クラスの値(Windows の定数)
pub fn class_of(p: &str) -> u32 {
    match p {
        "normal" => 0x0000_0020,
        "high" => 0x0000_0080,
        _ => 0x0000_8000, // ABOVE_NORMAL_PRIORITY_CLASS
    }
}

#[cfg(windows)]
mod sys {
    #[repr(C)]
    pub struct PowerThrottlingState {
        pub version: u32,
        pub control_mask: u32,
        pub state_mask: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> isize;
        pub fn SetPriorityClass(h: isize, class: u32) -> i32;
        pub fn GetPriorityClass(h: isize) -> u32;
        pub fn SetProcessInformation(h: isize, class: i32, info: *const core::ffi::c_void, size: u32) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        pub fn D3DKMTSetProcessSchedulingPriorityClass(h: isize, prio: i32) -> i32;
    }
    /// PROCESS_INFORMATION_CLASS::ProcessPowerThrottling
    pub const PROCESS_POWER_THROTTLING: i32 = 4;
    pub const EXECUTION_SPEED: u32 = 0x1;
    pub const IGNORE_TIMER_RESOLUTION: u32 = 0x4;
}

/// そのプロセスの省電力の調整を切る。h はプロセスのハンドル
#[cfg(windows)]
pub fn no_throttle(h: isize) -> bool {
    let st = sys::PowerThrottlingState { version: 1, control_mask: sys::EXECUTION_SPEED | sys::IGNORE_TIMER_RESOLUTION, state_mask: 0 };
    unsafe { sys::SetProcessInformation(h, sys::PROCESS_POWER_THROTTLING, &st as *const _ as *const core::ffi::c_void, std::mem::size_of::<sys::PowerThrottlingState>() as u32) != 0 }
}

/// 子プロセス(ffmpeg)にも同じ扱いをする
#[cfg(windows)]
pub fn child(c: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    no_throttle(c.as_raw_handle() as isize);
}

#[cfg(not(windows))]
pub fn child(_c: &std::process::Child) {}

/// 自分(エンジン)を優先する。結果を標準エラーに書く
pub fn boost_self(p: &str) {
    let class = class_of(p);
    #[cfg(windows)]
    unsafe {
        let h = sys::GetCurrentProcess();
        let ok = sys::SetPriorityClass(h, class) != 0;
        let now = sys::GetPriorityClass(h);
        let thr = p == "normal" || no_throttle(h);
        // GPU の優先度:0 IDLE 1 BELOW_NORMAL 2 NORMAL 3 ABOVE_NORMAL 4 HIGH
        let gp = match p {
            "normal" => 2,
            "high" => 4,
            _ => 3,
        };
        let gst = if p == "normal" { 0 } else { sys::D3DKMTSetProcessSchedulingPriorityClass(h, gp) };
        eprintln!(
            "優先度: {p}(CPU の優先度クラス {}・いま 0x{now:x}、省電力の調整を切る {}、GPU の優先度 {})。ffmpeg も同じ優先度クラスと省電力の扱い",
            if ok { "設定できた" } else { "設定できない" },
            if p == "normal" { "しない" } else if thr { "できた" } else { "できない" },
            if p == "normal" { "変えない".to_string() } else if gst == 0 { "上げた".to_string() } else { format!("上げられない(0x{:x})", gst as u32) },
        );
    }
    #[cfg(not(windows))]
    let _ = class;
    #[cfg(target_os = "macos")]
    if p != "normal" {
        // 窓が隠れたエンジンは App Nap で間引かれる。返り値を捨てると指定が解けるので、終わるまで持ち続ける
        use objc2_foundation::{ns_string, NSActivityOptions, NSProcessInfo};
        // UserInitiated が止めるのは本体のスリープだけなので、ディスプレイのスリープは別に止める
        let opt = NSActivityOptions::NSActivityUserInitiated | NSActivityOptions::NSActivityLatencyCritical | NSActivityOptions::NSActivityIdleDisplaySleepDisabled;
        std::mem::forget(unsafe { NSProcessInfo::processInfo().beginActivityWithOptions_reason(opt, ns_string!("video output")) });
        eprintln!("優先度: {p}(App Nap の対象から外す。ディスプレイをスリープさせない)");
    }
}
