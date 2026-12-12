// SPDX-License-Identifier: GPL-3.0-or-later
//! Theme, accent, and text size for every window: the saved settings plus the macOS accent color and
//! Reduce Transparency, pushed to the frontend, which turns them into `data-theme`, `--accent`,
//! `data-text-size`, and `data-vibrancy` (src/ui/appearance.ts). The theme also sets the windows'
//! native appearance.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// Payload `String`: the system accent as `#rrggbb` (sRGB), after the user changes it.
pub const ACCENT_EVENT: &str = "ui://accent";
/// Payload [`Appearance`], after the theme or accent setting changes.
pub const APPEARANCE_EVENT: &str = "ui://appearance";
/// Payload `bool`: System Settings › Accessibility › Display › Reduce Transparency, after it changes.
pub const REDUCE_TRANSPARENCY_EVENT: &str = "ui://reduce-transparency";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Light or dark, following the system.
    #[default]
    System,
    Light,
    Dark,
    OledDark,
    Terminal,
}

impl Theme {
    /// The native appearance whose materials suit this theme's text; None follows the system.
    fn native(self) -> Option<tauri::Theme> {
        match self {
            Theme::System => None,
            Theme::Light => Some(tauri::Theme::Light),
            Theme::Dark | Theme::OledDark | Theme::Terminal => Some(tauri::Theme::Dark),
        }
    }

    /// Sets the native appearance of every window, which the sidebar's vibrancy is drawn in.
    /// Not `AppHandle::set_theme`: Tauri's mock runtime panics on it.
    pub fn apply_native<R: Runtime>(self, app: &AppHandle<R>) {
        for w in app.webview_windows().values() {
            if let Err(e) = w.set_theme(self.native()) {
                tracing::warn!(error = %e, "native theme not set");
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Accent {
    /// The accent color picked in System Settings › Appearance.
    #[default]
    System,
    /// The app's own indigo-violet, #5653e8 (tokens.css `--prim-indigo`).
    Brand,
}

/// Scales every text style (tokens.css). The default uses the macOS text style sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    pub theme: Theme,
    pub accent: Accent,
    pub text_size: TextSize,
    /// `#rrggbb`, or None where the platform has no accent color.
    pub system_accent: Option<String>,
    /// The sidebar and the quick-search panel are drawn opaque instead of over vibrancy.
    pub reduce_transparency: bool,
}

impl Appearance {
    pub fn new(theme: Theme, accent: Accent, text_size: TextSize) -> Self {
        Self {
            theme,
            accent,
            text_size,
            system_accent: system_accent(),
            reduce_transparency: reduce_transparency(),
        }
    }

    pub fn emit<R: Runtime>(&self, app: &impl Emitter<R>) {
        if let Err(e) = app.emit(APPEARANCE_EVENT, self) {
            tracing::warn!(error = %e, "appearance event not sent");
        }
    }
}

/// sRGB components in 0..=1 as `#rrggbb`; out-of-range (extended sRGB) values are clamped.
fn hex(r: f64, g: f64, b: f64) -> String {
    let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

#[cfg(target_os = "macos")]
pub fn system_accent() -> Option<String> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    let c = NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some(hex(c.redComponent(), c.greenComponent(), c.blueComponent()))
}

#[cfg(not(target_os = "macos"))]
pub fn system_accent() -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
pub fn reduce_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
pub fn reduce_transparency() -> bool {
    false
}

/// Emits [`ACCENT_EVENT`] each time macOS reports a system color change, and
/// [`REDUCE_TRANSPARENCY_EVENT`] each time the accessibility display options change.
#[cfg(target_os = "macos")]
pub fn watch_system<R: Runtime>(app: tauri::AppHandle<R>) {
    use block2::RcBlock;
    use objc2_app_kit::{
        NSSystemColorsDidChangeNotification, NSWorkspace,
        NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter};
    use std::ptr::NonNull;

    let a11y_app = app.clone();
    let a11y = RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Err(e) = a11y_app.emit(REDUCE_TRANSPARENCY_EVENT, reduce_transparency()) {
            tracing::warn!(error = %e, "reduce transparency event not sent");
        }
    });
    // SAFETY: as below; NSWorkspace posts this on its own center, on the main thread.
    let _ = unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
                None,
                &a11y,
            )
    };

    let block = RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Some(accent) = system_accent() {
            if let Err(e) = app.emit(ACCENT_EVENT, accent) {
                tracing::warn!(error = %e, "accent event not sent");
            }
        }
    });
    // SAFETY: the name is AppKit's constant, there is no sender filter, and with no queue the
    // block runs on the posting (main) thread; AppHandle is Send + Sync.
    // The center holds the block for the app's lifetime; the returned token is not needed.
    let _ = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSSystemColorsDidChangeNotification),
            None,
            None,
            &block,
        )
    };
}

#[cfg(not(target_os = "macos"))]
pub fn watch_system<R: Runtime>(_app: tauri::AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_rounds_and_clamps_extended_srgb() {
        assert_eq!(hex(0.0, 0.478, 1.0), "#007aff");
        assert_eq!(hex(-0.1, 0.5, 1.2), "#0080ff");
    }

    #[test]
    fn settings_values_are_snake_case() {
        let t: Theme = serde_json::from_str("\"oled_dark\"").unwrap();
        assert_eq!(t, Theme::OledDark);
        assert_eq!(serde_json::to_string(&Accent::Brand).unwrap(), "\"brand\"");
        assert_eq!(
            serde_json::to_string(&TextSize::Large).unwrap(),
            "\"large\""
        );
    }

    #[test]
    fn the_native_appearance_matches_the_theme() {
        assert_eq!(Theme::System.native(), None);
        assert_eq!(Theme::Light.native(), Some(tauri::Theme::Light));
        for t in [Theme::Dark, Theme::OledDark, Theme::Terminal] {
            assert_eq!(t.native(), Some(tauri::Theme::Dark), "{t:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_accent_is_an_srgb_hex() {
        let a = system_accent().expect("macOS always has an accent color");
        assert!(a.len() == 7 && a.starts_with('#'), "got {a}");
    }
}
