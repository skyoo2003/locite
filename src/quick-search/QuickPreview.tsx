// SPDX-License-Identifier: GPL-3.0-or-later
import { Copy, ExternalLink, FolderSearch } from "lucide-react";
import type { MouseEvent } from "react";
import { t } from "../lib/i18n";
import type { SearchHit } from "../ipc/SearchHit";
import { Button } from "../ui/Button";
import { SourceChip } from "../ui/SourceChip";
import { Text } from "../ui/Text";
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
	onReveal(): void;
	/** As ⌘C: offers the passage alone or with the expanded text. */
	onCopyCitation(): void;
};

// The search field keeps focus and its keys; the buttons are for the pointer.
const keepFocus = (e: MouseEvent) => e.preventDefault();

/** The selected hit's name, folder and date, chip, actions, and its text in context. */
export function QuickPreview({
	hit,
	index,
	level,
	onLevel,
	copyChoice,
	onCopy,
	onOpen,
	onReveal,
	onCopyCitation,
}: Props) {
	const date = hitDate(hit);
	return (
		<aside className="quick-preview" aria-label={t("quick.preview")}>
			<div className="quick-preview-name">
				<Text variant="title3" as="h2">
					{hit.fileName}
				</Text>
			</div>
			<div className="quick-preview-meta">
				{date ? `${hit.folderLabel} · ${date}` : hit.folderLabel}
			</div>
			<SourceChip
				index={index}
				label={hit.fileName}
				location={hitPlace(hit)}
				onOpen={onOpen}
				tabIndex={-1}
			/>
			{/* biome-ignore lint/a11y/useSemanticElements: a few buttons, not a form */}
			<div
				className="quick-preview-actions"
				role="group"
				aria-label={t("detail.actions")}
			>
				<Button
					size="small"
					variant="primary"
					icon={ExternalLink}
					tabIndex={-1}
					onMouseDown={keepFocus}
					onClick={onOpen}
				>
					{t("search.keys.open")}
				</Button>
				<Button
					size="small"
					icon={FolderSearch}
					tabIndex={-1}
					onMouseDown={keepFocus}
					onClick={onReveal}
				>
					{t("search.keys.reveal")}
				</Button>
				<Button
					size="small"
					icon={Copy}
					tabIndex={-1}
					onMouseDown={keepFocus}
					onClick={onCopyCitation}
				>
					{t("search.keys.copy")}
				</Button>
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
