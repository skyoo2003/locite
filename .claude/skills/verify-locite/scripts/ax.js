// SPDX-License-Identifier: GPL-3.0-or-later
// Usage: osascript -l JavaScript ax.js <pid>
// Dumps the accessibility tree of every window: "<depth-indent><role>[/<subrole>] desc=<..> value=<..>".
// Web content (ARIA labels, input values, heading text) shows up here, so grep it for proof.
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
function text(e, a) {
  const v = attr(e, a);
  if (v?.isKindOfClass($.NSString)) return v.js;
  // Checkboxes and switches report their state as a number (0 or 1).
  if (v?.isKindOfClass($.NSNumber)) return v.stringValue.js;
  return '';
}
function dump(e, depth) {
  if (depth >= 30) return;
  const role = text(e, 'AXRole') || '?';
  const sub = text(e, 'AXSubrole');
  let line = '  '.repeat(depth) + role + (sub ? `/${sub}` : '');
  for (const [k, a] of [['title', 'AXTitle'], ['desc', 'AXDescription'], ['value', 'AXValue']]) {
    const s = text(e, a);
    if (s) line += ` ${k}=${s}`;
  }
  // An AXValue's description is the only way JXA reads the struct: "{value = w:1080.000000 h:720.000000 ...}".
  const size = role === 'AXWindow' && /w:([\d.]+) h:([\d.]+)/.exec(attr(e, 'AXSize')?.description.js ?? '');
  if (size) line += ` size=${Math.trunc(size[1])}x${Math.trunc(size[2])}`;
  say(line);
  const kids = attr(e, 'AXChildren');
  for (let i = 0; i < (kids?.count ?? 0); i++) dump(kids.objectAtIndex(i), depth + 1);
}
function run(argv) {
  const pid = Number(argv[0]);
  if (argv.length !== 1 || !Number.isInteger(pid)) { say('usage: ax.js <pid>'); exit(2); }
  if (!$.AXIsProcessTrusted()) { say('ax.js: this terminal lacks Accessibility permission'); exit(1); }
  const wins = attr($.AXUIElementCreateApplication(pid), 'AXWindows');
  for (let i = 0; i < (wins?.count ?? 0); i++) dump(wins.objectAtIndex(i), 0);
  flush();
}
