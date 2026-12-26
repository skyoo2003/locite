// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { searchFixtures } from "../dev/fixtures/documents";
import { SearchResultCard } from "./SearchResultCard";

it("says on a folded row that one of its versions is newer", () => {
	const [hit] = searchFixtures("budget").hits;
	if (!hit) throw new Error("fixture has no hits");
	const badge = (newer: boolean) => {
		const { container, unmount } = render(
			<SearchResultCard
				hit={hit}
				id="hit-0"
				selected={false}
				onOpen={() => {}}
				versions={{ count: 2, expanded: false, newer, onToggle: () => {} }}
			/>,
		);
		const text = container.querySelector(".badge")?.textContent;
		unmount();
		return text;
	};
	expect(badge(true)).toBe("2 · Newer");
	expect(badge(false)).toBe("2");
});
