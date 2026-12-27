// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { APP_NAME } from "../../brand";
import { FOLDERS_EVENT } from "../../lib/folders";
import { locale, t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { RecentDoc } from "../../ipc/RecentDoc";
import { Button } from "../../ui/Button";
import { DocList, type DocRow } from "./DocList";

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
	const [docs, setDocs] = useState<RecentDoc[]>([]);
	useEffect(() => {
		let latest = 0;
		const load = () => {
			const n = ++latest;
			const show = (d: RecentDoc[]) => {
				if (n === latest) setDocs(d);
			};
			invoke<RecentDoc[]>("recent_docs").then(show, () => show([]));
		};
		load();
		// Settings, another window, may have cleared the list.
		window.addEventListener("focus", load);
		const folders = listen(FOLDERS_EVENT, load);
		return () => {
			latest = -1;
			window.removeEventListener("focus", load);
			void folders.then((f) => f());
		};
	}, []);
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
