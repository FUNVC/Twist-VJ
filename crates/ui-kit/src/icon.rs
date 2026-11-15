//! アイコン(Figma の Icons、31 個)。16px の線アイコン。色は使う側で上書きする。
//!
//! SVG は Figma から書き出したもの(`assets/icons/`)。線の色は書き出し時の text/secondary だが、
//! [`view`] で色を上書きして使う。

use iced::widget::svg;
use iced::{Color, Element, Length};

/// アイコン1つ
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    /// Figma の名前(`icon/` を除いたもの)
    pub name: &'static str,
    /// SVG のバイト列
    pub svg: &'static [u8],
}

/// アイコンを、大きさと色を指定して表示する。
pub fn view<'a, Message: 'a>(icon: Icon, size: f32, color: Color) -> Element<'a, Message> {
    svg(svg::Handle::from_memory(icon.svg))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_theme, _status| svg::Style { color: Some(color) })
        .into()
}

/// `icon/mic`
pub const MIC: Icon = Icon { name: "mic", svg: include_bytes!("../assets/icons/mic.svg") };

/// `icon/mic-off`
pub const MIC_OFF: Icon = Icon { name: "mic-off", svg: include_bytes!("../assets/icons/mic-off.svg") };

/// `icon/monitor`
pub const MONITOR: Icon = Icon { name: "monitor", svg: include_bytes!("../assets/icons/monitor.svg") };

/// `icon/settings`
pub const SETTINGS: Icon = Icon { name: "settings", svg: include_bytes!("../assets/icons/settings.svg") };

/// `icon/grip`
pub const GRIP: Icon = Icon { name: "grip", svg: include_bytes!("../assets/icons/grip.svg") };

/// `icon/loop`
pub const LOOP: Icon = Icon { name: "loop", svg: include_bytes!("../assets/icons/loop.svg") };

/// `icon/lock`
pub const LOCK: Icon = Icon { name: "lock", svg: include_bytes!("../assets/icons/lock.svg") };

/// `icon/listening`
pub const LISTENING: Icon = Icon { name: "listening", svg: include_bytes!("../assets/icons/listening.svg") };

/// `icon/pending`
pub const PENDING: Icon = Icon { name: "pending", svg: include_bytes!("../assets/icons/pending.svg") };

/// `icon/releasing`
pub const RELEASING: Icon = Icon { name: "releasing", svg: include_bytes!("../assets/icons/releasing.svg") };

/// `icon/check`
pub const CHECK: Icon = Icon { name: "check", svg: include_bytes!("../assets/icons/check.svg") };

/// `icon/x`
pub const X: Icon = Icon { name: "x", svg: include_bytes!("../assets/icons/x.svg") };

/// `icon/alert`
pub const ALERT: Icon = Icon { name: "alert", svg: include_bytes!("../assets/icons/alert.svg") };

/// `icon/loader`
pub const LOADER: Icon = Icon { name: "loader", svg: include_bytes!("../assets/icons/loader.svg") };

/// `icon/circle-dashed`
pub const CIRCLE_DASHED: Icon = Icon { name: "circle-dashed", svg: include_bytes!("../assets/icons/circle-dashed.svg") };

/// `icon/file-missing`
pub const FILE_MISSING: Icon = Icon { name: "file-missing", svg: include_bytes!("../assets/icons/file-missing.svg") };

/// `icon/plus`
pub const PLUS: Icon = Icon { name: "plus", svg: include_bytes!("../assets/icons/plus.svg") };

/// `icon/stop`
pub const STOP: Icon = Icon { name: "stop", svg: include_bytes!("../assets/icons/stop.svg") };

/// `icon/link`
pub const LINK: Icon = Icon { name: "link", svg: include_bytes!("../assets/icons/link.svg") };

/// `icon/eye`
pub const EYE: Icon = Icon { name: "eye", svg: include_bytes!("../assets/icons/eye.svg") };

/// `icon/eye-off`
pub const EYE_OFF: Icon = Icon { name: "eye-off", svg: include_bytes!("../assets/icons/eye-off.svg") };

/// `icon/folder`
pub const FOLDER: Icon = Icon { name: "folder", svg: include_bytes!("../assets/icons/folder.svg") };

/// `icon/chevron-down`
pub const CHEVRON_DOWN: Icon = Icon { name: "chevron-down", svg: include_bytes!("../assets/icons/chevron-down.svg") };

/// `icon/chevron-right`
pub const CHEVRON_RIGHT: Icon = Icon { name: "chevron-right", svg: include_bytes!("../assets/icons/chevron-right.svg") };

/// `icon/relock`
pub const RELOCK: Icon = Icon { name: "relock", svg: include_bytes!("../assets/icons/relock.svg") };

/// `icon/cpu`
pub const CPU: Icon = Icon { name: "cpu", svg: include_bytes!("../assets/icons/cpu.svg") };

/// `icon/drop`
pub const DROP: Icon = Icon { name: "drop", svg: include_bytes!("../assets/icons/drop.svg") };

/// `icon/panel`
pub const PANEL: Icon = Icon { name: "panel", svg: include_bytes!("../assets/icons/panel.svg") };

/// `icon/music`
pub const MUSIC: Icon = Icon { name: "music", svg: include_bytes!("../assets/icons/music.svg") };

/// `icon/nudge`
pub const NUDGE: Icon = Icon { name: "nudge", svg: include_bytes!("../assets/icons/nudge.svg") };

/// `icon/eject`
pub const EJECT: Icon = Icon { name: "eject", svg: include_bytes!("../assets/icons/eject.svg") };

/// すべてのアイコン(Figma の並び順)
pub const ALL: [Icon; 31] = [MIC, MIC_OFF, MONITOR, SETTINGS, GRIP, LOOP, LOCK, LISTENING, PENDING, RELEASING, CHECK, X, ALERT, LOADER, CIRCLE_DASHED, FILE_MISSING, PLUS, STOP, LINK, EYE, EYE_OFF, FOLDER, CHEVRON_DOWN, CHEVRON_RIGHT, RELOCK, CPU, DROP, PANEL, MUSIC, NUDGE, EJECT];
