// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ChatBubble, ChatTyping } from "./ChatBubble";
import { ChatInput } from "./ChatInput";

describe("ChatBubble", () => {
	it("puts the avatar beside answers only, and names the speaker for screen readers", () => {
		const { container } = render(
			<>
				<ChatBubble side="question" speaker="Question:">
					Why?
				</ChatBubble>
				<ChatBubble side="answer" speaker="Answer:">
					Because.
				</ChatBubble>
			</>,
		);
		const [question, answer] = container.querySelectorAll(".chat-bubble");
		expect(question?.textContent).toBe("Question:Why?");
		expect(question?.closest(".chat-answer-row")).toBeNull();
		expect(answer?.textContent).toBe("Answer:Because.");
		expect(
			answer?.closest(".chat-answer-row")?.querySelector(".avatar"),
		).not.toBeNull();
	});

	it("reads the typing indicator as its label, not as dots", () => {
		const { container } = render(<ChatTyping label="Writing the answer…" />);
		expect(container.textContent).toBe("Writing the answer…");
	});
});

describe("ChatInput", () => {
	it("sends on click and keeps focus in the field", async () => {
		const onSend = vi.fn();
		render(
			<ChatInput sendLabel="Ask" onSend={onSend}>
				<input aria-label="Question" />
			</ChatInput>,
		);
		const field = screen.getByRole("textbox", { name: "Question" });
		field.focus();
		await userEvent.click(screen.getByRole("button", { name: "Ask" }));
		expect(onSend).toHaveBeenCalledOnce();
		expect(document.activeElement).toBe(field);
	});

	it("has no send button without onSend, and a disabled one when asked", () => {
		const { rerender } = render(
			<ChatInput sendLabel="Ask">
				<input aria-label="Question" />
			</ChatInput>,
		);
		expect(screen.queryByRole("button")).toBeNull();
		rerender(
			<ChatInput sendLabel="Ask" onSend={() => {}} sendDisabled>
				<input aria-label="Question" />
			</ChatInput>,
		);
		expect(screen.getByRole("button", { name: "Ask" })).toHaveProperty(
			"disabled",
			true,
		);
	});
});
