// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { FOLDERS_EVENT } from "../../lib/folders";

/** The documents `command` lists, read again on focus, on a folder change, and when `source`
 * changes; none when they cannot be read. */
export function useDocs<T>(command: string, source?: string): T[] {
	const [docs, setDocs] = useState<T[]>([]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: `source` is what the backend reads.
	useEffect(() => {
		let latest = 0;
		const load = () => {
			const n = ++latest;
			const show = (d: T[]) => {
				if (n === latest) setDocs(d);
			};
			invoke<T[]>(command).then(show, () => show([]));
		};
		load();
		// Settings, another window, may have cleared the history.
		window.addEventListener("focus", load);
		const folders = listen(FOLDERS_EVENT, load);
		return () => {
			latest = -1;
			window.removeEventListener("focus", load);
			void folders.then((f) => f());
		};
	}, [command, source]);
	return docs;
}
