// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import { AirGapPanel } from "./SecurityPanel";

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
