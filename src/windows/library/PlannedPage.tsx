// SPDX-License-Identifier: GPL-3.0-or-later
import { MessageSquareText } from "lucide-react";
import { APP_NAME } from "../../brand";
import { t } from "../../lib/i18n";
import { EmptyState } from "../../ui/EmptyState";

const PAGES = {
	ask: { icon: MessageSquareText, text: "planned.ask" },
} as const;

/** Ask has no library page yet. A neutral note, no prompt. */
export function PlannedPage({ kind }: { kind: keyof typeof PAGES }) {
	const p = PAGES[kind];
	return (
		<EmptyState
			icon={p.icon}
			title={t("planned.title")}
			description={t(p.text, { app: APP_NAME })}
		/>
	);
}
