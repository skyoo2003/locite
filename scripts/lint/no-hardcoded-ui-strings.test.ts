// SPDX-License-Identifier: GPL-3.0-or-later
// The rule runs through Biome, as `pnpm lint` runs it on src/.
import { spawnSync } from "node:child_process";
import { expect, it } from "vitest";

function flagged(file: string): number {
	const r = spawnSync("node_modules/.bin/biome", ["lint", `scripts/lint/fixtures/${file}`], {
		encoding: "utf8",
	});
	return (r.stderr + r.stdout).match(/UI text must come from t\(\)/g)?.length ?? 0;
}

it("flags letters in JSX text, string children, templates, and read-aloud props", () => {
	expect(flagged("hardcoded.tsx")).toBe(6);
});

it("allows t(), symbols, class names, and interpolation-only templates", () => {
	expect(flagged("translated.tsx")).toBe(0);
});
