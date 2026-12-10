// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { baseFixture } from "../dev/fixtures/state";
import { installMockIpc } from "../dev/mockIpc";
import { FolderAndSchedulePanel } from "./FolderAndSchedulePanel";

it("lists each folder from list_folders with its counts, and marks unavailable ones", async () => {
	const fixture = baseFixture();
	installMockIpc("settings", fixture);
	const logs = (["log", "info", "warn", "error"] as const).map((m) =>
		vi.spyOn(console, m),
	);
	render(<FolderAndSchedulePanel />);

	await screen.findByText("Archive", { selector: "strong" });
	for (const f of fixture.folders) {
		const label = screen.getByText(f.label, { selector: "strong" });
		const row = label.parentElement as HTMLElement;
		expect(row.textContent).toContain(`${f.failed} failed`);
		expect(row.textContent?.includes("(unavailable)")).toBe(
			f.status === "unavailable",
		);
	}
	const paths = fixture.folders.map((f) => f.path);
	for (const [msg] of logs.flatMap((l) => l.mock.calls))
		expect(paths.some((p) => String(msg).includes(p))).toBe(false);
});
