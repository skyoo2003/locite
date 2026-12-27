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

it("the opened documents switch saves, and Clear says what it did", async () => {
	const f = baseFixture();
	installMockIpc("settings", f);
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<AirGapPanel airGap={{ on: true, set: () => {}, error: null }} />);
	const sw = screen.getByRole("switch", { name: "Remember opened documents" });
	const clear = screen.getByRole("button", { name: "Clear History" });
	await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
	await waitFor(() => expect(clear).toHaveProperty("disabled", false));
	await user.click(clear);
	expect(await screen.findByText("History cleared.")).toBeTruthy();
	f.fail.clear_history = "internal";
	await user.click(clear);
	expect(await screen.findByText(/Could not clear the history/)).toBeTruthy();
	expect(screen.queryByText("History cleared.")).toBeNull();
	await user.click(sw);
	await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("false"));
	expect(clear).toHaveProperty("disabled", true);
	const sets = invoke.mock.calls.filter(([c]) => c === "set_open_history");
	expect(sets.map(([, a]) => a)).toEqual([{ on: false }]);
});

it("searches are remembered only once asked for, and Clear works for them alone", async () => {
	const f = baseFixture();
	f.settings.openHistory = false;
	installMockIpc("settings", f);
	const user = userEvent.setup();
	render(<AirGapPanel airGap={{ on: true, set: () => {}, error: null }} />);
	const sw = screen.getByRole("switch", {
		name: "Remember searches you opened a document from",
	});
	const clear = screen.getByRole("button", { name: "Clear History" });
	await waitFor(() => expect(sw).toHaveProperty("disabled", false));
	expect(sw.getAttribute("aria-checked")).toBe("false");
	expect(clear).toHaveProperty("disabled", true);
	await user.click(sw);
	await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
	expect(f.settings).toMatchObject({ openHistory: false, queryHistory: true });
	expect(clear).toHaveProperty("disabled", false);
	await user.click(clear);
	expect(await screen.findByText("History cleared.")).toBeTruthy();
	await user.click(sw);
	await waitFor(() => expect(clear).toHaveProperty("disabled", true));
	expect(f.settings.queryHistory).toBe(false);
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

it("a vision model reads pages only after the user confirms the relaunch, and Apple Vision is the default", async () => {
	const f = baseFixture();
	f.models = [
		...f.models,
		{
			...llm(true),
			id: "Qwen3-VL-2B-Instruct",
			kind: "vision",
			license: "Apache-2.0",
		},
		{
			...llm(false),
			id: "gemma-4-E2B-it-vision",
			kind: "vision",
			license: "Apache-2.0",
			size: 3_349_516_256 + 986_833_664,
			files: [
				...llm(true).files.map((f) => ({ ...f, size: 3_349_516_256 })),
				...llm(false).files.map((f) => ({ ...f, size: 986_833_664 })),
			],
		},
	];
	installMockIpc("settings", f);
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<ModelsPanel airGap={{ on: true, set: () => {}, error: null }} />);
	const pages = await screen.findByRole("region", {
		name: "Page Reading Models",
	});
	// Installed is not picked: the system OCR stays in use.
	await within(pages).findByText("Qwen3-VL-2B-Instruct");
	// Gemma 4 vision shares its language model with the answer model: only the projector is left.
	expect(
		within(pages).getByText("Apache-2.0 · 987 MB", { exact: false }),
	).toBeTruthy();
	expect(within(pages).getAllByText("In Use")).toHaveLength(1);
	expect(within(pages).getByText("Apple Vision (built in)")).toBeTruthy();
	await user.click(
		within(pages).getByRole("button", { name: "Use This Model" }),
	);
	const dialog = await screen.findByRole("alertdialog");
	expect(
		within(dialog).getByText("Read pages with Qwen3-VL-2B-Instruct?"),
	).toBeTruthy();
	expect(invoke.mock.calls.filter(([c]) => c === "set_model")).toHaveLength(0);
	await user.click(
		within(dialog).getByRole("button", { name: "Restart and Use" }),
	);
	const sets = invoke.mock.calls.filter(([c]) => c === "set_model");
	expect(sets.map(([, a]) => a)).toEqual([
		{ kind: "vision", id: "Qwen3-VL-2B-Instruct" },
	]);
});
