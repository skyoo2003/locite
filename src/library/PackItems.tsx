// SPDX-License-Identifier: GPL-3.0-or-later
// A pack's excerpts as a list: `[n] Document A, p.7`, a masked badge, and the snippet.
import type { ReactNode } from "react";
import { t } from "../lib/i18n";
import type { PackItem } from "../ipc/PackItem";
import { Badge } from "../ui/Badge";

/** "Document A, p.7, 12. Term", as the Markdown export writes it. */
export const packHead = (it: PackItem) =>
	[
		it.file_label,
		it.page !== null && t("card.page", { page: it.page }),
		it.section,
	]
		.filter(Boolean)
		.join(", ");

/** `action` adds a control to each item's head, such as the viewer's Copy. */
export function PackItems({
	items,
	label,
	action,
}: {
	items: PackItem[];
	label: string;
	action?: (item: PackItem) => ReactNode;
}) {
	return (
		<ol className="pack-items" aria-label={label}>
			{items.map((it) => (
				<li key={it.cite_no} className="pack-item">
					<div className="pack-item-head">
						<span className="pack-item-no">[{it.cite_no}]</span>
						<span className="pack-item-source">{packHead(it)}</span>
						{it.masked && <Badge tone="warning">{t("pack.masked")}</Badge>}
						{action?.(it)}
					</div>
					<p className="pack-item-snippet" data-selectable>
						{it.snippet}
					</p>
				</li>
			))}
		</ol>
	);
}
