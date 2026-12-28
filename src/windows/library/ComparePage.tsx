// SPDX-License-Identifier: GPL-3.0-or-later
// Compare (UC-01): what 2–5 documents each say about one question, one column a document. The
// request comes from quick search (marked results or `/compare <question>`) or the field here.
import { invoke } from "@tauri-apps/api/core";
import { Columns2, Copy, PackageOpen, TriangleAlert } from "lucide-react";
import {
	type KeyboardEvent,
	useCallback,
	useEffect,
	useEffectEvent,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { PiiPreview } from "../../components/PiiPreview";
import {
	fileDate,
	hitLocation,
	hitPlace,
	Marked,
	referenceReason,
	splitExtension,
} from "../../components/SearchResultCard";
import { nextAskId } from "../../lib/askId";
import { useCopyGuard } from "../../lib/copyGuard";
import { t } from "../../lib/i18n";
import type { AnswerSentence } from "../../ipc/AnswerSentence";
import type { AppError } from "../../ipc/AppError";
import type { CitedHit } from "../../ipc/CitedHit";
import type { CompareColumn } from "../../ipc/CompareColumn";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { CompareRequest } from "../../ipc/CompareRequest";
import type { CompareResult } from "../../ipc/CompareResult";
import type { ConflictSide } from "../../ipc/ConflictSide";
import type { SearchHit } from "../../ipc/SearchHit";
import { splitHighlights } from "../../lib/search";
import { actOnHit, searchErrorKey } from "../../lib/searchCommands";
import { AiLabel } from "../../ui/AiLabel";
import { Badge } from "../../ui/Badge";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { EmptyState } from "../../ui/EmptyState";
import { EvidenceLevel } from "../../ui/EvidenceLevel";
import { KeyboardShortcut, accelKeys } from "../../ui/KeyboardShortcut";
import { NotFoundState } from "../../ui/NotFoundState";
import { Popover } from "../../ui/Popover";
import { SearchField } from "../../ui/SearchField";
import { Sheet } from "../../ui/Sheet";
import { SHORTCUTS } from "../../ui/shortcuts";
import { Skeleton } from "../../ui/Skeleton";
import { SourceChip } from "../../ui/SourceChip";
import { Text } from "../../ui/Text";
import { Toast } from "../../ui/Toast";
import type { PackDraft } from "./PackSheet";

type Run =
	| { kind: "idle" }
	| { kind: "running" }
	/** Stop, a newer question, or closing the window ended it. */
	| { kind: "stopped" }
	| { kind: "done"; result: CompareResult }
	| { kind: "error"; error: unknown };

const errorText = (e: unknown) =>
	(e as Partial<AppError>)?.code === "compare_docs_invalid"
		? t("compare.docsInvalid")
		: t(searchErrorKey(e));

/** Every cited hit, by chunk id, so a sentence's citations show the numbers the columns use. */
const byChunk = (r: CompareResult) =>
	new Map(r.columns.flatMap((c) => c.hits.map((h) => [h.hit.chunkId, h])));

type Props = {
	request: CompareRequest | null;
	/** Every shown hit in citation order, or null with no result: File › Export reads it. */
	onPackChange(draft: PackDraft | null): void;
	onExportPack(draft: PackDraft): void;
	/** Where a hit opens; Settings picks it. */
	openMethod?: OpenMethod;
	/** False while another page covers this one, which keeps its run. */
	visible?: boolean;
};

/** Each run of the same request (a new event) runs again; `request` is a new object each time. */
export function ComparePage({
	request,
	onPackChange,
	onExportPack,
	openMethod = "viewer",
	visible = true,
}: Props) {
	const [question, setQuestion] = useState(request?.query ?? "");
	const [run, setRun] = useState<Run>({ kind: "idle" });
	const [status, setStatus] = useState<string | null>(null);
	const [actionError, setActionError] = useState<string | null>(null);
	const [active, setActive] = useState(0);
	const [conflictsOpen, setConflictsOpen] = useState(false);
	/** The latest run; a late reply of an older one is dropped. */
	const askId = useRef(0);
	const field = useRef<HTMLInputElement>(null);
	const columns = useRef<Array<HTMLElement | null>>([]);
	const focusColumns = useRef(false);
	const guard = useCopyGuard(
		(s) => {
			setActionError(null);
			setStatus(s);
		},
		(e) => setActionError(t(searchErrorKey(e))),
	);

	const last = useRef<CompareRequest | null>(null);
	/** `anyway`: also summarize documents with weak evidence. */
	const compare = useCallback(async (r: CompareRequest, anyway = false) => {
		const id = nextAskId();
		askId.current = id;
		last.current = r;
		setRun({ kind: "running" });
		setActive(0);
		setActionError(null);
		try {
			const result = await invoke<CompareResult>("compare", {
				askId: id,
				query: r.query,
				docIds: r.docIds,
				filter: r.filter || null,
				utcOffsetMinutes: -new Date().getTimezoneOffset(),
				summarizeAnyway: anyway,
			});
			if (askId.current !== id) return;
			// From quick search, ←→ work at once; typing a new question keeps the field.
			focusColumns.current = document.activeElement !== field.current;
			setRun({ kind: "done", result });
		} catch (error) {
			if (askId.current !== id) return;
			const stopped = (error as Partial<AppError>)?.code === "answer_cancelled";
			setRun(stopped ? { kind: "stopped" } : { kind: "error", error });
		}
	}, []);

	useEffect(() => {
		if (!request) return;
		setQuestion(request.query);
		if (request.query.trim()) void compare(request);
	}, [request, compare]);
	// Before paint, so an arrow key pressed as the columns appear is not lost.
	useLayoutEffect(() => {
		if (run.kind !== "done" || !focusColumns.current) return;
		focusColumns.current = false;
		columns.current[0]?.focus();
	}, [run]);
	// A late reply after leaving the page is dropped.
	useEffect(
		() => () => {
			askId.current = 0;
		},
		[],
	);

	const open = (hit: SearchHit) =>
		actOnHit("open", hit, openMethod).then(
			() => setActionError(null),
			(e) => setActionError(t(searchErrorKey(e))),
		);

	const stop = () => {
		void invoke("cancel_ask", { askId: askId.current }).catch(() => {});
		// The Stop button goes away; from the field, Return runs the question again.
		field.current?.focus();
	};
	const running = run.kind === "running";
	const escapeStops = running && visible;
	const onEscape = useEffectEvent((e: globalThis.KeyboardEvent) => {
		// A sheet or menu above the page takes Escape first.
		if (e.key !== "Escape" || e.isComposing || e.defaultPrevented) return;
		e.preventDefault();
		stop();
	});
	// On the window: after a request from quick search, nothing on the page has the focus.
	useEffect(() => {
		if (!escapeStops) return;
		const onKey = (e: globalThis.KeyboardEvent) => onEscape(e);
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [escapeStops]);

	const submit = () => {
		const query = question.trim();
		if (!query) return;
		// The same documents and filters as the request, asked again with new words.
		void compare({
			query,
			filter: request?.filter ?? "",
			docIds: request?.docIds ?? null,
		});
	};

	const onColumnKey = (
		e: KeyboardEvent<HTMLElement>,
		i: number,
		col: CompareColumn,
	) => {
		if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
			e.preventDefault();
			const next = Math.max(
				0,
				Math.min(
					i + (e.key === "ArrowLeft" ? -1 : 1),
					columns.current.length - 1,
				),
			);
			setActive(next);
			columns.current[next]?.focus();
		} else if (e.key === "Enter" && e.target === e.currentTarget) {
			e.preventDefault();
			const top = col.hits[0];
			if (top) void open(top.hit);
		}
	};

	const result = run.kind === "done" ? run.result : null;
	const cited = result ? byChunk(result) : new Map<number, CitedHit>();
	const allHits = result?.columns.flatMap((c) => c.hits) ?? [];
	columns.current.length = result?.columns.length ?? 0;
	const pack = useMemo(() => {
		const hits = result?.columns.flatMap((c) => c.hits) ?? [];
		if (hits.length === 0) return null;
		const chunkIds = hits
			.sort((a, b) => a.citation - b.citation)
			.map((c) => c.hit.chunkId);
		return { chunkIds, title: last.current?.query ?? "" };
	}, [result]);
	useEffect(() => onPackChange(pack), [pack, onPackChange]);

	/** `[n] file · place`, or `[n] place` inside the file's own column. */
	const chip = (c: CitedHit, inColumn: boolean) => (
		<SourceChip
			key={c.hit.chunkId}
			index={c.citation}
			label={(inColumn && hitPlace(c.hit)) || c.hit.fileName}
			location={
				inColumn
					? referenceReason(c.hit.referencedBy, c.hit.docId)
					: hitLocation(c.hit)
			}
			tabIndex={inColumn ? -1 : undefined}
			onOpen={() => void open(c.hit)}
		/>
	);

	/** A checked sentence, then a chip per citation, numbered as in the columns (rule 7). */
	const sentences = (all: AnswerSentence[], inColumn = false) =>
		all
			.filter((s) => s.citations.some((id) => cited.has(id)))
			.map((s, i) => (
				// biome-ignore lint/suspicious/noArrayIndexKey: sentences are static per result
				<span key={i} className="compare-sentence">
					{s.text}
					{s.citations.map((id) => {
						const c = cited.get(id);
						return c && chip(c, inColumn);
					})}{" "}
				</span>
			));
	const notes = result ? sentences(result.diffNotes) : [];
	const conflicts = result?.conflicts ?? [];

	/** One source of a possible conflict: its chip and the excerpt with the value marked. */
	const conflictSide = (side: ConflictSide) => {
		const c = cited.get(side.chunkId);
		return (
			<div className="compare-conflict-side">
				{c && chip(c, false)}
				<p className="compare-snippet" data-selectable>
					<Marked
						segments={splitHighlights(side.excerpt, [side.value])}
						as="mark"
					/>
				</p>
			</div>
		);
	};

	return (
		<div className="compare-page">
			<header className="compare-header">
				<Text as="h1" variant="title2">
					{t("compare.title")}
				</Text>
				<form
					className="compare-question"
					onSubmit={(e) => {
						e.preventDefault();
						submit();
					}}
				>
					<SearchField
						ref={field}
						size="large"
						aria-label={t("compare.question")}
						placeholder={t("compare.placeholder")}
						clearLabel={t("ui.clear")}
						value={question}
						onChange={setQuestion}
						onKeyDown={(e) => {
							if (!escapeStops || e.key !== "Escape" || e.nativeEvent.isComposing)
								return;
							// Stops the run instead of clearing the question.
							e.preventDefault();
							stop();
						}}
					/>
					<Button
						type="submit"
						variant="primary"
						disabled={!question.trim() || running}
					>
						{t("compare.run")}
					</Button>
				</form>
			</header>
			{actionError && <Banner tone="error">{actionError}</Banner>}
			{run.kind === "idle" && (
				<EmptyState
					icon={Columns2}
					title={t("compare.emptyTitle")}
					description={t("compare.emptyBody")}
				/>
			)}
			{run.kind === "error" && (
				<Banner tone="error">{errorText(run.error)}</Banner>
			)}
			{run.kind === "stopped" && (
				<Banner tone="neutral">{t("compare.stopped")}</Banner>
			)}
			{running && (
				<>
					<div className="compare-running">
						<div role="status">
							<Text tone="secondary">{t("compare.running")}</Text>
						</div>
						<Button size="small" onClick={stop}>
							{t("ask.stop")}
						</Button>
					</div>
					<div className="compare-columns" aria-busy>
						{[0, 1, 2].map((i) => (
							<div key={i} className="compare-column">
								<Skeleton />
								<Skeleton />
							</div>
						))}
					</div>
				</>
			)}
			{result && (
				<>
					<section
						className="compare-summary"
						aria-label={t("compare.summary")}
					>
						<Text>
							{t("compare.foundIn", {
								found: result.columns.filter((c) => c.evidence !== "none")
									.length,
								count: result.columns.length,
							})}
						</Text>
						{result.weakSkipped && (
							<Banner
								tone="warning"
								action={
									<Button
										size="small"
										onClick={() =>
											last.current && void compare(last.current, true)
										}
									>
										{t("ask.summarizeAnyway")}
									</Button>
								}
							>
								{t("compare.weak")}
							</Banner>
						)}
						{conflicts.length > 0 && (
							<p className="compare-notes">
								<button
									type="button"
									className="compare-conflict-badge"
									aria-haspopup="dialog"
									onClick={() => setConflictsOpen(true)}
								>
									<Badge tone="warning">
										<TriangleAlert size={12} aria-hidden />
										{t("compare.conflicts", { count: conflicts.length })}
									</Badge>
								</button>{" "}
								<Text as="span" variant="callout" tone="secondary">
									{t("compare.conflictsNote")}
								</Text>
							</p>
						)}
						{notes.length > 0 && (
							<p className="compare-ai">
								<AiLabel label={t("compare.aiNotes")} /> {notes}
							</p>
						)}
						<div
							className="compare-actions"
							role="toolbar"
							aria-label={t("compare.actions")}
						>
							<Popover
								open={guard.pending !== null}
								onOpenChange={(o) => !o && guard.cancel()}
								className="search-pii"
								align="start"
								trigger={
									<Button
										icon={Copy}
										disabled={allHits.length === 0}
										onClick={() =>
											guard.pending === null &&
											void guard.copy({
												kind: "citations",
												chunkIds: allHits.map((c) => c.hit.chunkId),
											})
										}
									>
										{t("compare.copyAll")}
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
							<Button
								icon={PackageOpen}
								disabled={!pack}
								onClick={() => pack && onExportPack(pack)}
							>
								{t("compare.exportPack")}
								<KeyboardShortcut
									keys={accelKeys(SHORTCUTS.exportPack.accel)}
								/>
							</Button>
						</div>
					</section>
					{/* biome-ignore lint/a11y/useSemanticElements: a fieldset is for form controls */}
					<div
						className="compare-columns"
						aria-label={t("compare.columns")}
						role="group"
					>
						{result.columns.map((col, i) => {
							const [stem, ext] = splitExtension(col.doc.fileName);
							const date = fileDate(col.doc.modified);
							const summary = sentences(col.summary ? [col.summary] : [], true);
							return (
								<section
									key={col.doc.docId}
									ref={(el) => {
										columns.current[i] = el;
									}}
									className="compare-column"
									data-evidence={col.evidence}
									aria-label={col.doc.fileName}
									// One tab stop for all columns; ←→ move between them.
									tabIndex={i === active ? 0 : -1}
									onFocus={() => setActive(i)}
									onKeyDown={(e) => onColumnKey(e, i, col)}
								>
									<header className="compare-column-header">
										<h2
											className="text text-headline compare-file"
											title={col.doc.relPath}
										>
											<span className="compare-file-stem">{stem}</span>
											{ext}
										</h2>
										{date && (
											<Text variant="callout" tone="secondary">
												{t("card.modified", { date })}
											</Text>
										)}
										<EvidenceLevel
											level={col.evidence}
											label={t(`evidence.${col.evidence}`)}
										/>
									</header>
									{col.evidence === "none" ? (
										<NotFoundState title={t("answer.notFound")} />
									) : (
										<>
											{summary.length > 0 && (
												<p className="compare-ai">
													<AiLabel label={t("compare.aiSummary")} /> {summary}
												</p>
											)}
											<ol className="compare-hits">
												{col.hits.map((c) => (
													<li key={c.hit.chunkId}>
														{chip(c, true)}
														<p className="compare-snippet" data-selectable>
															<Marked
																segments={splitHighlights(
																	c.hit.snippet,
																	c.hit.highlights,
																)}
																as="mark"
															/>
														</p>
													</li>
												))}
											</ol>
										</>
									)}
								</section>
							);
						})}
					</div>
				</>
			)}
			<Sheet
				open={conflictsOpen && conflicts.length > 0}
				onOpenChange={setConflictsOpen}
				title={t("compare.conflictsTitle")}
				description={t("compare.conflictsNote")}
				footer={
					<Button variant="primary" onClick={() => setConflictsOpen(false)}>
						{t("ui.close")}
					</Button>
				}
			>
				{conflicts.map((f) => (
					<section
						key={`${f.a.chunkId}-${f.b.chunkId}-${f.a.value[0]}`}
						className="compare-conflict"
					>
						{f.aiChecked && (
							<AiLabel label={t("compare.conflictChecked")} />
						)}
						<div className="compare-conflict-pair">
							{conflictSide(f.a)}
							{conflictSide(f.b)}
						</div>
					</section>
				))}
			</Sheet>
			<Toast
				open={status !== null}
				onOpenChange={(o) => !o && setStatus(null)}
				title={status ?? ""}
				closeLabel={t("ui.close")}
			/>
		</div>
	);
}
