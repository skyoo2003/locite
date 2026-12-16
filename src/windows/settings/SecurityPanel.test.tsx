// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, type MockInstance, vi } from "vitest";
import { baseFixture, llm } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import { AirGapPanel, ModelsPanel } from "./SecurityPanel";

it("the copy warning switch saves through set_pii_warning", async () => {
	installMockIpc("settings", baseFixture());
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<AirGapPanel airGap={{ on: true, set: () => {}, error: null }} />);
	const sw = screen.getByRole("switch", {
		name: "Warn before copying sensitive details",
	});
	await waitFor(() => expect(sw).toHaveProperty("disabled", false));
	expect(sw.getAttribute("aria-checked")).toBe("true");
	await user.click(sw);
	await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("false"));
	const sets = invoke.mock.calls.filter(([c]) => c === "set_pii_warning");
	expect(sets.map(([, a]) => a)).toEqual([{ on: false }]);
});

it("models are grouped by role, and Use This Model picks an answer model without a restart", async () => {
	const f = baseFixture();
	const qwen = {
		...llm(true),
		id: "Qwen3-4B-Instruct-2507",
		license: "Apache-2.0",
	};
	f.models = [
		...f.models.filter((m) => m.kind !== "llm"),
		{ ...llm(true), active: true },
		qwen,
	];
	installMockIpc("settings", f);
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<ModelsPanel airGap={{ on: true, set: () => {}, error: null }} />);
	const answers = await screen.findByRole("region", { name: "Answer Models" });
	expect(screen.getByRole("region", { name: "Search Models" })).toBeTruthy();
	expect(screen.getByRole("region", { name: "Ranking Models" })).toBeTruthy();
	await user.click(
		await within(answers).findByRole("button", { name: "Use This Model" }),
	);
	const sets = invoke.mock.calls.filter(([c]) => c === "set_model");
	expect(sets.map(([, a]) => a)).toEqual([
		{ kind: "llm", id: "Qwen3-4B-Instruct-2507" },
	]);
	// No restart prompt: only an embedding model asks first.
	expect(screen.queryByRole("alertdialog")).toBeNull();
	await waitFor(() =>
		expect(within(answers).getAllByText("In Use")).toHaveLength(1),
	);
	expect(
		within(answers).getByRole("button", { name: "Use This Model" }),
	).toBeTruthy();
});
