// SPDX-License-Identifier: GPL-3.0-or-later
import { Copy, ExternalLink, FolderSearch } from "lucide-react";
import { HitContext } from "../../components/HitContext";
import { PiiPreview } from "../../components/PiiPreview";
import type { CopyGuard } from "../../lib/copyGuard";
import {
	hitDate,
	hitPlace,
	splitExtension,
} from "../../components/SearchResultCard";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { SearchHit } from "../../ipc/SearchHit";
import { Button } from "../../ui/Button";
import { Popover } from "../../ui/Popover";
import { SourceChip } from "../../ui/SourceChip";
import { Text } from "../../ui/Text";
import type { HitCommand } from "../../lib/searchCommands";
import { FavoriteButton, type Favorites } from "./Favorites";
import { RelatedDocs } from "./RelatedDocs";
import { hitFolder } from "./resultList";

type Props = {
	hit: SearchHit;
	/** The hit's place in the list, 1-based, as its chip shows it. */
	index: number;
	act(cmd: HitCommand, hit: SearchHit): void;
	onCopy(): void;
	/** Its preview opens from the Copy button. */
	guard: CopyGuard;
	/** Where a related document opens. */
	openMethod: OpenMethod;
	favorites: Favorites;
};

const kind = (fileName: string) => {
	const ext = splitExtension(fileName)[1].slice(1);
	return ext
		? t("detail.kind", { ext: ext.toUpperCase() })
		: t("detail.kindUnknown");
};

/** The selected hit: file header, its chip, the passage in context, and what to do with it. */
export function SearchDetail({
	hit,
	index,
	act,
	onCopy,
	guard,
	openMethod,
	favorites,
}: Props) {
	const date = hitDate(hit);
	return (
		<section className="search-detail" aria-label={t("detail.label")}>
			<header className="search-detail-header">
				<Text variant="title3" as="h2" selectable>
					{hit.fileName}
				</Text>
				<p className="search-detail-meta">
					<span className="search-detail-path" data-selectable>
						{hitFolder(hit)}
					</span>
					<span>{kind(hit.fileName)}</span>
					{date && <span>{t("card.modified", { date })}</span>}
				</p>
				<SourceChip
					index={index}
					label={hit.fileName}
					location={hitPlace(hit)}
					onOpen={() => act("open", hit)}
				/>
			</header>
			<div
				className="search-detail-actions"
				role="toolbar"
				aria-label={t("detail.actions")}
			>
				<Button
					variant="primary"
					icon={ExternalLink}
					onClick={() => act("open", hit)}
				>
					{t("search.keys.open")}
				</Button>
				<Button
					icon={FolderSearch}
					onClick={() => act("reveal", hit)}
				>
					{t("search.keys.reveal")}
				</Button>
				<Popover
					open={guard.pending !== null}
					onOpenChange={(open) => !open && guard.cancel()}
					className="search-pii"
					align="end"
					trigger={
						<Button
							icon={Copy}
							// While the preview is open, a click on its anchor closes it.
							onClick={() => guard.pending === null && onCopy()}
						>
							{t("search.keys.copy")}
						</Button>
					}
				>
					{guard.pending && (
						<PiiPreview
							pending={guard.pending}
							onToggle={guard.toggle}
							onCopy={() => void guard.confirm()}
							onCancel={guard.cancel}
						/>
					)}
				</Popover>
				<FavoriteButton docId={hit.docId} favorites={favorites} />
			</div>
			<HitContext
				hit={hit}
				className="search-detail-text text text-reading"
				label={t("detail.context")}
			/>
			<RelatedDocs docId={hit.docId} openMethod={openMethod} />
		</section>
	);
}
