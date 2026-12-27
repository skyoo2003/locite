// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Star } from "lucide-react";
import { type MouseEvent, useCallback, useEffect, useRef, useState } from "react";
import { FOLDERS_EVENT } from "../../lib/folders";
import { t } from "../../lib/i18n";
import type { FavoriteDoc } from "../../ipc/FavoriteDoc";
import type { OpenMethod } from "../../ipc/OpenMethod";
import { Button } from "../../ui/Button";
import { IconButton } from "../../ui/IconButton";
import { DocList, type DocRow } from "./DocList";

export type Favorites = ReturnType<typeof useFavorites>;

/** The window's one copy of the favorites, which every star and the list read.
 * `onError` gets what to say when a save fails, and null when the next one starts. */
export function useFavorites(onError: (message: string | null) => void) {
	const [docs, setDocs] = useState<FavoriteDoc[]>([]);
	const latest = useRef(0);
	const load = useCallback(() => {
		const n = ++latest.current;
		return invoke<FavoriteDoc[]>("favorites").then(
			(d) => {
				if (n === latest.current) setDocs(d);
			},
			// What was read before stays, so a star never turns off by itself.
			() => {},
		);
	}, []);
	useEffect(() => {
		void load();
		window.addEventListener("focus", load);
		const folders = listen(FOLDERS_EVENT, load);
		return () => {
			window.removeEventListener("focus", load);
			void folders.then((f) => f());
		};
	}, [load]);
	/** Resolves to whether it was saved. */
	const set = async (docId: number, on: boolean) => {
		onError(null);
		try {
			await invoke("set_favorite", { docId, on });
		} catch {
			onError(t("favorites.saveFailed"));
			return false;
		}
		await load();
		return true;
	};
	return { docs, load, set };
}

/** Marks a document as a favorite, or unmarks it. */
export function FavoriteButton({
	docId,
	favorites,
}: {
	docId: number;
	favorites: Favorites;
}) {
	const on = favorites.docs.some((d) => d.docId === docId);
	return (
		<Button
			icon={Star}
			className="favorite"
			aria-pressed={on}
			onClick={() => void favorites.set(docId, !on)}
		>
			{t("favorites.toggle")}
		</Button>
	);
}

/** The favorites, newest first; nothing when there are none. */
export function FavoriteDocs({
	favorites,
	openMethod,
	onEmptied,
}: {
	favorites: Favorites;
	openMethod: OpenMethod;
	/** The last row was removed with the keyboard, so focus needs a new place. */
	onEmptied(): void;
}) {
	const { docs, load, set } = favorites;
	useEffect(() => void load(), [load]);
	if (docs.length === 0) return null;

	const remove = async (docId: number, { currentTarget: star }: MouseEvent<HTMLElement>) => {
		const focused = document.activeElement === star;
		const row = star.closest("li");
		const next = row?.nextElementSibling ?? row?.previousElementSibling;
		if (!(await set(docId, false)) || !focused) return;
		if (next) next.querySelector<HTMLElement>(".favorite")?.focus();
		else onEmptied();
	};
	return (
		<DocList
			title={t("favorites.title")}
			heading="h2"
			rows={docs.map((d) => ({ ...d, note: d.folderLabel, terms: [] }))}
			openMethod={openMethod}
			action={({ docId, fileName }: DocRow) => (
				<IconButton
					icon={Star}
					className="favorite"
					label={t("favorites.row", { name: fileName })}
					aria-pressed
					onClick={(e) => void remove(docId, e)}
				/>
			)}
		/>
	);
}
