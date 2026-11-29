// SPDX-License-Identifier: GPL-3.0-or-later
import { FolderPlus, SearchX, TextSearch } from "lucide-react";
import { type ComponentProps, useEffect, useRef } from "react";
import { SearchResultCard } from "../components/SearchResultCard";
import { t } from "../i18n";
import type { QueryFilter } from "../ipc/QueryFilter";
import type { SearchHit } from "../ipc/SearchHit";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Skeleton } from "../ui/Skeleton";
import { Tag } from "../ui/Tag";
import { removeFilter, type Sort, versionCount } from "./resultList";
import { SearchDetail } from "./SearchDetail";
import type { LibrarySearch } from "./useLibrarySearch";

type Props = {
	query: string;
	/** Edits the toolbar field's text, as a chip's × or Clear All does. */
	onQueryChange(query: string): void;
	search: LibrarySearch;
	pending: number;
	/** Set only when no folder is registered: the empty query then invites adding one. */
	onAddFolder?: () => void;
};

const filterLabel = (f: QueryFilter) => `${t(`filter.${f.key}`)}: ${f.value}`;

/** Filter chips over a 360px result list and the selected hit's detail. Keys go through the
 * toolbar field (aria-activedescendant). */
export function SearchPage({
	query,
	onQueryChange,
	search,
	pending,
	onAddFolder,
}: Props) {
	const {
		update,
		results,
		rows,
		hits,
		expanded,
		toggleVersions,
		sort,
		setSort,
		selected,
		setSelected,
		current,
		act,
		error,
		status,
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
	if (!query.trim())
		return (
			<EmptyState
				icon={TextSearch}
				title={t("search.placeholder")}
				description={t("search.hint")}
			/>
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
				{...extra}
			/>
		);
	};

	return (
		<div className="library-search">
			{error && <Banner tone="error">{error}</Banner>}
			{pending > 0 && (
				<Banner tone="info">{t("search.indexing", { count: pending })}</Banner>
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
									return [
										card(
											row.lead,
											row.versions.length > 0
												? {
														versions: {
															count: versionCount(row),
															expanded: open,
															onToggle: () => toggleVersions(row),
														},
													}
												: undefined,
										),
										...(open
											? row.versions.map((v) => card(v, { nested: true }))
											: []),
									];
								})}
							</div>
						)}
					</div>
					{current && (
						<SearchDetail hit={current} index={selected + 1} act={act} />
					)}
				</div>
			)}
			<p role="status" className="library-status">
				{status}
			</p>
		</div>
	);
}
