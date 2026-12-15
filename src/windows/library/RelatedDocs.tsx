// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useState } from "react";
import { referenceReason } from "../../components/SearchResultCard";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { RelatedDoc } from "../../ipc/RelatedDoc";
import { openMode, searchErrorKey } from "../../lib/searchCommands";
import { Text } from "../../ui/Text";

/** Why a document is related: "Referenced in a.pdf · Same folder · Shared keywords: a, b", or
 * "Similar content". */
export function relatedReason(doc: RelatedDoc): string {
	const parts = [
		referenceReason(doc.referencedBy, doc.docId),
		doc.sameFolder && t("related.sameFolder"),
		doc.sharedTerms.length > 0 &&
			t("related.sharedTerms", { terms: doc.sharedTerms.join(", ") }),
	].filter((p): p is string => typeof p === "string");
	return parts.length > 0 ? parts.join(" · ") : t("related.similar");
}

/** Documents related to the selected hit's document; hidden when there are none. A row opens
 * its document the way Return opens a hit, with the shared keywords marked. */
export function RelatedDocs({
	docId,
	openMethod,
}: {
	docId: number;
	openMethod: OpenMethod;
}) {
	const [docs, setDocs] = useState<RelatedDoc[]>([]);
	const [error, setError] = useState<string | null>(null);
	const heading = useId();
	useEffect(() => {
		// A reply for a document no longer selected is dropped.
		let current = true;
		setDocs([]);
		setError(null);
		invoke<RelatedDoc[]>("related_docs", { docId }).then(
			(d) => current && setDocs(d),
			() => current && setDocs([]),
		);
		return () => {
			current = false;
		};
	}, [docId]);
	if (docs.length === 0) return null;
	const open = (doc: RelatedDoc) =>
		invoke("open_source", {
			chunkId: doc.chunkId,
			mode: openMode("open", openMethod),
			terms: doc.sharedTerms,
		}).then(
			() => setError(null),
			(e) => setError(t(searchErrorKey(e))),
		);
	return (
		<section className="related-docs" aria-labelledby={heading}>
			<Text variant="headline" as="h3" id={heading}>
				{t("related.title")}
			</Text>
			<ul>
				{docs.map((doc) => (
					<li key={doc.docId}>
						<button
							type="button"
							className="related-doc"
							onClick={() => void open(doc)}
						>
							<span className="related-doc-name">{doc.fileName}</span>
							<span className="related-doc-reason">{relatedReason(doc)}</span>
						</button>
					</li>
				))}
			</ul>
			{error && <p role="alert">{error}</p>}
		</section>
	);
}
