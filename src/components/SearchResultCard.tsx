// SPDX-License-Identifier: GPL-3.0-or-later
import { FileImage, FileText, type LucideIcon } from "lucide-react";
import { locale, t } from "../i18n";
import type { SearchHit } from "../ipc/SearchHit";
import { matchedTerms, termSpans } from "../quickSearch";
import { type Segment, splitHighlights } from "../search";
import "./search-result.css";

const IMAGE = new Set(["png", "jpg", "jpeg", "heic", "tif", "tiff"]);
const iconFor = (fileName: string): LucideIcon =>
	IMAGE.has(fileName.split(".").pop()?.toLowerCase() ?? "")
		? FileImage
		: FileText;

const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });

/** "p.12 · Contracts", or the section path when the file has no pages. */
export function hitLocation(hit: SearchHit): string {
	const where =
		hit.page !== null ? t("card.page", { page: hit.page }) : hit.sectionPath;
	return where ? `${where} · ${hit.folderLabel}` : hit.folderLabel;
}

export const hitDate = (hit: SearchHit) =>
	hit.modified !== null ? dateFormat.format(hit.modified) : null;

export function Marked({ segments, as }: { segments: Segment[]; as: "mark" | "b" }) {
	return segments.map((s, i) => {
		const Tag = s.match ? as : "span";
		// biome-ignore lint/suspicious/noArrayIndexKey: segments are static per render
		return <Tag key={i}>{s.text}</Tag>;
	});
}

type Props = {
	hit: SearchHit;
	id: string;
	selected: boolean;
	onOpen: () => void;
	onHover: () => void;
};

/** Two fixed-height lines: file, location, and date; then the snippet, at most two lines. */
export function SearchResultCard({ hit, id, selected, onOpen, onHover }: Props) {
	const Icon = iconFor(hit.fileName);
	const date = hitDate(hit);
	const name = splitHighlights(
		hit.fileName,
		termSpans(hit.fileName, matchedTerms(hit)),
	);
	return (
		// Keys go through the search input (aria-activedescendant); a click opens the source.
		// biome-ignore lint/a11y/useKeyWithClickEvents: keyboard handled by the search input
		<div
			id={id}
			role="option"
			aria-selected={selected}
			tabIndex={-1}
			className="hit"
			onClick={onOpen}
			// Move, not enter: results arriving under a still pointer must not steal the selection.
			onMouseMove={selected ? undefined : onHover}
		>
			<Icon className="hit-icon" size={14} strokeWidth={1.5} aria-hidden />
			<div className="hit-line">
				<span className="hit-name">
					<Marked segments={name} as="b" />
				</span>
				<span className="hit-where">{hitLocation(hit)}</span>
				{date && <span className="hit-date">{date}</span>}
			</div>
			<p className="hit-snippet" data-selectable>
				<Marked
					segments={splitHighlights(hit.snippet, hit.highlights)}
					as="mark"
				/>
			</p>
		</div>
	);
}
