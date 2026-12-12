# Real-window QA checklist

The UI harness (`pnpm ui:axe`, `pnpm ui:snap`) runs the web pages in WebKit with mocked IPC. It cannot show what AppKit draws around them, or how macOS settings reach WKWebView. Run this list in the built app (`.claude/skills/verify-locite/scripts/launch.sh`) before a release and after any change to windows, materials, the menu bar, the tray, or appearance. The terminal running it needs Accessibility and Screen Recording permission (System Settings › Privacy & Security). Record each run at the end of this file.

## Windows and materials

- [ ] **Vibrancy, sidebar.** Over a busy desktop picture, the library sidebar shows the blurred desktop through it, in light and dark. Content areas stay opaque.
- [ ] **Theme against the system.** With Theme set to Dark on a light macOS, and Light on a dark macOS, the sidebar's material follows the theme and its text stays readable, both at once after the change and after a relaunch. Back on System, it follows macOS.
- [ ] **Vibrancy, quick search.** The panel shows the HUD material, 12px corners, and the native shadow. Secondary text stays readable over a black and over a white desktop.
- [ ] **Reduce Transparency.** Turn on System Settings › Accessibility › Display › Reduce Transparency while the app runs. The sidebar and the quick-search panel turn opaque at once (`ui://reduce-transparency`), and back when it is turned off.
- [ ] **Increase Contrast.** With Increase Contrast on, secondary text and borders darken in every window, and the focus ring stays visible.
- [ ] **Reduce Motion.** With Reduce Motion on, the quick-search panel, sheets, toasts, and popovers fade without scaling or sliding.
- [ ] **Traffic lights.** In the library they sit in the sidebar's top strip with nothing under them. With the sidebar hidden (⌃⌘S) the toolbar leaves 78px for them. Settings and onboarding have them in the title strip.
- [ ] **Full screen.** ⌃⌘F enters full screen in the library. The toolbar stays usable, the sidebar keeps its width, and Esc or ⌃⌘F leaves full screen.
- [ ] **MacBook with a notch.** In full screen and with the menu bar shown, nothing in the toolbar sits under the notch, and the quick-search panel opens below it.
- [ ] **Multiple displays.** The quick-search shortcut opens the panel on the display with the mouse pointer. Moving the library to the second display and quitting brings it back there.
- [ ] **Window restoration.** Resize and move the library and Settings, quit, and relaunch. Both come back at the same size and place. A display that is gone no longer strands a window off screen.
- [ ] **Text size.** Settings › Appearance › Text size Large applies to every open window at once. The library, Settings, quick search, and onboarding have no clipped or overlapping text.

## Menu bar and tray

- [ ] **Menu bar.** Every menu opens, and each item's shortcut matches the Keyboard Shortcuts sheet (⌘/), which reads the same table (`src-tauri/src/shortcuts.rs`). Disabled items (Export, Copy Masked) are gray.
- [ ] **Tray icon, light menu bar.** Each state (idle, indexing, paused, Air-Gap off) is a template glyph, dark on a light menu bar.
- [ ] **Tray icon, dark menu bar.** The same glyphs are light on a dark menu bar and on a tinted wallpaper menu bar.

## VoiceOver and keyboard

- [ ] **Landmarks.** VoiceOver's rotor (⌃⌥U) lists, in the library: the toolbar banner, Sidebar (with its navigation), and main. In Settings: the tab bar and main. In onboarding: the header, main, and footer.
- [ ] **Headings.** The rotor's headings list names each page and each settings group.
- [ ] **Icon buttons.** Back, Forward, Add Folder, the Air-Gap indicator, clear buttons, and each sidebar folder are read with a name, never "button".
- [ ] **Result count.** Typing a query in the library or quick search reads "12 results" once results arrive, without cutting off what VoiceOver was saying.
- [ ] **Indexing progress.** While indexing, the sidebar footer's count is read at most every 10 seconds.
- [ ] **Toasts.** "Citation copied" and "Indexing finished" are read politely.
- [ ] **Sheets and alerts.** With the Keyboard Shortcuts sheet or a confirm alert open, VoiceOver cannot move to the page behind it.
- [ ] **Keyboard Navigation off** (System Settings › Keyboard). Tab moves between text fields only, as in other Mac apps. Every action still has a shortcut or is reachable from the search field.
- [ ] **Keyboard Navigation on.** Tab reaches every control in order, each with a visible focus ring. Focus never gets stuck, and stays inside an open sheet or alert.

## Runs

### 2026-11-29: D9, not run in the app

- Build `feat/a11y-l10n-regression`, launched with `launch.sh` (`.verify/20261129T080704Z`). The log has `app started labels=["quick-search", "settings", "main", "onboarding"]` but no `app ready`. Setup was most likely waiting on the keychain prompt that an ad-hoc signed rebuild raises, which only the user may answer.
- The terminal had neither Accessibility permission (`ax.swift: this terminal lacks Accessibility permission`) nor Screen Recording (`could not create image from display`), so no window could be listed, captured, or read with VoiceOver.
- Every item above is therefore **not run**. The harness covers part of the list in WebKit: `pnpm ui:axe` passed 668/668 states with no axe, keyboard (Option-Tab), or clipping (en-XA at Default and Large) findings. That is evidence for the page content only, not for AppKit, VoiceOver, or system settings.
- To run it: allow Accessibility and Screen Recording for the terminal, set `LOCITE_DEV_SIGN_IDENTITY` (CONTRIBUTING.md) so the keychain does not prompt, run `launch.sh`, and work down the list, recording results here.

### 2026-11-29: D9, second attempt, not run

- After permissions were granted, the build reached `app ready` (`.verify/20261129T091150Z`), but this session still had neither permission (`ax.swift: this terminal lacks Accessibility permission`, `screencapture: could not create image from display`). macOS checks the app that hosts the shell, Ghostty here, and Ghostty had been running since before the grant. Screen Recording takes effect only after the app restarts. Every item is still **not run**.

### 2026-11-29: D9, third attempt, partly run

- Setup: MacBook with a built-in 2560×1664 Liquid Retina display (a notched model), one display, macOS 26.6.2, light appearance, a dark wallpaper behind the menu bar. Debug build of PR #68 at `6d4fd8b`, `app ready` (`.verify/20261129T091303Z`).
- After Ghostty restarted, Screen Recording worked, but `AXIsProcessTrusted()` was still false. This session runs under the `herdr` multiplexer, which outlived Ghostty and is now parented to launchd, so macOS checks herdr, not Ghostty. Without Accessibility nothing could be clicked or typed, and no window could be opened (main stays hidden at launch because folders exist).
- **Tray icon, tinted (dark-looking) menu bar: pass, for the Air-Gap Off state only.** The shield-with-slash template glyph is drawn white like the system items next to it (`menubar-right.png`), and it is gone after quitting (`menubar-after-right.png`). Idle, indexing, and paused were not seen.
- Not run: everything else. Light menu bar and multiple displays could not be tested on this setup. Every other item needs Accessibility.
