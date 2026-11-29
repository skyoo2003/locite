// SPDX-License-Identifier: GPL-3.0-or-later
import {
	Columns2,
	Copy,
	ExternalLink,
	EyeOff,
	FolderSearch,
	PanelRight,
} from "lucide-react";
import { HitContext } from "../components/HitContext";
import { hitDate, hitPlace } from "../components/SearchResultCard";
import { t } from "../i18n";
import type { SearchHit } from "../ipc/SearchHit";
import { Button } from "../ui/Button";
import { SourceChip } from "../ui/SourceChip";
import { Text } from "../ui/Text";
import { hitFolder } from "./resultList";

type Props = {
	hit: SearchHit;
	/** The hit's place in the list, 1-based, as its chip shows it. */
	index: number;
	act(cmd: "open" | "reveal" | "copy", hit: SearchHit): void;
};

const kind = (fileName: string) => {
	const dot = fileName.lastIndexOf(".");
	return dot > 0
		? t("detail.kind", { ext: fileName.slice(dot + 1).toUpperCase() })
		: t("detail.kindUnknown");
};

/** The selected hit: file header, its chip, the passage in context, and what to do with it. */
export function SearchDetail({ hit, index, act }: Props) {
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
					size="small"
					variant="primary"
					icon={ExternalLink}
					onClick={() => act("open", hit)}
				>
					{t("search.keys.open")}
				</Button>
				<Button size="small" icon={PanelRight} disabled>
					{t("detail.viewer")}
				</Button>
				<Button
					size="small"
					icon={FolderSearch}
					onClick={() => act("reveal", hit)}
				>
					{t("search.keys.reveal")}
				</Button>
				<Button size="small" icon={Copy} onClick={() => act("copy", hit)}>
					{t("search.keys.copy")}
				</Button>
				<Button size="small" icon={EyeOff} disabled>
					{t("detail.copyMasked")}
				</Button>
				<Button size="small" icon={Columns2} disabled>
					{t("detail.compare")}
				</Button>
			</div>
			<p className="search-detail-later">{t("detail.later")}</p>
			<HitContext
				hit={hit}
				className="search-detail-text text text-reading"
				label={t("detail.context")}
			/>
		</section>
	);
}
