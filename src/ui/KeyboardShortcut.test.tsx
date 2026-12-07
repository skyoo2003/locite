// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { catalogs } from "../lib/i18n";
import {
	accelKeys,
	KeyboardShortcut,
	matchesAccel,
	shortcutGlyphs,
} from "./KeyboardShortcut";
import { SHORTCUTS } from "./shortcuts";

afterEach(cleanup);

describe("KeyboardShortcut", () => {
	it("orders modifiers ⌃⌥⇧⌘ whatever the prop order, then the uppercased key", () => {
		render(
			<KeyboardShortcut
				keys={{ meta: true, shift: true, alt: true, ctrl: true, key: "k" }}
				label="Control Option Shift Command K"
			/>,
		);
		const kbd = screen.getByRole("img", {
			name: "Control Option Shift Command K",
		});
		expect(kbd.textContent).toBe("⌃⌥⇧⌘K");
	});

	it("maps named keys to glyphs", () => {
		expect(shortcutGlyphs({ meta: true, shift: true, key: "k" })).toBe("⇧⌘K");
		expect(shortcutGlyphs({ key: "Enter" })).toBe("↩");
		expect(shortcutGlyphs({ ctrl: true, key: " " })).toBe("⌃␣");
		expect(shortcutGlyphs({ key: "ArrowLeft" })).toBe("←");
	});
});

describe("accelerators from src/ui/shortcuts.ts", () => {
	it("parse into keys", () => {
		expect(accelKeys("Ctrl+CmdOrCtrl+S")).toEqual({
			key: "s",
			meta: true,
			ctrl: true,
			shift: false,
			alt: false,
		});
		expect(shortcutGlyphs(accelKeys(SHORTCUTS.reveal.accel))).toBe("⌘↩");
		expect(shortcutGlyphs(accelKeys(SHORTCUTS.settings.accel))).toBe("⌘,");
	});

	it("match only the exact modifiers", () => {
		const key = (k: string, mods: Partial<KeyboardEvent> = {}) => ({
			key: k,
			metaKey: false,
			...mods,
		});
		expect(matchesAccel(key("c", { metaKey: true }), SHORTCUTS.copy.accel)).toBe(true);
		expect(matchesAccel(key("C", { metaKey: true, shiftKey: true }), SHORTCUTS.copy.accel)).toBe(
			false,
		);
		expect(matchesAccel(key("["), SHORTCUTS.back.accel)).toBe(false);
	});

	it("each have a label in both languages", () => {
		for (const [id, s] of Object.entries(SHORTCUTS))
			if (s.sheet) {
				expect(catalogs.en).toHaveProperty(`shortcuts.${id}`);
				expect(catalogs.ko).toHaveProperty(`shortcuts.${id}`);
			}
	});
});
