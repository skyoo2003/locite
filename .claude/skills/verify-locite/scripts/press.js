// SPDX-License-Identifier: GPL-3.0-or-later
// Usage: osascript -l JavaScript press.js <pid> <role> <title> [within-role]
// Performs AXPress on the first element with that AX role (e.g. AXCheckBox) and exact title. With
// within-role (e.g. AXSheet), only inside the first such element: the library has its own "Open".
// Presses through Accessibility like VoiceOver does, so it needs no focus and sends no keystrokes.
ObjC.import('ApplicationServices');
ObjC.import('stdlib');
// One write at the end: line-by-line writes die of SIGPIPE when a reader such as `awk ... exit`
// stops early, and the callers run under pipefail.
const lines = [];
const say = (s) => lines.push(s);
const flush = () => lines.length && $.NSFileHandle.fileHandleWithStandardOutput.writeData($(lines.join('\n') + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
const exit = (code) => { flush(); $.exit(code); };
function attr(e, a) {
  const v = Ref();
  return $.AXUIElementCopyAttributeValue(e, $(a), v) === 0 ? ObjC.castRefToObject(v[0]) : null;
}
const str = (e, a) => { const v = attr(e, a); return v?.isKindOfClass($.NSString) ? v.js : null; };
function find(e, role, title, depth) {
  if (depth > 30) return null;
  if (str(e, 'AXRole') === role && (title === null || str(e, 'AXTitle') === title)) return e;
  const kids = attr(e, 'AXChildren');
  for (let i = 0; i < (kids?.count ?? 0); i++) {
    const hit = find(kids.objectAtIndex(i), role, title, depth + 1);
    if (hit) return hit;
  }
  return null;
}
function run(argv) {
  const pid = Number(argv[0]);
  if (argv.length < 3 || argv.length > 4 || !Number.isInteger(pid)) { say('usage: press.js <pid> <role> <title> [within-role]'); exit(2); }
  const [, role, title, within] = argv;
  if (!$.AXIsProcessTrusted()) { say('press.js: this terminal lacks Accessibility permission'); exit(1); }
  const wins = attr($.AXUIElementCreateApplication(pid), 'AXWindows');
  for (let i = 0; i < (wins?.count ?? 0); i++) {
    const scope = within ? find(wins.objectAtIndex(i), within, null, 0) : wins.objectAtIndex(i);
    const e = scope && find(scope, role, title, 0);
    if (!e) continue;
    const r = $.AXUIElementPerformAction(e, $('AXPress'));
    if (r === 0) exit(0);
    say(`press.js: AXPress failed (${r})`); exit(1);
  }
  say(`press.js: no ${role} titled ${title}`); exit(1);
}
