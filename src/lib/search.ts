// SPDX-License-Identifier: GPL-3.0-or-later

import { accelKeys, matchesAccel } from "../ui/KeyboardShortcut";
import { SHORTCUTS } from "../ui/shortcuts";

export const DEBOUNCE_MS = 200;

export type Segment = { text: string; match: boolean };

/** Cuts `snippet` at `highlights` (UTF-16 `[start, end)`, the unit JS strings index by). */
export function splitHighlights(
  snippet: string,
  highlights: Array<[number, number]>,
): Segment[] {
  const out: Segment[] = [];
  let at = 0;
  for (const [start, end] of [...highlights].sort((a, b) => a[0] - b[0])) {
    if (start < at || end <= start || end > snippet.length) continue;
    if (start > at) out.push({ text: snippet.slice(at, start), match: false });
    out.push({ text: snippet.slice(start, end), match: true });
    at = end;
  }
  if (at < snippet.length) out.push({ text: snippet.slice(at), match: false });
  return out;
}

export type SearchUpdate<R> =
  | { kind: "idle" }
  | { kind: "done"; result: R }
  | { kind: "error"; error: unknown };

/**
 * Debounces queries and tags each with an id. A response is applied only while its id is the
 * newest, so a slow earlier search never replaces a later one.
 */
export function createSearcher<R>(
  run: (query: string) => Promise<R>,
  apply: (update: SearchUpdate<R>) => void,
  delayMs = DEBOUNCE_MS,
) {
  let latest = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    set(query: string) {
      const id = ++latest;
      clearTimeout(timer);
      if (!query.trim()) {
        apply({ kind: "idle" });
        return;
      }
      timer = setTimeout(() => {
        run(query).then(
          (result) => id === latest && apply({ kind: "done", result }),
          (error) => id === latest && apply({ kind: "error", error }),
        );
      }, delayMs);
    },
    /** Drops the pending query and any response still in flight. */
    cancel() {
      latest++;
      clearTimeout(timer);
    },
  };
}

export type KeyCommand =
  | "up"
  | "down"
  | "open"
  | "openOther"
  | "reveal"
  | "copy"
  | "copyMasked"
  | "close";

type Key = {
  key: string;
  metaKey: boolean;
  ctrlKey?: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
  isComposing?: boolean;
};

/** `textSelected`: the input has selected text, so Cmd+C copies that text instead. */
export function keyCommand(e: Key, textSelected: boolean): KeyCommand | null {
  // Enter and arrows during IME composition (Korean, Japanese) belong to the IME.
  if (e.isComposing) return null;
  // Enter opens, ⌥Enter opens the other way, and ⌘Enter reveals whatever else is held.
  if (e.key === accelKeys(SHORTCUTS.open.accel).key)
    return e.metaKey ? "reveal" : e.altKey ? "openOther" : "open";
  // Exact matches, so Shift+Cmd+C never falls back to the unmasked copy.
  if (matchesAccel(e, SHORTCUTS.copy.accel)) return textSelected ? null : "copy";
  if (matchesAccel(e, SHORTCUTS.copyMasked.accel)) return "copyMasked";
  switch (e.key) {
    case "ArrowUp":
      return "up";
    case "ArrowDown":
      return "down";
    case "Escape":
      return "close";
    default:
      return null;
  }
}

/** The selection after `cmd`, kept inside `[0, count)`. */
export function moveSelection(
  selected: number,
  cmd: KeyCommand,
  count: number,
): number {
  const step = cmd === "down" ? 1 : cmd === "up" ? -1 : 0;
  return Math.max(0, Math.min(selected + step, count - 1));
}
