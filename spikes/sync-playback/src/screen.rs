//! 出力の窓の全画面と位置。
//! macOS の全画面は専用の Space に移るので、そのディスプレイに窓を持つほかのアプリに切り替えると、Space ごと切り替わって出力が消える。
//! macOS では Space を移らずに、枠のない窓で画面を覆う。
use winit::monitor::MonitorHandle;
use winit::window::Window;

#[cfg(target_os = "macos")]
use winit::platform::macos::WindowExtMacOS;

#[cfg(target_os = "macos")]
pub fn enter(w: &Window, mon: Option<MonitorHandle>) {
    // 覆うのは窓がいまあるディスプレイなので、先に移しておく
    w.set_simple_fullscreen(false);
    if let Some(m) = &mon {
        place(w, m, 0);
    }
    w.set_simple_fullscreen(true);
    // メインのディスプレイには操作画面があるので、手前に出したままにしない
    stay_on_top(w, mon.is_some() && mon != w.primary_monitor());
}

#[cfg(not(target_os = "macos"))]
pub fn enter(w: &Window, mon: Option<MonitorHandle>) {
    w.set_fullscreen(Some(winit::window::Fullscreen::Borderless(mon)));
}

#[cfg(target_os = "macos")]
pub fn leave(w: &Window) {
    w.set_simple_fullscreen(false);
    stay_on_top(w, false);
}

#[cfg(not(target_os = "macos"))]
pub fn leave(w: &Window) {
    w.set_fullscreen(None);
}

#[cfg(target_os = "macos")]
pub fn is_full(w: &Window) -> bool {
    w.simple_fullscreen()
}

#[cfg(not(target_os = "macos"))]
pub fn is_full(w: &Window) -> bool {
    w.fullscreen().is_some()
}

/// メニューバーより手前に置き、どの Space(ほかのアプリの全画面を含む)に切り替えても残す(winit の AlwaysOnTop はメニューバーより奥)
#[cfg(target_os = "macos")]
fn stay_on_top(w: &Window, on: bool) {
    use objc2_app_kit::{NSNormalWindowLevel, NSStatusWindowLevel, NSView, NSWindowCollectionBehavior as B};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = w.window_handle() else { return };
    let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
    // 呼ぶのは winit のイベントの中(メインスレッド)だけで、窓が生きている間は ns_view も有効
    let view: &NSView = unsafe { h.ns_view.cast().as_ref() };
    let Some(win) = view.window() else { return };
    win.setLevel(if on { NSStatusWindowLevel } else { NSNormalWindowLevel });
    let b = if on { B::CanJoinAllSpaces | B::Stationary | B::FullScreenAuxiliary } else { B::Default };
    unsafe { win.setCollectionBehavior(b) };
}

/// ディスプレイの左上から offset だけ内側に窓を置く
pub fn place(w: &Window, m: &MonitorHandle, offset: i32) {
    let p = m.position();
    // macOS の物理座標はディスプレイごとの倍率で決まり、窓の倍率と違うとずれるので、論理座標で渡す
    #[cfg(target_os = "macos")]
    {
        let l = p.to_logical::<f64>(m.scale_factor());
        w.set_outer_position(winit::dpi::LogicalPosition::new(l.x + offset as f64, l.y + offset as f64));
    }
    #[cfg(not(target_os = "macos"))]
    w.set_outer_position(winit::dpi::PhysicalPosition::new(p.x + offset, p.y + offset));
}

/// 設定の出力先に出す名前。メインスレッドで呼ぶ
#[cfg(target_os = "macos")]
pub fn name(m: &MonitorHandle) -> String {
    use winit::platform::macos::MonitorHandleExtMacOS;
    // winit の name() は「Monitor #番号」なので、システム設定と同じ名前を使う
    let screen = m.ns_screen().and_then(|p| unsafe { p.cast::<objc2_app_kit::NSScreen>().as_ref() });
    match screen {
        Some(s) => unsafe { s.localizedName() }.to_string(),
        None => m.name().unwrap_or_default(),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn name(m: &MonitorHandle) -> String {
    m.name().unwrap_or_default()
}
