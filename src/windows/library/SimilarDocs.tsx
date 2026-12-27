// SPDX-License-Identifier: GPL-3.0-or-later
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { SuggestedDoc } from "../../ipc/SuggestedDoc";
import { DocList } from "./DocList";
import type { Favorites } from "./Favorites";
import { relatedReason } from "./RelatedDocs";
import { useDocs } from "./useDocs";

/** "Similar to plan.pdf · Shared keywords: a, b". A document only named in the other one says
 * just that: "Referenced in plan.pdf". */
const note = (doc: SuggestedDoc) =>
	[
		doc.sharedTerms.length > 0 &&
			t(doc.seedIsFavorite ? "suggested.favorite" : "suggested.opened", {
				name: doc.seedName,
			}),
		relatedReason(doc),
	]
		.filter(Boolean)
		.join(" · ");

/** Documents similar to the ones opened last and to the favorites; nothing when there are none.
 * A row opens with the shared keywords marked. */
export function SimilarDocs({
	favorites,
	openMethod,
}: {
	favorites: Favorites;
	openMethod: OpenMethod;
}) {
	const docs = useDocs<SuggestedDoc>(
		"suggested_docs",
		favorites.docs.map((d) => d.docId).join(),
	);
	if (docs.length === 0) return null;
	return (
		<DocList
			title={t("suggested.title")}
			heading="h2"
			rows={docs.map((doc) => ({ ...doc, note: note(doc), terms: doc.sharedTerms }))}
			openMethod={openMethod}
		/>
	);
}
