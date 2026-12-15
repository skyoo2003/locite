// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { APP_NAME } from "../../brand";
import { installMockIpc } from "../../dev/mockIpc";
import { OpenMethodSetting } from "./OpenMethodSetting";

it("saves where results open through set_open_method", async () => {
	installMockIpc("settings", baseFixture());
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<OpenMethodSetting />);
	const select = screen.getByRole("combobox", { name: "Open results in" });
	await waitFor(() => expect(select).toHaveProperty("disabled", false));
	expect(select.textContent).toContain(`${APP_NAME} viewer`);
	await user.click(select);
	await user.click(await screen.findByRole("option", { name: "Default app" }));
	await waitFor(() => expect(select.textContent).toContain("Default app"));
	const sets = invoke.mock.calls.filter(([c]) => c === "set_open_method");
	expect(sets.map(([, a]) => a)).toEqual([{ method: "app" }]);
});
