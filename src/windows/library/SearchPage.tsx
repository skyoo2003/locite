// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import {
	FolderPlus,
	Hourglass,
	PackageOpen,
	SearchX,
	TextSearch,
} from "lucide-react";
import { type ComponentProps, useEffect, useRef } from "react";
import { SearchResultCard } from "../../components/SearchResultCard";
import { t } from "../../lib/i18n";
import type { QueryFilter } from "../../ipc/QueryFilter";
import type { SearchHit } from "../../ipc/SearchHit";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { EmptyState } from "../../ui/EmptyState";
import { accelKeys, KeyboardShortcut } from "../../ui/KeyboardShortcut";
import { SHORTCUTS } from "../../ui/shortcuts";
import { ProgressBar } from "../../ui/ProgressBar";
import { SegmentedControl } from "../../ui/SegmentedControl";
import { Skeleton } from "../../ui/Skeleton";
import { Tag } from "../../ui/Tag";
import { Text } from "../../ui/Text";
import type { FirstIndex } from "../../lib/firstIndex";
import { newestVersion, removeFilter, type Sort, versionCount } from "./resultList";
import { DocList } from "./DocList";
import { FavoriteDocs, type Favorites } from "./Favorites";
import { RecentDocs, recentRow } from "./RecentDocs";
import { SearchDetail } from "./SearchDetail";
import { SimilarDocs } from "./SimilarDocs";
import { LiveRegion } from "../../ui/LiveRegion";
import type { LibrarySearch } from "./useLibrarySearch";

type Props = {
	query: string;
	/** Edits the toolbar field's text, as a chip's × or Clear All does. */
	onQueryChange(query: string): void;
	search: LibrarySearch;
	/** Says what is still to index, over the results. */
	partial: string | null;
	/** Set only when no folder is registered. The empty query then invites adding one. */
	onAddFolder?: () => void;
	/** Set while an empty library indexes for the first time. The page shows it in place of the hint. */
	firstIndex?: FirstIndex | null;
	/** Opens the export sheet with the marked results. */
	onExportMarks(): void;
	favorites: Favorites;
};

const filterLabel = (f: QueryFilter) => `${t(`filter.${f.key}`)}: ${f.value}`;

/** Filter chips over a 360px result list and the selected hit's detail. Keys go through the
 * toolbar field (aria-activedescendant). */
