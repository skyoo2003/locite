// SPDX-License-Identifier: GPL-3.0-or-later
import { t } from "../i18n";
import type { SearchHit } from "../ipc/SearchHit";
import { SourceChip } from "../ui/SourceChip";
import { HitContext } from "../components/HitContext";
import { hitDate, hitPlace } from "../components/SearchResultCard";

type Props = { hit: SearchHit; index: number; onOpen(): void };

/** The selected hit's chip, folder and date, and its text in context. */
export function QuickPreview({ hit, index, onOpen }: Props) {
	const date = hitDate(hit);
	return (
		<aside className="quick-preview" aria-label={t("quick.preview")}>
			<SourceChip
				index={index}
				label={hit.fileName}
				location={hitPlace(hit)}
				onOpen={onOpen}
				tabIndex={-1}
			/>
			<div className="quick-preview-meta">
				{date ? `${hit.folderLabel} · ${date}` : hit.folderLabel}
			</div>
			<HitContext
				hit={hit}
				className="quick-preview-text"
				label={t("detail.context")}
			/>
		</aside>
	);
}
