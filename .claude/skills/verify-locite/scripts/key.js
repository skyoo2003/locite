// SPDX-License-Identifier: GPL-3.0-or-later
// Usage: osascript -l JavaScript key.js <pid> <window-width|any> <keycode> [cmd] [shift]
//        osascript -l JavaScript key.js <pid> <window-width|any> digits <0-9...>
// Posts key events to that process only, so nothing can land in another app, even when the frontmost
// app is unreadable. Exits 1 without sending unless Locite's focused window has that width (680 is
// the popup or settings, `any` skips the check).
ObjC.import('ApplicationServices');
ObjC.import('stdlib');
const DIGITS = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
function attr(e, a) {
  const v = Ref();
  return $.AXUIElementCopyAttributeValue(e, $(a), v) === 0 ? ObjC.castRefToObject(v[0]) : null;
}
function run(argv) {
  const [p, width, what, ...rest] = argv;
  const pid = Number(p);
  const codes = what === 'digits' ? [...(rest[0] ?? '')].map((d) => DIGITS[d]) : [Number(what)];
  if (!Number.isInteger(pid) || !codes.length || codes.some((c) => !Number.isInteger(c))) {
    console.log('usage: key.js <pid> <window-width|any> <keycode> [cmd] [shift] | digits <0-9...>'); $.exit(2);
  }
  if (width !== 'any') {
    const w = attr($.AXUIElementCreateApplication(pid), 'AXFocusedWindow');
    const got = w && /w:(\d+)/.exec(attr(w, 'AXSize')?.description.js ?? '')?.[1];
    if (got !== width) { console.log(`key.js: focused window is ${got ?? 'none'} wide, not ${width}; nothing sent`); $.exit(1); }
  }
  const flags = (rest.includes('cmd') ? 0x100000 : 0) | (rest.includes('shift') ? 0x20000 : 0);
  for (const c of codes) for (const down of [true, false]) {
    const e = $.CGEventCreateKeyboardEvent($(), c, down);
    $.CGEventSetFlags(e, flags);
    $.CGEventPostToPid(pid, e);
    delay(0.03);
  }
}
