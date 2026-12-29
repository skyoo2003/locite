// SPDX-License-Identifier: GPL-3.0-or-later
import { expect, it } from "vitest";
import { nearestFirst, pageAt, pageScale } from "./layout";

const A4 = { width: 600, height: 800 };

it("fits the first page and any wider one, and gives the rest the first page's scale", () => {
	expect(pageScale(900, A4, A4)).toBe(1.5);
	expect(pageScale(900, A4, { width: 300, height: 400 })).toBe(1.5);
	expect(pageScale(900, A4, { width: 1200, height: 800 })).toBe(0.75);
	expect(pageScale(9000, A4, A4)).toBe(2);
	expect(pageScale(60, A4, A4)).toBe(0.5);
	expect(pageScale(0, A4, A4)).toBe(1);
});

it("finds the page at a height, and stays on the first and last past the ends", () => {
	const top = (n: number) => (n - 1) * 100;
	expect([-50, 0, 99, 100, 250, 9999].map((y) => pageAt(y, 5, top))).toEqual([
		1, 1, 1, 2, 3, 5,
	]);
});

it("runs one job at a time, nearest first, past a failed one, and never one taken back", async () => {
	const ran: number[] = [];
	const add = nearestFirst(() => 5);
	const job = (n: number) => async () => {
		ran.push(n);
		await Promise.resolve();
		if (n === 5) throw new Error("bad page");
	};
	add(2, job(2));
	add(9, job(9))();
	add(6, job(6));
	add(5, job(5));
	await new Promise((r) => setTimeout(r, 0));
	expect(ran).toEqual([5, 6, 2]);
});
