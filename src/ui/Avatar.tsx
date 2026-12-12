// SPDX-License-Identifier: GPL-3.0-or-later
import { FileText } from "lucide-react";
import "./Chat.css";

/** The app's mark beside answers and in the Ask header. Decorative: the text around it names the
 * speaker. */
export function Avatar({ size = "regular" }: { size?: "regular" | "large" }) {
	return (
		<span className={`avatar avatar-${size}`} aria-hidden>
			<FileText size={size === "large" ? 18 : 14} strokeWidth={1.75} />
		</span>
	);
}
