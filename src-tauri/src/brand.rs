// SPDX-License-Identifier: GPL-3.0-or-later
// The single source of brand strings. Plain consts only, because build.rs `include!`s this file.
// That is also why there is no `//!` doc.

pub const APP_NAME: &str = "Locite";
pub const APP_SLUG: &str = "locite";
pub const BUNDLE_ID: &str = "io.github.skyoo2003.locite";
pub const KEYCHAIN_SERVICE: &str = "io.github.skyoo2003.locite";
/// Debug builds (`cargo run`, `pnpm tauri dev`) get their own data folder and DB key, so an
/// unreleased migration never touches the release's library.
pub const DEV_BUNDLE_ID: &str = "io.github.skyoo2003.locite.dev";
pub const DEV_KEYCHAIN_SERVICE: &str = "io.github.skyoo2003.locite.dev";
/// What this build runs as. `BUNDLE_ID` stays the release value that build.rs writes to
/// tauri.conf.json.
pub const RUN_BUNDLE_ID: &str = if cfg!(debug_assertions) {
    DEV_BUNDLE_ID
} else {
    BUNDLE_ID
};
pub const RUN_KEYCHAIN_SERVICE: &str = if cfg!(debug_assertions) {
    DEV_KEYCHAIN_SERVICE
} else {
    KEYCHAIN_SERVICE
};
pub const PACK_EXT: &str = "locitepack";
/// The public source repository; the About screen links the exact commit under it.
pub const REPO_URL: &str = "https://github.com/skyoo2003/locite";
pub const SITE_URL: &str = "https://skyoo2003.github.io/locite";
/// The signed update manifest of the latest GitHub release (ADR-022).
pub const UPDATE_MANIFEST_URL: &str =
    "https://github.com/skyoo2003/locite/releases/latest/download/latest.json";
pub const SPONSOR_URLS: &[&str] = &[
    "https://github.com/sponsors/skyoo2003",
    "https://buymeacoffee.com/skyoo2003",
];