export function SearchPage({
	query,
	onQueryChange,
	search,
	partial,
	onAddFolder,
	firstIndex,
	onExportMarks,
	favorites,
}: Props) {
	const {
		update,
		results,
		opened,
		rows,
		hits,
		expanded,
		toggleVersions,
		sort,
		setSort,
		selected,
		setSelected,
		current,
		marks,
		toggleMark,
		act,
		error,
		status,
		reordered,
	} = search;
	const list = useRef<HTMLDivElement>(null);

	useEffect(() => {
		list.current
			?.querySelector(`#hit-${selected}`)
			?.scrollIntoView({ block: "nearest" });
	}, [selected]);

	if (!query.trim() && onAddFolder)
		return (
			<EmptyState
				icon={FolderPlus}
				title={t("search.firstRun")}
				description={t("search.firstRunNote")}
				action={
					<Button variant="primary" onClick={onAddFolder}>
						{t("toolbar.addFolder")}
					</Button>
				}
			/>
		);
	if (!query.trim() && firstIndex) return <FirstIndexing state={firstIndex} />;
	if (!query.trim())
		return (
			<div className="search-start">
				<div>
					<EmptyState
						icon={TextSearch}
						title={t("search.placeholder")}
						description={t("search.hint")}
					/>
					<FavoriteDocs
						favorites={favorites}
						openMethod={search.openMethod}
						// This focuses the search field.
						onEmptied={() => onQueryChange(query)}
					/>
					<RecentDocs openMethod={search.openMethod} />
					<SimilarDocs favorites={favorites} openMethod={search.openMethod} />
				</div>
			</div>
		);

	const filters = results?.filters ?? [];
	const clearAll = () =>
		onQueryChange(filters.reduce((q, f) => removeFilter(q, f), query));

	let at = 0;
	const card = (
		hit: SearchHit,
		extra?: Partial<ComponentProps<typeof SearchResultCard>>,
	) => {
		const i = at++;
		return (
			<SearchResultCard
				key={hit.chunkId}
				id={`hit-${i}`}
				hit={hit}
				selected={i === selected}
				onOpen={() => setSelected(i)}
				onDoubleClick={() => void act("open", hit)}
				marked={marks.has(hit.chunkId)}
				onMark={() => toggleMark(hit)}
				markedLabel={t("search.marked")}
				{...extra}
			/>
		);
	};

	return (
		<div className="library-search">
			{error && <Banner tone="error">{error}</Banner>}
			{partial && <Banner tone="info">{partial}</Banner>}
			{results?.keywordOnly && (
				<Banner tone="info">{t("search.keywordOnly")}</Banner>
			)}
			{filters.length > 0 && (
				<div className="library-filters">
					<ul aria-label={t("search.filters")}>
						{filters.map((f) => (
							<li key={`${f.key}:${f.value}`}>
								<Tag
									label={filterLabel(f)}
									onRemove={() => onQueryChange(removeFilter(query, f))}
									removeLabel={t("search.removeFilter", {
										filter: filterLabel(f),
									})}
								/>
							</li>
						))}
					</ul>
					<Button size="small" variant="plain" onClick={clearAll}>
						{t("search.clearFilters")}
					</Button>
				</div>
			)}
			{results && opened.length > 0 && (
				<DocList
					key={results.query}
					title={t("opened.title")}
					heading="h2"
					rows={opened.map(recentRow)}
					openMethod={search.openMethod}
					query={results.query}
				/>
			)}
			{results && hits.length === 0 && (
				<EmptyState
					icon={SearchX}
					title={t("search.noResults")}
					action={
						filters.length > 0 && (
							<Button onClick={clearAll}>{t("search.clearFilters")}</Button>
						)
					}
				/>
			)}
			{(update.kind === "idle" || hits.length > 0) && (
				<div className="search-columns">
					<div className="search-list-pane">
						<div className="search-list-head">
							{marks.size > 0 && (
								<Button
									size="small"
									icon={PackageOpen}
									className="search-export"
									onClick={onExportMarks}
								>
									{t("search.exportMarked", { count: marks.size })}
									<KeyboardShortcut
										keys={accelKeys(SHORTCUTS.exportPack.accel)}
									/>
								</Button>
							)}
							<SegmentedControl<Sort>
								size="small"
								label={t("search.sort")}
								value={sort}
								onValueChange={setSort}
								options={[
									{ value: "relevance", label: t("search.sort.relevance") },
									{ value: "date", label: t("search.sort.date") },
								]}
							/>
						</div>
						{update.kind === "idle" ? (
							<div className="search-list-loading">
								<Skeleton lines={6} />
							</div>
						) : (
							<div
								ref={list}
								id="results"
								role="listbox"
								aria-label={t("search.results")}
								className="library-results"
							>
								{rows.map((row) => {
									const open = expanded.has(row.lead.chunkId);
									const newest = newestVersion(row);
									return [
										card(
											row.lead,
											row.versions.length > 0
												? {
														versions: {
															count: versionCount(row),
															expanded: open,
															newer: newest !== null && newest !== row.lead.docId,
															onToggle: () => toggleVersions(row),
														},
													}
												: undefined,
										),
										...(open
											? row.versions.map((v) => card(v, { nested: true, newest: v.docId === newest }))
											: []),
									];
								})}
							</div>
						)}
					</div>
					{current && (
						<SearchDetail
							hit={current}
							index={selected + 1}
							act={act}
							onCopy={() => void search.copy(current)}
							guard={search.guard}
							openMethod={search.openMethod}
							favorites={favorites}
						/>
					)}
				</div>
			)}
			<p role="status" className="library-status">
				{status}
			</p>
			<LiveRegion
				text={
					update.kind !== "done" || !query.trim()
						? null
						: reordered
							? t("search.reordered")
							: t("search.count", {
									query: query.trim(),
									count: hits.length,
								})
				}
			/>
		</div>
	);
}

function FirstIndexing({ state }: { state: FirstIndex }) {
	if (state.phase === "model")
		return (
			<EmptyState
				icon={Hourglass}
				title={t("first.title")}
				description={t("first.phase.model")}
				action={
					<Button
						onClick={() => void invoke("open_settings", { pane: "models" })}
					>
						{t("quick.openModels")}
					</Button>
				}
			/>
		);
	if (state.phase === "scans")
		return (
			<EmptyState
				icon={Hourglass}
				title={t("first.title")}
				description={t(
					state.eta === null ? "folders.progress.scansPaused" : "folders.progress.scans",
					{ count: state.pages },
				)}
				action={
					<div className="first-index">
						{state.eta && <Text tone="secondary">{state.eta}</Text>}
						{state.canSearch && <Text>{t("first.canSearch")}</Text>}
					</div>
				}
			/>
		);
	const done = t("first.counts", { done: state.finished, total: state.total });
	return (
		<EmptyState
			icon={Hourglass}
			title={t("first.title")}
			description={t(`first.phase.${state.phase}`)}
			action={
				<div className="first-index">
					<ProgressBar label={done} value={state.finished / state.total} />
					<Text tone="secondary">
						{done} · {state.eta}
					</Text>
					{state.canSearch && <Text>{t("first.canSearch")}</Text>}
				</div>
			}
		/>
	);
}
