// SPDX-License-Identifier: GPL-3.0-or-later
// Usage: osascript -l JavaScript windows.js <pid>
// Prints "<label> <onscreen 0|1> <CGWindowID> <width>x<height>" for Locite's app windows.
// Labels come from tauri.conf.json: quick-search is the always-on-top one (layer > 0); settings is
// the only normal window exactly 680 wide, and onboarding the only one 600 wide (both widths are fixed).
ObjC.import('CoreGraphics');
ObjC.import('stdlib');
// One write at the end: line-by-line writes die of SIGPIPE when a reader such as `awk ... exit`
// stops early, and the callers run under pipefail.
const lines = [];
const say = (s) => lines.push(s);
const flush = () => lines.length && $.NSFileHandle.fileHandleWithStandardOutput.writeData($(lines.join('\n') + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
const exit = (code) => { flush(); $.exit(code); };
function run(argv) {
  const pid = Number(argv[0]);
  if (argv.length !== 1 || !Number.isInteger(pid)) { say('usage: windows.js <pid>'); exit(2); }
  const all = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionAll, $.kCGNullWindowID))) ?? [];
  for (const w of all) {
    // Skip the untitled helper windows WebKit/AppKit create (menu bar strips etc.).
    if (w.kCGWindowOwnerPID !== pid || !w.kCGWindowName || !w.kCGWindowBounds) continue;
    const [width, height] = [Math.trunc(w.kCGWindowBounds.Width), Math.trunc(w.kCGWindowBounds.Height)];
    const label = (w.kCGWindowLayer ?? 0) > 0 ? 'quick-search' : width === 680 ? 'settings' : width === 600 ? 'onboarding' : 'main';
    say(`${label} ${w.kCGWindowIsOnscreen ? 1 : 0} ${w.kCGWindowNumber} ${width}x${height}`);
  }
  flush();
}
