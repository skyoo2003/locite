// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Keyboard, ListFilter, Search } from "lucide-react";
import { VisuallyHidden } from "radix-ui";
import {
	type KeyboardEvent,
	type ReactNode,
	type RefObject,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { t } from "../i18n";
import type { Answer } from "../ipc/Answer";
import type { AnswerResultsEvent } from "../ipc/AnswerResultsEvent";
import type { IndexProgress } from "../ipc/IndexProgress";
import type { IndexStatus } from "../ipc/IndexStatus";
import type { QueryFilter } from "../ipc/QueryFilter";
import type { SearchHit } from "../ipc/SearchHit";
import {
	type AskState,
	askOutcome,
	type Body,
	footerHints,
	groupHits,
	panelBody,
	type Shown,
} from "../quickSearch";
import {
	createSearcher,
	keyCommand,
	moveSelection,
	type SearchUpdate,
} from "../search";
import { actOnHit, runSearch, searchErrorKey } from "../searchCommands";
import { AirGapIndicator } from "../ui/AirGapIndicator";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { KeyboardShortcut } from "../ui/KeyboardShortcut";
import { SearchField } from "../ui/SearchField";
import { Skeleton } from "../ui/Skeleton";
import { Tag } from "../ui/Tag";
import { Toast, ToastProvider } from "../ui/Toast";
import { QuickAnswer } from "./QuickAnswer";
import { QuickPreview } from "./QuickPreview";
import { LiveRegion } from "../ui/LiveRegion";
import { SearchResultCard } from "../components/SearchResultCard";
import "./quick-search.css";

// Must match `ingest::queue::PROGRESS_EVENT` and `desktop::AIR_GAP_EVENT`.
const PROGRESS_EVENT = "index://progress";
const AIR_GAP_EVENT = "settings://air-gap";
// Must match `rag::synthesizer::RESULTS_EVENT`.
const RESULTS_EVENT = "answer://results";
const COPIED_MS = 1500;

const filterLabel = (f: QueryFilter) => `${t(`filter.${f.key}`)}: ${f.value}`;

export function QuickSearchModal() {
	const [query, setQuery] = useState("");
	const [update, setUpdate] = useState<SearchUpdate<Shown>>({ kind: "idle" });
	const [selected, setSelected] = useState(0);
	const [preview, setPreview] = useState(false);
	const [pending, setPending] = useState(0);
	const [airGap, setAirGap] = useState<boolean | null>(null);
	const [copied, setCopied] = useState(false);
	const [actionError, setActionError] = useState<string | null>(null);
	/** Null in search mode; Tab switches to Q&A and back. */
	const [ask, setAsk] = useState<AskState | null>(null);
	const askId = useRef(0);
	const askedQuery = useRef("");
	const input = useRef<HTMLInputElement>(null);
	const panel = useRef<HTMLElement>(null);
	const list = useRef<HTMLDivElement>(null);

	const searcher = useMemo(
		() =>
			createSearcher(
				(q: string) => runSearch(q).then((results) => ({ query: q, results })),
				(u) => {
					setUpdate(u);
					setSelected(0);
				},
			),
		[],
	);
	useEffect(() => searcher.set(query), [searcher, query]);

	// The cards become the results the answer is built from, so each citation has its card.
	useEffect(() => {
		const un = listen<AnswerResultsEvent>(RESULTS_EVENT, ({ payload }) => {
			if (payload.askId !== askId.current) return;
			setUpdate({
				kind: "done",
				result: { query: askedQuery.current, results: payload.results },
			});
			setSelected((i) => Math.max(0, Math.min(i, payload.results.hits.length - 1)));
		});
		return () => void un.then((f) => f());
	}, []);

	const stopAsking = () => {
		void invoke("cancel_ask", { askId: askId.current }).catch(() => {});
		askId.current++;
	};

	const startAsking = () => {
		if (!query.trim()) return;
		stopAsking();
		const id = askId.current;
		askedQuery.current = query;
		setAsk({ kind: "running" });
		invoke<Answer>("ask", {
			askId: id,
			query,
			utcOffsetMinutes: -new Date().getTimezoneOffset(),
		}).then(
			(answer) => {
				if (askId.current === id) setAsk(askOutcome({ answer }));
			},
			(error) => {
				const next = askOutcome({ error });
				if (askId.current === id && next) setAsk(next);
			},
		);
	};
	useEffect(() => () => searcher.cancel(), [searcher]);

	// The window is created once and shown on each shortcut. Select the last query so typing
	// replaces it, and replay the entrance.
	useEffect(() => {
		const onFocus = () => {
			input.current?.select();
			const el = panel.current;
			if (!el) return;
			el.classList.remove("quick-enter");
			void el.offsetWidth;
			el.classList.add("quick-enter");
		};
		window.addEventListener("focus", onFocus);
		return () => window.removeEventListener("focus", onFocus);
	}, []);

	// The window is as tall as the panel; tauri.conf.json opens it at the tallest, 520.
	useLayoutEffect(() => {
		const el = panel.current;
		if (!el) return;
		const win = getCurrentWindow();
		const fit = () =>
			void win
				.setSize(new LogicalSize(window.innerWidth, el.offsetHeight))
				.catch(() => {});
		const observer = new ResizeObserver(fit);
		observer.observe(el);
		return () => observer.disconnect();
	}, []);

	useEffect(() => {
		const count = (p: IndexProgress) => p.queued + p.running;
		invoke<IndexStatus>("get_index_status").then(
			(s) => setPending(count(s.progress)),
			() => {},
		);
		// Unknown until it answers; the dot stays hidden rather than guess.
		invoke<boolean>("get_air_gap").then(setAirGap, () => {});
		const progress = listen<IndexProgress>(PROGRESS_EVENT, (e) =>
			setPending(count(e.payload)),
		);
		const air = listen<boolean>(AIR_GAP_EVENT, (e) => setAirGap(e.payload));
		return () => {
			void progress.then((f) => f());
			void air.then((f) => f());
		};
	}, []);

	const body = panelBody(query, update);
	const hits = body.kind === "hits" ? body.shown.results.hits : [];
	const current: SearchHit | undefined = hits[selected];
	const showPreview = preview && current !== undefined;
	const filters =
		body.kind === "hits" || body.kind === "noResults"
			? body.shown.results.filters
			: [];
	const partial =
		pending > 0 && (body.kind === "hits" || body.kind === "noResults");

	useEffect(() => {
		const el = list.current;
		if (!el) return;
		// The first hit scrolls its group header back into view too.
		if (selected === 0) el.scrollTop = 0;
		else
			el.querySelector(`#hit-${selected}`)?.scrollIntoView({
				block: "nearest",
			});
	}, [selected]);

	const hide = () => {
		stopAsking();
		setAsk(null);
		setQuery("");
		setPreview(false);
		setActionError(null);
		void invoke("hide_window");
	};

	const act = async (cmd: "open" | "reveal" | "copy", hit: SearchHit) => {
		try {
			await actOnHit(cmd, hit);
			setActionError(null);
			if (cmd === "open") hide();
			if (cmd === "copy") setCopied(true);
		} catch (e) {
			setActionError(t(searchErrorKey(e)));
		}
	};

	// Settings takes focus, and the blur hides this panel (desktop.rs).
	const openModels = () => void invoke("open_settings", { pane: "models" });

	const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
		// Keys during IME composition (Korean, Japanese) belong to the IME.
		if (e.nativeEvent.isComposing) return;
		const el = e.currentTarget;
		const plain = !e.metaKey && !e.ctrlKey && !e.altKey;
		if (e.key === "Tab" && plain && !e.shiftKey) {
			e.preventDefault();
			if (ask) stopAsking();
			setAsk(ask ? null : { kind: "idle" });
			return;
		}
		if (e.key === "Enter" && plain && !e.shiftKey && ask && body.kind !== "modelMissing") {
			e.preventDefault();
			startAsking();
			return;
		}
		// → opens the preview only once the caret is at the end, so it still moves the caret.
		if (
			e.key === "ArrowRight" &&
			plain &&
			current &&
			!preview &&
			el.selectionEnd === el.value.length
		) {
			e.preventDefault();
			setPreview(true);
			return;
		}
		if (e.key === "ArrowLeft" && plain && preview) {
			e.preventDefault();
			setPreview(false);
			return;
		}
		if (e.key === "Enter" && body.kind === "modelMissing") {
			e.preventDefault();
			openModels();
			return;
		}
		const cmd = keyCommand(
			{ key: e.key, metaKey: e.metaKey, shiftKey: e.shiftKey },
			el.selectionStart !== el.selectionEnd,
		);
		if (cmd === "close") return hide();
		if (cmd === "up" || cmd === "down") {
			e.preventDefault();
			setSelected((i) => moveSelection(i, cmd, hits.length));
			return;
		}
		if (!cmd || !current) return;
		e.preventDefault();
		void act(cmd, current);
	};

	return (
		<ToastProvider label={t("ui.notifications")}>
			<main
				ref={panel}
				className="quick quick-enter"
				data-preview={showPreview || undefined}
			>
				<VisuallyHidden.Root asChild>
					<h1>{t("shortcuts.quickSearch")}</h1>
				</VisuallyHidden.Root>
				<div className="quick-input">
					<SearchField
						ref={input}
						className="quick-field"
						// The only field, always focused, as in Spotlight. The caret shows focus (quick-search.css).
						data-focus-ring="caret"
						value={query}
						onChange={(v) => {
							setQuery(v);
							setActionError(null);
							// An answer belongs to the question it was asked for.
							if (ask && ask.kind !== "idle" && ask.kind !== "llmMissing") {
								stopAsking();
								setAsk({ kind: "idle" });
							}
						}}
						clearLabel={t("ui.clear")}
						chips={filters.map((f) => (
							<Tag key={`${f.key}:${f.value}`} label={filterLabel(f)} />
						))}
						role="combobox"
						aria-expanded={hits.length > 0}
						aria-label={t("search.label")}
						aria-controls="results"
						aria-activedescendant={current ? `hit-${selected}` : undefined}
						placeholder={t(ask ? "ask.placeholder" : "search.placeholder")}
						autoFocus
						onKeyDown={onKeyDown}
					/>
					{airGap !== null && (
						<AirGapIndicator
							on={airGap}
							label={t(airGap ? "airgap.on" : "airgap.off")}
							tabIndex={-1}
							onClick={() => void invoke("open_settings", { pane: "privacy" })}
						/>
					)}
				</div>
				<div className="quick-body">
					{actionError && (
						<Banner tone="error" className="quick-banner">
							{actionError}
						</Banner>
					)}
					{partial && (
						<Banner tone="info" className="quick-banner">
							{t("search.indexing", { count: pending })}
						</Banner>
					)}
					{ask && body.kind !== "tips" && body.kind !== "modelMissing" && (
						<QuickAnswer
							ask={ask}
							hits={hits}
							// A clicked chip or Stop takes focus from the field; give it back for typing.
							onCite={(card) => {
								setSelected(card);
								input.current?.focus();
							}}
							onStop={() => {
								stopAsking();
								setAsk({ kind: "idle" });
								input.current?.focus();
							}}
							onOpenModels={openModels}
						/>
					)}
					<PanelBody
						body={body}
						airGap={airGap === true}
						filters={filters}
						selected={selected}
						onSelect={setSelected}
						onOpen={(hit) => void act("open", hit)}
						onOpenModels={openModels}
						listRef={list}
						preview={
							showPreview && current ? (
								<QuickPreview
									hit={current}
									index={selected + 1}
									onOpen={() => void act("open", current)}
								/>
							) : null
						}
					/>
				</div>
				<LiveRegion
					text={
						body.kind === "hits" && !body.stale
							? t("search.count", {
									query: query.trim(),
									count: body.shown.results.hits.length,
								})
							: null
					}
				/>
				<footer className="quick-footer">
					{footerHints(body, showPreview, ask !== null).map((h) => (
						<span key={h.label} className="quick-hint">
							<KeyboardShortcut keys={h.keys} />
							{t(h.label)}
						</span>
					))}
					{partial && (
						<span className="quick-status">
							{t("quick.indexing", { count: pending })}
						</span>
					)}
				</footer>
			</main>
			<Toast
				open={copied}
				onOpenChange={setCopied}
				title={t("search.copied")}
				closeLabel={t("ui.close")}
				duration={COPIED_MS}
			/>
		</ToastProvider>
	);
}

