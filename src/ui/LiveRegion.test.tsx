// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LiveRegion, sentenceEnd, useSentences, useThrottled } from "./LiveRegion";

function Sentences({ stream }: { stream: string }) {
	return <LiveRegion text={useSentences(stream)} />;
}

function Throttled({ value }: { value: string }) {
	return <LiveRegion text={useThrottled(value, 10_000)} />;
}

afterEach(() => vi.useRealTimers());

describe("LiveRegion", () => {
	it("finds the end of the last complete sentence", () => {
		expect(sentenceEnd("The budget is 1.2 billion won. It rose")).toBe(30);
		expect(sentenceEnd("예산은 12억 원입니다. 작년보다")).toBe(13);
		expect(sentenceEnd("No sentence yet")).toBe(0);
	});

	it("announces a streaming answer one complete sentence at a time", () => {
		const { rerender } = render(<Sentences stream="The budget is" />);
		const region = screen.getByRole("status");
		expect(region.textContent).toBe("");
		rerender(<Sentences stream="The budget is 1.2 billion won. It ro" />);
		expect(region.textContent).toBe("The budget is 1.2 billion won.");
		rerender(<Sentences stream="The budget is 1.2 billion won. It rose 8%. Ne" />);
		expect(region.textContent).toBe("It rose 8%.");
		expect(region.getAttribute("aria-live")).toBe("polite");
	});

	it("reads a ticking counter at most every 10 seconds and keeps the last value", () => {
		vi.useFakeTimers();
		const { rerender } = render(<Throttled value="Indexing 0/480" />);
		const region = screen.getByRole("status");
		rerender(<Throttled value="Indexing 1/480" />);
		expect(region.textContent).toBe("Indexing 1/480");
		rerender(<Throttled value="Indexing 2/480" />);
		rerender(<Throttled value="Indexing 3/480" />);
		expect(region.textContent).toBe("Indexing 1/480");
		act(() => vi.advanceTimersByTime(10_000));
		expect(region.textContent).toBe("Indexing 3/480");
	});
});
