// SPDX-License-Identifier: GPL-3.0-or-later
import { expect, it } from "vitest";
import { sha256Hex, toViewportRect } from "./geometry";

it("scales a normalized rect to the viewport", () => {
	expect(toViewportRect([0.1, 0.25, 0.6, 0.5], { width: 600, height: 800 })).toEqual({
		left: 60,
		top: 200,
		width: 300,
		height: 200,
	});
	expect(toViewportRect([0, 0, 1, 1], { width: 100, height: 100 })).toEqual({
		left: 0,
		top: 0,
		width: 100,
		height: 100,
	});
});

it("hashes bytes as lowercase hex SHA-256", async () => {
	expect(await sha256Hex(new TextEncoder().encode("abc"))).toBe(
		"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
	);
});