type BodyProps = {
	body: Body;
	airGap: boolean;
	filters: QueryFilter[];
	selected: number;
	onSelect(i: number): void;
	onOpen(hit: SearchHit): void;
	onOpenModels(): void;
	listRef: RefObject<HTMLDivElement | null>;
	preview: ReactNode;
};

function PanelBody({
	body,
	airGap,
	filters,
	selected,
	onSelect,
	onOpen,
	onOpenModels,
	listRef,
	preview,
}: BodyProps) {
	switch (body.kind) {
		case "tips":
			// Usage tips only. Queries are never stored, so there are no recent ones to show.
			return (
				<ul className="quick-tips">
					<li>
						<Search size={14} strokeWidth={1.5} aria-hidden />
						{t("quick.tipType")}
					</li>
					<li>
						<ListFilter size={14} strokeWidth={1.5} aria-hidden />
						{t("search.hint")}
					</li>
					<li>
						<Keyboard size={14} strokeWidth={1.5} aria-hidden />
						{t("quick.tipKeys")}
					</li>
				</ul>
			);
		case "loading":
			return (
				<div className="quick-loading" aria-hidden>
					<Skeleton />
					<Skeleton />
					<Skeleton />
				</div>
			);
		case "modelMissing":
			return (
				<Banner
					tone="warning"
					className="quick-banner"
					action={
						<Button size="small" tabIndex={-1} onClick={onOpenModels}>
							{t("quick.openModels")}
						</Button>
					}
				>
					{airGap ? t("quick.modelMissingAirGap") : t("search.modelMissing")}
				</Banner>
			);
		case "error":
			return (
				<Banner tone="error" className="quick-banner">
					{t(searchErrorKey(body.error))}
				</Banner>
			);
		case "noResults":
			return (
				<p className="quick-line">
					{t("search.noResults")}{" "}
					{filters.length > 0 &&
						t("quick.removeFilter", {
							filters: filters.map(filterLabel).join(", "),
						})}
				</p>
			);
		case "hits":
			return (
				<div className="quick-results" data-stale={body.stale || undefined}>
					<div
						ref={listRef}
						id="results"
						role="listbox"
						aria-label={t("search.results")}
						className="quick-list"
					>
						{groupHits(body.shown.results.hits).map((g) => (
							// biome-ignore lint/a11y/useSemanticElements: a listbox groups options with role=group; a fieldset is for form controls
							<div
								key={g.start}
								role="group"
								aria-label={g.label ? t(g.label) : undefined}
							>
								{g.label && (
									<div className="quick-group" aria-hidden>
										{t(g.label)}
									</div>
								)}
								{g.hits.map((hit, j) => {
									const i = g.start + j;
									return (
										<SearchResultCard
											key={hit.chunkId}
											id={`hit-${i}`}
											hit={hit}
											selected={i === selected}
											onOpen={() => onOpen(hit)}
											onHover={() => onSelect(i)}
										/>
									);
								})}
							</div>
						))}
					</div>
					{preview}
				</div>
			);
	}
}
