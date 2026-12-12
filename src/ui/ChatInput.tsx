// SPDX-License-Identifier: GPL-3.0-or-later
import { ArrowRight } from "lucide-react";
import type { ComponentPropsWithRef, ReactNode } from "react";
import "./Chat.css";

type Props = {
	/** The field: a TextField or SearchField (anything with `.field-box`). */
	children: ReactNode;
	sendLabel: string;
	/** No send button without it. */
	onSend?: () => void;
	sendDisabled?: boolean;
} & Omit<ComponentPropsWithRef<"div">, "children">;

/** The input bar under a chat: the field and a send button. */
export function ChatInput({
	children,
	sendLabel,
	onSend,
	sendDisabled,
	className,
	...rest
}: Props) {
	return (
		<div {...rest} className={`chat-input ${className ?? ""}`}>
			{children}
			{onSend && (
				<button
					type="button"
					className="chat-input-send"
					aria-label={sendLabel}
					title={sendLabel}
					disabled={sendDisabled}
					// Return in the field sends; the button is for the pointer, and the field keeps focus.
					tabIndex={-1}
					onMouseDown={(e) => e.preventDefault()}
					onClick={onSend}
				>
					<ArrowRight size={18} strokeWidth={2} aria-hidden />
				</button>
			)}
		</div>
	);
}
