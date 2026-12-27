// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { type ReactNode, useId, useState } from "react";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import { openMode, searchErrorKey } from "../../lib/searchCommands";
import { Text } from "../../ui/Text";

export type DocRow = {
	docId: number;
	chunkId: number;
	fileName: string;
	/** The line under the name. */
	note: string;
	/** Words to mark in the viewer. */
	terms: string[];
};

/** A titled list of documents. A row opens its document the way Return opens a hit. */
export function DocList({
	title,
	heading,
	rows,
	openMethod,
	query,
	action,
	children,
}: {
	title: string;
	heading: "h2" | "h3";
	rows: DocRow[];
	openMethod: OpenMethod;
	/** The search the list is for, which opening a row keeps in the search history. */
	query?: string;
	/** A control at the end of each row. */
	action?(row: DocRow): ReactNode;
	children?: ReactNode;
}) {
	const [error, setError] = useState<string | null>(null);
	const id = useId();
	const open = ({ chunkId, terms }: DocRow) =>
		invoke("open_source", {
			chunkId,
			mode: openMode("open", openMethod),
			terms,
			query,
		}).then(
			() => setError(null),
			(e) => setError(t(searchErrorKey(e))),
		);
	return (
		<section className="doc-list" aria-labelledby={id}>
			<Text variant="headline" as={heading} id={id}>
				{title}
			</Text>
			<ul>
				{rows.map((row) => (
					<li key={row.docId}>
						<button
							type="button"
							className="doc-list-row"
							onClick={() => void open(row)}
						>
							<span className="doc-list-name">{row.fileName}</span>
							<span className="doc-list-note">{row.note}</span>
						</button>
						{action?.(row)}
					</li>
				))}
			</ul>
			{error && <p role="alert">{error}</p>}
			{children}
		</section>
	);
}
