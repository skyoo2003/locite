// SPDX-License-Identifier: GPL-3.0-or-later
import "./KeyboardShortcut.css";

export type ShortcutKeys = {
	ctrl?: boolean;
	alt?: boolean;
	shift?: boolean;
	meta?: boolean;
	/** A `KeyboardEvent.key` value. */
	key: string;
};

export type KeyboardShortcutProps = {
	keys: ShortcutKeys;
	/** Spoken name, such as "Command Shift K"; the glyphs alone read poorly. */
	label?: string;
};

const KEY_GLYPHS: Record<string, string> = {
	Enter: "↩",
	Escape: "⎋",
	Backspace: "⌫",
	Tab: "⇥",
	ArrowUp: "↑",
	ArrowDown: "↓",
	ArrowLeft: "←",
	ArrowRight: "→",
	" ": "␣",
};

/** A Tauri accelerator from src/ui/shortcuts.ts, such as `Ctrl+CmdOrCtrl+S`, as keys. */
export function accelKeys(accel: string): ShortcutKeys {
	const parts = accel.split("+");
	const key = parts.pop() ?? "";
	const has = (m: string) => parts.includes(m);
	return {
		key: key.length === 1 ? key.toLowerCase() : key,
		meta: has("CmdOrCtrl") || has("Cmd"),
		ctrl: has("Ctrl"),
		shift: has("Shift"),
		alt: has("Alt"),
	};
}

type KeyEvent = {
	key: string;
	metaKey: boolean;
	ctrlKey?: boolean;
	shiftKey?: boolean;
	altKey?: boolean;
};

/** True when `e` is exactly `accel`: same key, same modifiers, no extra ones. */
export function matchesAccel(e: KeyEvent, accel: string): boolean {
	const k = accelKeys(accel);
	return (
		e.key.toLowerCase() === k.key.toLowerCase() &&
		e.metaKey === !!k.meta &&
		!!e.ctrlKey === !!k.ctrl &&
		!!e.shiftKey === !!k.shift &&
		!!e.altKey === !!k.alt
	);
}

/** Glyphs in macOS order: ⌃⌥⇧⌘, then the key. */
export function shortcutGlyphs({ ctrl, alt, shift, meta, key }: ShortcutKeys) {
	const keyGlyph =
		KEY_GLYPHS[key] ?? (key.length === 1 ? key.toUpperCase() : key);
	return `${ctrl ? "⌃" : ""}${alt ? "⌥" : ""}${shift ? "⇧" : ""}${meta ? "⌘" : ""}${keyGlyph}`;
}

export function KeyboardShortcut({ keys, label }: KeyboardShortcutProps) {
	return (
		<kbd className="kbd" role={label ? "img" : undefined} aria-label={label}>
			{shortcutGlyphs(keys)}
		</kbd>
	);
}
