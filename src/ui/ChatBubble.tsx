// SPDX-License-Identifier: GPL-3.0-or-later
import { VisuallyHidden } from "radix-ui";
import type { ComponentPropsWithRef, ReactNode } from "react";
import { Avatar } from "./Avatar";
import "./Chat.css";

type Props = {
	/** `question`: the user's, an accent bubble on the right. `answer`: a neutral bubble on the
	 * left, next to the avatar. */
	side: "question" | "answer";
	/** Who is speaking, for screen readers ("Question", "Answer"); the side shows it visually. */
	speaker: string;
	children: ReactNode;
} & Omit<ComponentPropsWithRef<"div">, "children">;

export function ChatBubble({
	side,
	speaker,
	children,
	className,
	...rest
}: Props) {
	const bubble = (
		<div
			{...rest}
			className={`chat-bubble ${className ?? ""}`}
			data-side={side}
		>
			<VisuallyHidden.Root>{speaker}</VisuallyHidden.Root>
			{children}
		</div>
	);
	if (side === "question") return bubble;
	return (
		<div className="chat-answer-row">
			<Avatar />
			{bubble}
		</div>
	);
}

/** Three dots while the answer model runs; `label` is read instead. Static with reduced motion.
 * It covers the wait only: answers never stream. */
export function ChatTyping({ label }: { label: string }) {
	return (
		<span className="chat-typing">
			<i aria-hidden />
			<i aria-hidden />
			<i aria-hidden />
			<VisuallyHidden.Root>{label}</VisuallyHidden.Root>
		</span>
	);
}
