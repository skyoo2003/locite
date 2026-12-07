// SPDX-License-Identifier: GPL-3.0-or-later
import { t } from "../lib/i18n";
import type { SearchHit } from "../ipc/SearchHit";
import { SourceChip } from "../ui/SourceChip";
import { HitContext } from "../components/HitContext";
import { hitDate, hitPlace } from "../components/SearchResultCard";
import { KeyboardShortcut } from "../ui/KeyboardShortcut";
import { accelKeys } from "../ui/KeyboardShortcut";
import { SHORTCUTS } from "../ui/shortcuts";

type Props = {
	hit: SearchHit;
	index: number;
	/** Chunks of context on each side. */
	level: number;
	onLevel(level: number): void;
	/** ⌘C was pressed: offer the passage alone or with the expanded text. */
	copyChoice: boolean;
	/** `context`: chunks on each side to include, 0 for the passage alone. */
	onCopy(context: number): void;
	onOpen(): void;
};

/** The selected hit's chip, folder and date, and its text in context. */
export function QuickPreview({
	hit,
	index,
	level,
	onLevel,
	copyChoice,
	onCopy,
	onOpen,
}: Props) {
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
				level={level}
				onLevel={onLevel}
			/>
			{copyChoice && (
				// biome-ignore lint/a11y/useSemanticElements: a group of two buttons, not a form
				<div
					className="quick-copy-choice"
					role="group"
					aria-label={t("copy.label")}
				>
					<button type="button" tabIndex={-1} onClick={() => onCopy(level)}>
						<KeyboardShortcut keys={accelKeys(SHORTCUTS.open.accel)} />
						{t("copy.withContext")}
					</button>
					<button type="button" tabIndex={-1} onClick={() => onCopy(0)}>
						<KeyboardShortcut keys={accelKeys(SHORTCUTS.copy.accel)} />
						{t("copy.passageOnly")}
					</button>
				</div>
			)}
		</aside>
	);
}
