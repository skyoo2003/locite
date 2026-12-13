// SPDX-License-Identifier: GPL-3.0-or-later

import type { SearchHit } from "../ipc/SearchHit";
import { accelKeys, matchesAccel } from "../ui/KeyboardShortcut";
import { SHORTCUTS } from "../ui/shortcuts";

/** A search starts this long after the last keystroke, and the next keystroke makes its results
 * stale. So a deeper order (`onReranked`) only ever lands once typing has stopped for this long. */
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
 * newest, so a slow earlier search never replaces a later one. `stop` runs once the query changes
 * after a search started, for work that search still has going.
 */
export function createSearcher<R>(
  run: (query: string, id: number) => Promise<R>,
  apply: (update: SearchUpdate<R>) => void,
  delayMs = DEBOUNCE_MS,
  stop?: () => void,
) {
  let latest = 0;
  let shown = 0;
  let started = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const supersede = () => {
    clearTimeout(timer);
    if (started) stop?.();
    started = false;
    return ++latest;
  };
  return {
    set(query: string) {
      const id = supersede();
      if (!query.trim()) {
        apply({ kind: "idle" });
        return;
      }
      timer = setTimeout(() => {
        started = true;
        run(query, id).then(
          (result) => {
            if (id !== latest) return;
            shown = id;
            apply({ kind: "done", result });
          },
          (error) => id === latest && apply({ kind: "error", error }),
        );
      }, delayMs);
    },
    /** True while the results on screen are those of search `id` and the query has not changed. */
    isShown: (id: number) => id === latest && id === shown,
    /** Drops the pending query and any response still in flight. */
    cancel() {
      supersede();
    },
  };
}

/**
 * `next`, the deeper order, with the selection kept on the hit it is on. A selection the user
 * `moved` keeps its row, and so does a hit `next` dropped; the other hits fill in around it.
 */
export function keepSelected(
  shown: SearchHit[],
  selected: number,
  moved: boolean,
  next: SearchHit[],
): { hits: SearchHit[]; selected: number } {
  const hit = shown[selected];
  if (!hit) return { hits: next, selected: 0 };
  const rank = next.findIndex((h) => h.chunkId === hit.chunkId);
  if (!moved && rank !== -1) return { hits: next, selected: rank };
  const hits = next.filter((h) => h.chunkId !== hit.chunkId);
  hits.splice(selected, 0, hit);
  return { hits, selected: hits.indexOf(hit) };
}

/** Whether two lists show the same hits in the same order. */
export const sameOrder = (a: SearchHit[], b: SearchHit[]) =>
  a.length === b.length && a.every((h, i) => h.chunkId === b[i]?.chunkId);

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
