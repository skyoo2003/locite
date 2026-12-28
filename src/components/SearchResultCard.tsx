// SPDX-License-Identifier: GPL-3.0-or-later
import {
	ChevronRight,
	CircleCheck,
	FileImage,
	FileText,
	type LucideIcon,
} from "lucide-react";
import { VisuallyHidden } from "radix-ui";
import { locale, t } from "../lib/i18n";
import type { ReferencedBy } from "../ipc/ReferencedBy";
import type { SearchHit } from "../ipc/SearchHit";
import { matchedTerms, termSpans } from "../lib/quickSearch";
import { type Segment, splitHighlights } from "../lib/search";
import { Badge } from "../ui/Badge";
import "./SearchResultCard.css";

const IMAGE = new Set(["png", "jpg", "jpeg", "heic", "tif", "tiff"]);
const iconFor = (fileName: string): LucideIcon =>
	IMAGE.has(fileName.split(".").pop()?.toLowerCase() ?? "")
		? FileImage
		: FileText;

const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium" });

/** "p.12", or the section path when the file has no pages. */
export const hitPlace = (hit: SearchHit) =>
	hit.page !== null
		? t("card.page", { page: hit.page })
		: (hit.sectionPath ?? undefined);

/** "Referenced in p.3" for a result a reference brought in: the naming passage's page or last
 * section in the result's own document (`docId`), else its file name. */
export function referenceReason(
	by: ReferencedBy | null,
	docId: number,
): string | undefined {
	if (!by) return undefined;
	const place =
		(by.docId === docId &&
			(by.page !== null
				? t("card.page", { page: by.page })
				: by.sectionPath?.split(" > ").pop())) ||
		by.fileName;
	return t("reference.from", { place });
}

/** "p.12", then why a reference brought the hit in: "p.12 · Referenced in p.3". */
export const hitLocation = (hit: SearchHit) =>
	[hitPlace(hit), referenceReason(hit.referencedBy, hit.docId)]
		.filter(Boolean)
		.join(" · ") || undefined;

/** "p.12 · Contracts": the section path and the folder name, or the reference reason in its
 * place, give way to an ellipsis; the page never does. */
function HitLocation({ hit }: { hit: SearchHit }) {
	const where = hitPlace(hit);
	const place = where && `${where} · `;
	const paged = hit.page !== null;
	return (
		<span className="hit-where">
			{paged && <span className="hit-page">{place}</span>}
			<span className="hit-folder">
				{!paged && place}
				{referenceReason(hit.referencedBy, hit.docId) ?? hit.folderLabel}
			</span>
		</span>
	);
}

/** ["Q3 budget review", ".docx"]: the stem gives way to an ellipsis, the extension never does. */
export function splitExtension(fileName: string): [string, string] {
	const dot = fileName.lastIndexOf(".");
	return dot > 0 ? [fileName.slice(0, dot), fileName.slice(dot)] : [fileName, ""];
}

/** A file mtime in milliseconds, as a medium date. */
export const fileDate = (ms: number | null) =>
	ms !== null ? dateFormat.format(ms) : null;

export const hitDate = (hit: SearchHit) => fileDate(hit.modified);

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
	/** Quick search follows the pointer; the library, with a detail pane beside it, does not. */
	onHover?: () => void;
	onDoubleClick?: () => void;
	/** Other documents with this file name, folded under the row (library only). */
	versions?: {
		count: number;
		expanded: boolean;
		/** One of them was modified after the row's own document. */
		newer: boolean;
		onToggle(): void;
	};
	/** A version under its row that was modified last, after the row's own document. */
	newest?: boolean;
	/** A version shown under its row. */
	nested?: boolean;
	/** Marked for Compare (quick search) or a pack (library). ⌘-click marks or unmarks instead
	 * of opening. `markedLabel` tells screen readers what for. */
	marked?: boolean;
	onMark?: () => void;
	markedLabel?: string;
};

/** Two fixed-height lines: file, location, and date; then the snippet, at most two lines. */
export function SearchResultCard({
	hit,
	id,
	selected,
	onOpen,
	onHover,
	onDoubleClick,
	versions,
	newest,
	nested,
	marked,
	onMark,
	markedLabel = t("compare.marked"),
}: Props) {
	const Icon = marked ? CircleCheck : iconFor(hit.fileName);
	const date = hitDate(hit);
	const terms = matchedTerms(hit);
	const nameSegments = (part: string) =>
		splitHighlights(part, termSpans(part, terms));
	const [stem, ext] = splitExtension(hit.fileName);
	return (
		// Keys go through the search input (aria-activedescendant); a click opens the source.
		// biome-ignore lint/a11y/useKeyWithClickEvents: keyboard handled by the search input
		<div
			id={id}
			role="option"
			aria-selected={selected}
			tabIndex={-1}
			className={nested ? "hit hit-nested" : "hit"}
			data-marked={marked || undefined}
			onClick={(e) => (e.metaKey && onMark ? onMark() : onOpen())}
			onDoubleClick={onDoubleClick}
			// Results arriving or scrolling under a still pointer must not steal the selection. WebKit
			// sends a move then too, but one with no movement.
			onMouseMove={(e) => {
				if (!selected && (e.movementX || e.movementY)) onHover?.();
			}}
		>
			<Icon className="hit-icon" size={14} strokeWidth={1.5} aria-hidden />
			{marked && <VisuallyHidden.Root>{markedLabel}</VisuallyHidden.Root>}
			<div className="hit-line">
				<span className="hit-name" title={hit.fileName}>
					<span className="hit-name-stem">
						<Marked segments={nameSegments(stem)} as="b" />
					</span>
					<Marked segments={nameSegments(ext)} as="b" />
				</span>
				{/* Beside versions or a badge the location has no room; the detail pane shows it. */}
				{!versions && !newest && <HitLocation hit={hit} />}
				{newest && <Badge>{t("search.newestVersion")}</Badge>}
				{versions && (
					// Keys: → and ← in the search field. A click toggles without opening the file.
					// biome-ignore lint/a11y/useKeyWithClickEvents: keyboard handled by the search input
					// biome-ignore lint/a11y/noStaticElementInteractions: a control inside an option is invalid ARIA
					<span
						className="hit-versions"
						title={
							versions.expanded
								? undefined
								: t(versions.newer ? "search.newerVersion" : "search.versions")
						}
						data-expanded={versions.expanded || undefined}
						onClick={(e) => {
							e.stopPropagation();
							versions.onToggle();
						}}
					>
						<ChevronRight
							className="hit-versions-chevron"
							size={12}
							strokeWidth={1.5}
							aria-hidden
						/>
						{/* Collapsed, the word is for screen readers and the tooltip; the file name needs the room. */}
						{versions.expanded ? (
							t("search.hideVersions")
						) : (
							<>
								<VisuallyHidden.Root>{t("search.versions")}</VisuallyHidden.Root>
								<Badge>
									{versions.count}
									{versions.newer && ` · ${t("search.newer")}`}
								</Badge>
							</>
						)}
					</span>
				)}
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
