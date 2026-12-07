// SPDX-License-Identifier: GPL-3.0-or-later
// The single source of the keyboard shortcuts. The menu bar (desktop/menu.rs) uses these
// consts, and build.rs mirrors them into src/ui/shortcuts.ts for the shortcut sheet and the
// pages' key handlers. Plain consts only, because build.rs `include!`s this file. That is also
// why there is no `//!` doc.

/// `id` names the label `shortcuts.{id}` in src/lib/i18n.ts. `accel` is Tauri accelerator syntax; keys
/// that no menu item takes use `KeyboardEvent.key` names. `sheet` lists it in Keyboard Shortcuts.
pub struct Shortcut {
    pub id: &'static str,
    pub accel: &'static str,
    pub sheet: bool,
}

const fn sheet(id: &'static str, accel: &'static str) -> Shortcut {
    Shortcut {
        id,
        accel,
        sheet: true,
    }
}

pub const FIND: Shortcut = sheet("find", "CmdOrCtrl+F");
pub const SEARCH: Shortcut = sheet("search", "CmdOrCtrl+1");
pub const ASK: Shortcut = sheet("ask", "CmdOrCtrl+2");
pub const COMPARE: Shortcut = sheet("compare", "CmdOrCtrl+3");
pub const CHANGES: Shortcut = sheet("changes", "CmdOrCtrl+4");
pub const BACK: Shortcut = sheet("back", "CmdOrCtrl+[");
pub const FORWARD: Shortcut = sheet("forward", "CmdOrCtrl+]");
pub const OPEN: Shortcut = sheet("open", "Enter");
/// Opens with the method Settings does not pick: the viewer or the default app.
pub const OPEN_OTHER: Shortcut = sheet("openOther", "Alt+Enter");
pub const REVEAL: Shortcut = sheet("reveal", "CmdOrCtrl+Enter");
pub const COPY: Shortcut = sheet("copy", "CmdOrCtrl+C");
pub const VERSIONS: Shortcut = sheet("versions", "ArrowRight");
pub const HIDE_VERSIONS: Shortcut = sheet("hideVersions", "ArrowLeft");
pub const ADD_FOLDER: Shortcut = sheet("addFolder", "CmdOrCtrl+O");
pub const SIDEBAR: Shortcut = sheet("sidebar", "Ctrl+CmdOrCtrl+S");
/// AppKit's own Enter Full Screen item; listed, never set.
pub const FULL_SCREEN: Shortcut = sheet("fullScreen", "Ctrl+CmdOrCtrl+F");
pub const LIBRARY: Shortcut = sheet("library", "CmdOrCtrl+0");
pub const SETTINGS: Shortcut = sheet("settings", "CmdOrCtrl+,");
pub const HELP: Shortcut = sheet("help", "CmdOrCtrl+/");
/// AppKit's own Close item; listed, never set.
pub const CLOSE: Shortcut = sheet("close", "CmdOrCtrl+W");
/// Closes every window but keeps the app in the menu bar; the tray's Quit ends it. Not AppKit's
/// own Quit, which ends the process before the app can keep the tray.
pub const CLOSE_WINDOWS: Shortcut = Shortcut {
    id: "closeWindows",
    accel: "CmdOrCtrl+Q",
    sheet: false,
};
/// Compare's result, or the marked search results, as a pack.
pub const EXPORT_PACK: Shortcut = sheet("exportPack", "Shift+CmdOrCtrl+E");
/// Copies the selected hit's citation, or quick search's answer, with every PII match masked,
/// without the preview.
pub const COPY_MASKED: Shortcut = sheet("copyMasked", "Shift+CmdOrCtrl+C");

/// Sheet order.
pub const SHORTCUTS: &[Shortcut] = &[
    FIND,
    SEARCH,
    ASK,
    COMPARE,
    CHANGES,
    BACK,
    FORWARD,
    OPEN,
    OPEN_OTHER,
    REVEAL,
    COPY,
    VERSIONS,
    HIDE_VERSIONS,
    ADD_FOLDER,
    SIDEBAR,
    FULL_SCREEN,
    LIBRARY,
    SETTINGS,
    HELP,
    CLOSE,
    EXPORT_PACK,
    COPY_MASKED,
];
