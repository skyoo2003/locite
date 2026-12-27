// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { referenceReason } from "../../components/SearchResultCard";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { RelatedDoc } from "../../ipc/RelatedDoc";
import { DocList } from "./DocList";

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
 * with the shared keywords marked. */
export function RelatedDocs({
	docId,
	openMethod,
}: {
	docId: number;
	openMethod: OpenMethod;
}) {
	const [docs, setDocs] = useState<RelatedDoc[]>([]);
	useEffect(() => {
		// A reply for a document no longer selected is dropped.
		let current = true;
		setDocs([]);
		invoke<RelatedDoc[]>("related_docs", { docId }).then(
			(d) => current && setDocs(d),
			() => current && setDocs([]),
		);
		return () => {
			current = false;
		};
	}, [docId]);
	if (docs.length === 0) return null;
	return (
		<DocList
			title={t("related.title")}
			heading="h3"
			rows={docs.map((doc) => ({
				...doc,
				note: relatedReason(doc),
				terms: doc.sharedTerms,
			}))}
			openMethod={openMethod}
		/>
	);
}
