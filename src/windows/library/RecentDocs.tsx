// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { APP_NAME } from "../../brand";
import { locale, t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { RecentDoc } from "../../ipc/RecentDoc";
import { Button } from "../../ui/Button";
import { DocList, type DocRow } from "./DocList";
import { useDocs } from "./useDocs";

const dateTime = new Intl.DateTimeFormat(locale, {
	dateStyle: "medium",
	timeStyle: "short",
});

/** "Work · Opened Nov 24, 2026, 3:05 PM", and whether the content changed since. */
const note = (doc: RecentDoc) =>
	[
		doc.folderLabel,
		t("recent.opened", { when: dateTime.format(doc.openedAt * 1000) }),
		doc.changedSince && t("recent.changed", { app: APP_NAME }),
	]
		.filter(Boolean)
		.join(" · ");

export const recentRow = (doc: RecentDoc): DocRow => ({
	...doc,
	note: note(doc),
	terms: [],
});

/** The documents opened last; nothing when there are none. */
export function RecentDocs({ openMethod }: { openMethod: OpenMethod }) {
	const docs = useDocs<RecentDoc>("recent_docs");
	if (docs.length === 0) return null;
	return (
		<DocList
			title={t("recent.title")}
			heading="h2"
			rows={docs.map(recentRow)}
			openMethod={openMethod}
		>
			<p className="doc-list-note">
				{t("recent.note")}{" "}
				<Button
					size="small"
					variant="plain"
					onClick={() => void invoke("open_settings", { pane: "privacy" })}
				>
					{t("recent.settings")}
				</Button>
			</p>
		</DocList>
	);
}
