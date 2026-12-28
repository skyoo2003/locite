// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Keyboard, ListFilter, Search, SquareSlash } from "lucide-react";
import { VisuallyHidden } from "radix-ui";
import {
	type KeyboardEvent,
	type ReactNode,
	type RefObject,
	useEffect,
	useEffectEvent,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { partialText } from "../../lib/firstIndex";
import { type MessageKey, t } from "../../lib/i18n";
import type { Answer } from "../../ipc/Answer";
import type { AnswerResultsEvent } from "../../ipc/AnswerResultsEvent";
import type { AnswerSentenceEvent } from "../../ipc/AnswerSentenceEvent";
import type { FilterChip } from "../../ipc/FilterChip";
import type { FilterSuggestion } from "../../ipc/FilterSuggestion";
import type { IndexProgress } from "../../ipc/IndexProgress";
import type { IndexStatus } from "../../ipc/IndexStatus";
import type { QueryFilter } from "../../ipc/QueryFilter";
import type { RerankedEvent } from "../../ipc/RerankedEvent";
import type { SearchHit } from "../../ipc/SearchHit";
import {
	type AskState,
	askOutcome,
	type Body,
	COMPARE_ACCEL,
	footerHints,
	groupHits,
	MARK_ACCEL,
	MAX_CONTEXT,
	MAX_MARKED,
	panelBody,
	QUICK_KEYS,
	type Shown,
	toggleMark,
} from "../../lib/quickSearch";
import {
	createSearcher,
	DEBOUNCE_MS,
	keepSelected,
	keyCommand,
	moveSelection,
	sameOrder,
	type SearchUpdate,
} from "../../lib/search";
import {
	actOnHit,
	cancelRerank,
	type HitCommand,
	onReranked,
	runSearch,
	searchErrorKey,
} from "../../lib/searchCommands";
import type { OpenMethod } from "../../ipc/OpenMethod";
import { citationSource, useCopyGuard } from "../../lib/copyGuard";
import type { CopySource } from "../../ipc/CopySource";
import { PiiPreview } from "../../components/PiiPreview";
import { AirGapIndicator } from "../../ui/AirGapIndicator";
import { ChatInput } from "../../ui/ChatInput";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import type { PaletteCommand } from "../../ipc/PaletteCommand";
import {
	accelKeys,
	KeyboardShortcut,
	matchesAccel,
} from "../../ui/KeyboardShortcut";
import { SearchField } from "../../ui/SearchField";
import { Skeleton } from "../../ui/Skeleton";
import { Toast, ToastProvider } from "../../ui/Toast";
import { QuickAnswer } from "./QuickAnswer";
import { QuickPreview } from "./QuickPreview";
import { LiveRegion } from "../../ui/LiveRegion";
import { SearchResultCard } from "../../components/SearchResultCard";
import { FilterChipTag } from "./FilterChipTag";
import {
	activeOperator,
	chipQuery,
	finishedToken,
	matchSuggestions,
	type PaletteItem,
	paletteItems,
	withChip,
} from "./filterInput";
import "./quick-search.css";

// Must match `ingest::queue::PROGRESS_EVENT` and `desktop::AIR_GAP_EVENT`.
const PROGRESS_EVENT = "index://progress";
const AIR_GAP_EVENT = "settings://air-gap";
// Must match `rag::synthesizer::RESULTS_EVENT`, `rag::synthesizer::SENTENCE_EVENT`.
const RESULTS_EVENT = "answer://results";
const SENTENCE_EVENT = "answer://sentence";
// Must match `desktop::QUICK_SHORTCUTS_EVENT`: Help › Keyboard Shortcuts (⌘/) while this has focus.
const SHORTCUTS_EVENT = "quick://shortcuts";
const COPIED_MS = 1500;

const filterLabel = (f: QueryFilter) => `${t(`filter.${f.key}`)}: ${f.value}`;

const presetLabel = (s: FilterSuggestion) =>
	s.preset
		? t(`filter.preset.${s.chip.filter.key}.${s.preset}` as MessageKey)
		: `${t(`filter.${s.chip.filter.key}`)}: ${s.chip.filter.value}`;

export function QuickSearchModal() {
	/** The field's free text; operators the user finished typing live in `chips`. */
	const [query, setQuery] = useState("");
	const [chips, setChips] = useState<FilterChip[]>([]);
	const [suggestions, setSuggestions] = useState<FilterSuggestion[]>([]);
	/** The highlighted row of whichever list is open: suggestions or "/" commands. */
	const [option, setOption] = useState(0);
	const [sheet, setSheet] = useState(false);
	/** Chunks of context shown on each side of the previewed hit, and which hit that is. */
	const [expansion, setExpansion] = useState({ chunkId: -1, level: 1 });
	/** ⌘C on a preview asks whether to copy the expanded text too. */
	const [copyChoice, setCopyChoice] = useState(false);
	const [update, setUpdate] = useState<SearchUpdate<Shown>>({ kind: "idle" });
	const [selected, setSelected] = useState(0);
	/** The user picked the selected row, so a deeper order must not move it. */
	const moved = useRef(false);
	const select = (i: number) => {
		moved.current = true;
		setSelected(i);
	};
	/** The shown hits took the deeper order, which VoiceOver is told once. */
	const [reordered, setReordered] = useState(false);
	/** Results marked for Compare, one per document, in the order marked. */
	const [marked, setMarked] = useState<SearchHit[]>([]);
	const [preview, setPreview] = useState(false);
	const [progress, setProgress] = useState<IndexProgress | null>(null);
	const [airGap, setAirGap] = useState<boolean | null>(null);
	// Settings is another window, so this is read again each time the panel shows.
	const [openMethod, setOpenMethod] = useState<OpenMethod>("viewer");
	/** The status toast's text after a copy. */
	const [copied, setCopied] = useState<string | null>(null);
	const [actionError, setActionError] = useState<string | null>(null);
	const guard = useCopyGuard(
		(status) => {
			setActionError(null);
			setCopied(status);
		},
		(e) => setActionError(t(searchErrorKey(e))),
	);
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
				(q: string, id) =>
					runSearch(q, id).then((results) => ({ query: q, results })),
				(u) => {
					setUpdate(u);
					setSelected(0);
					moved.current = false;
					setReordered(false);
				},
				DEBOUNCE_MS,
				cancelRerank,
			),
		[],
	);
	const palette = query.startsWith("/");
	const fullQuery = palette ? "" : chipQuery(chips, query);
	useEffect(() => searcher.set(fullQuery), [searcher, fullQuery]);

	const applyReranked = useEffectEvent(({ searchId, hits: next }: RerankedEvent) => {
		if (!searcher.isShown(searchId) || update.kind !== "done") return;
		const { query, results } = update.result;
		const kept = keepSelected(results.hits, selected, moved.current, next);
		if (sameOrder(kept.hits, results.hits)) return;
		setUpdate({
			kind: "done",
			result: { query, results: { ...results, hits: kept.hits } },
		});
		setSelected(kept.selected);
		setReordered(true);
	});
	useEffect(() => onReranked(applyReranked), []);

	// The cards become the results the answer is built from, so each citation has its card.
	useEffect(() => {
		// This webview only: the library's Ask page numbers its questions from 0 too.
		const un = getCurrentWebview().listen<AnswerResultsEvent>(RESULTS_EVENT, ({ payload }) => {
			if (payload.askId !== askId.current) return;
			// A deeper order of the search before would move the cards under the citations.
			searcher.cancel();
			setReordered(false);
			setUpdate({
				kind: "done",
				result: {
					query: askedQuery.current,
					results: payload.results,
					asked: true,
				},
			});
			setSelected((i) =>
				Math.max(0, Math.min(i, payload.results.hits.length - 1)),
			);
		});
		return () => void un.then((f) => f());
	}, [searcher]);
	useEffect(() => {
		const un = getCurrentWebview().listen<AnswerSentenceEvent>(SENTENCE_EVENT, ({ payload }) => {
			if (payload.askId !== askId.current) return;
			setAsk((a) =>
				a?.kind === "running" ? { ...a, sentences: [...a.sentences, payload.sentence] } : a,
			);
		});
		return () => void un.then((f) => f());
	}, []);

	const stopAsking = () => {
		void invoke("cancel_ask", { askId: askId.current }).catch(() => {});
		askId.current++;
	};

	/** `anyway`: the user's "Summarize anyway" after a weak-evidence warning. */
	const startAsking = (anyway = false) => {
		if (!fullQuery.trim()) return;
		stopAsking();
		const id = askId.current;
		const query = fullQuery;
		askedQuery.current = query;
		setAsk({ kind: "running", sentences: [] });
		invoke<Answer>("ask", {
			askId: id,
			query,
			utcOffsetMinutes: -new Date().getTimezoneOffset(),
			summarizeAnyway: anyway,
		}).then(
			(answer) => {
				if (askId.current === id)
					setAsk((a) => askOutcome({ answer }, a?.kind === "running" ? a.sentences : []));
			},
			(error) => {
				const next = askOutcome({ error });
				if (askId.current === id && next) setAsk(next);
			},
		);
	};
	/** Return or the send button: asking the same question again after the weak-evidence warning
	 * summarizes anyway. */
	const send = () =>
		startAsking(
			ask?.kind === "done" &&
				ask.answer.status === "weak_evidence" &&
				fullQuery === askedQuery.current,
		);
	useEffect(() => () => searcher.cancel(), [searcher]);

	// The window is created once and shown on each shortcut. Select the last query so typing
	// replaces it, and replay the entrance.
	useEffect(() => {
		const loadSuggestions = () =>
			void invoke<FilterSuggestion[]>("suggest_filters", {
				utcOffsetMinutes: -new Date().getTimezoneOffset(),
			}).then(setSuggestions, () => {});
		const loadOpenMethod = () =>
			void invoke<OpenMethod>("get_open_method").then(setOpenMethod, () => {});
		loadSuggestions();
		loadOpenMethod();
		const onFocus = () => {
			loadSuggestions();
			loadOpenMethod();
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
		invoke<IndexStatus>("get_index_status").then(
			(s) => setProgress(s.progress),
			() => {},
		);
		// Unknown until it answers; the dot stays hidden rather than guess.
		invoke<boolean>("get_air_gap").then(setAirGap, () => {});
		const indexing = listen<IndexProgress>(PROGRESS_EVENT, (e) =>
			setProgress(e.payload),
		);
		const air = listen<boolean>(AIR_GAP_EVENT, (e) => setAirGap(e.payload));
		const keys = listen(SHORTCUTS_EVENT, () => setSheet((open) => !open));
		return () => {
			void indexing.then((f) => f());
			void air.then((f) => f());
			void keys.then((f) => f());
		};
	}, []);

	const body = panelBody(fullQuery, update);
	const hits = body.kind === "hits" ? body.shown.results.hits : [];
	const keywordOnly =
		(body.kind === "hits" || body.kind === "noResults") &&
		body.shown.results.keywordOnly;
	// Answers need the search model even where search does without it.
	const noAnswers = body.kind === "modelMissing" || keywordOnly;
	const current: SearchHit | undefined = hits[selected];
	const showPreview = preview && current !== undefined;
	const level = expansion.chunkId === current?.chunkId ? expansion.level : 1;
	const setLevel = (n: number) =>
		current && setExpansion({ chunkId: current.chunkId, level: n });
	const op = palette ? null : activeOperator(query);
	const suggested = op ? matchSuggestions(suggestions, op, chips) : [];
	const commands = palette ? paletteItems(airGap, query.slice(1), t) : [];
	const options = palette ? commands.length : suggested.length;
	const active = Math.min(option, Math.max(options - 1, 0));
	const filters =
		body.kind === "hits" || body.kind === "noResults"
			? body.shown.results.filters
			: [];
	/** Q&A: the chat layout as soon as Tab switches, with the Air-Gap status in its header. */
	const chat = ask !== null;
	const partial =
		progress && (body.kind === "hits" || body.kind === "noResults")
			? partialText(progress)
			: null;
	const files = progress ? progress.queued + progress.running : 0;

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
		setChips([]);
		setMarked([]);
		setSheet(false);
		setCopyChoice(false);
		guard.cancel();
		setPreview(false);
		setActionError(null);
		void invoke("hide_window");
	};

	const act = async (cmd: HitCommand, hit: SearchHit) => {
		setCopyChoice(false);
		const shown = body.kind === "hits" && !body.shown.asked ? body.shown : null;
		try {
			await actOnHit(cmd, hit, openMethod, shown?.query);
			setActionError(null);
			if (cmd !== "reveal") hide();
		} catch (e) {
			setActionError(t(searchErrorKey(e)));
		}
	};

	/** `context`: chunks on each side to copy too. */
	const copyHit = (hit: SearchHit, context = 0) => {
		setCopyChoice(false);
		void guard.copy(citationSource(hit, context));
	};
	// A shown answer is what ⌘C and ⇧⌘C copy, in place of the selected card.
	const answer: CopySource | null =
		ask?.kind === "done" && ask.answer.status === "ok"
			? { kind: "answer", sentences: ask.answer.sentences }
			: null;

	// Settings takes focus, and the blur hides this panel (desktop.rs).
	const openModels = () => void invoke("open_settings", { pane: "models" });
	const openPrivacy = () => void invoke("open_settings", { pane: "privacy" });

	const acceptSuggestion = (s: FilterSuggestion) => {
		setChips((c) => withChip(c, s.chip));
		setQuery((q) => (op ? q.slice(0, op.start) : q));
		setOption(0);
	};

	const run = (command: PaletteCommand) =>
		// Add Folder and Compare bring the library forward, and this panel hides on the blur.
		void invoke("run_palette_command", { command }).catch(() =>
			setActionError(t("palette.failed")),
		);

	const runCommand = (item: PaletteItem) => {
		setQuery("");
		setOption(0);
		if (item.command === "ask") return setAsk({ kind: "idle" });
		run(
			item.command.kind === "compare"
				? { ...item.command, filter: chipQuery(chips, "") }
				: item.command,
		);
	};

	const mark = (hit: SearchHit) => {
		const next = toggleMark(marked, hit);
		if (next) setMarked(next);
		else setActionError(t("compare.tooMany", { count: MAX_MARKED }));
	};

	const compareMarked = () => {
		if (marked.length < 2) return;
		run({
			kind: "compare",
			query: query.trim(),
			filter: chipQuery(chips, ""),
			docIds: marked.map((h) => h.docId),
		});
		setMarked([]);
	};

	/** A typed operator followed by a space becomes a chip once Rust accepts it. */
	const chipFinishedToken = (value: string) => {
		const done = value.startsWith("/") ? null : finishedToken(value);
		if (!done) return;
		void invoke<FilterChip | null>("parse_filter", { token: done.token }).then(
			(chip) => {
				if (!chip) return;
				const typed = done.before + done.token;
				setChips((c) => withChip(c, chip));
				setQuery((q) =>
					q.startsWith(typed)
						? done.before + q.slice(typed.length).trimStart()
						: q,
				);
			},
			() => {},
		);
	};

	const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
		// Keys during IME composition (Korean, Japanese) belong to the IME.
		if (e.nativeEvent.isComposing) return;
		const el = e.currentTarget;
		const plain = !e.metaKey && !e.ctrlKey && !e.altKey;
		if (sheet && e.key === "Escape") {
			e.preventDefault();
			e.stopPropagation();
			setSheet(false);
			return;
		}
		if (
			guard.pending &&
			(e.key === "Escape" || (e.key === "Enter" && plain && !e.shiftKey))
		) {
			e.preventDefault();
			e.stopPropagation();
			if (e.key === "Escape") guard.cancel();
			else void guard.confirm();
			return;
		}
		if (copyChoice && current) {
			if (
				e.key === "Escape" ||
				(e.key === "Enter" && plain) ||
				keyCommand(e, false) === "copy"
			) {
				e.preventDefault();
				e.stopPropagation();
				if (e.key === "Escape") setCopyChoice(false);
				else copyHit(current, e.key === "Enter" ? level : 0);
				return;
			}
		}
		if (options > 0 && plain && !e.shiftKey) {
			if (e.key === "ArrowDown" || e.key === "ArrowUp") {
				e.preventDefault();
				const step = e.key === "ArrowDown" ? 1 : -1;
				setOption((active + step + options) % options);
				return;
			}
			if (e.key === "Enter" || (e.key === "Tab" && !palette)) {
				e.preventDefault();
				const s = suggested[active];
				const c = commands[active];
				if (palette && c) runCommand(c);
				else if (s) acceptSuggestion(s);
				return;
			}
		}
		if (
			e.key === "Backspace" &&
			chips.length > 0 &&
			el.selectionStart === 0 &&
			el.selectionEnd === 0
		) {
			e.preventDefault();
			setChips((c) => c.slice(0, -1));
			return;
		}
		if (e.key === "Tab" && plain && !e.shiftKey) {
			e.preventDefault();
			if (ask) stopAsking();
			setAsk(ask ? null : { kind: "idle" });
			return;
		}
		if (e.key === "Enter" && plain && !e.shiftKey && ask && !noAnswers) {
			e.preventDefault();
			send();
			return;
		}
		// → opens the preview only once the caret is at the end, so it still moves the caret; on
		// an open preview it shows one more chunk on each side.
		if (
			e.key === "ArrowRight" &&
			plain &&
			current &&
			el.selectionEnd === el.value.length &&
			(!preview || level < MAX_CONTEXT)
		) {
			e.preventDefault();
			if (preview) setLevel(level + 1);
			else setPreview(true);
			return;
		}
		if (e.key === "ArrowLeft" && plain && preview) {
			e.preventDefault();
			setCopyChoice(false);
			if (level > 1) setLevel(level - 1);
			else setPreview(false);
			return;
		}
		if (e.key === "Enter" && body.kind === "modelMissing") {
			e.preventDefault();
			openModels();
			return;
		}
		const textSelected = el.selectionStart !== el.selectionEnd;
		if (current && !textSelected && matchesAccel(e, MARK_ACCEL)) {
			e.preventDefault();
			mark(current);
			return;
		}
		if (marked.length >= 2 && matchesAccel(e, COMPARE_ACCEL)) {
			e.preventDefault();
			compareMarked();
			return;
		}
		const cmd = keyCommand(
			{
				key: e.key,
				metaKey: e.metaKey,
				shiftKey: e.shiftKey,
				altKey: e.altKey,
			},
			textSelected,
		);
		if (cmd === "close") return palette ? undefined : hide();
		if (cmd === "up" || cmd === "down") {
			e.preventDefault();
			select(moveSelection(selected, cmd, hits.length));
			return;
		}
		if ((cmd === "copy" || cmd === "copyMasked") && answer) {
			e.preventDefault();
			void (cmd === "copy" ? guard.copy(answer) : guard.copyMasked(answer));
			return;
		}
		if (!cmd || !current) return;
		e.preventDefault();
		if (cmd === "copyMasked") {
			setCopyChoice(false);
			void guard.copyMasked(citationSource(current));
			return;
		}
		// The preview shows more than the passage, so a copy asks which to take.
		if (cmd === "copy")
			return showPreview ? setCopyChoice(true) : copyHit(current);
		void act(cmd, current);
	};

	return (
		<ToastProvider label={t("ui.notifications")}>
			<main
				ref={panel}
				className="quick quick-enter"
				data-preview={showPreview || undefined}
				data-ask={chat ? "" : undefined}
			>
				<VisuallyHidden.Root asChild>
					<h1>{t("shortcuts.quickSearch")}</h1>
				</VisuallyHidden.Root>
				{/* The same element in both modes, so the field keeps focus and caret when Tab switches. In
				Q&A it is the chat's input bar, drawn under the answer (quick-search.css). */}
				<ChatInput
					className="quick-input"
					sendLabel={t("ask.send")}
					onSend={chat ? send : undefined}
					sendDisabled={
						!fullQuery.trim() || ask?.kind === "running" || noAnswers
					}
				>
					<SearchField
						ref={input}
						className="quick-field"
						// The only field, always focused, as in Spotlight. The caret shows focus (quick-search.css).
						data-focus-ring="caret"
						value={query}
						onChange={(v) => {
							setQuery(v);
							setOption(0);
							setActionError(null);
							guard.cancel();
							chipFinishedToken(v);
							// An answer belongs to the question it was asked for.
							if (ask && ask.kind !== "idle" && ask.kind !== "llmMissing") {
								stopAsking();
								setAsk({ kind: "idle" });
							}
						}}
						clearLabel={t("ui.clear")}
						chips={chips.map((c) => (
							<FilterChipTag
								key={c.text}
								chip={c}
								removeLabel={t("search.removeFilter", { filter: c.text })}
								onChange={(next) =>
									setChips((all) =>
										next
											? all.map((x) => (x.text === c.text ? next : x))
											: all.filter((x) => x.text !== c.text),
									)
								}
								onDone={() => input.current?.focus()}
							/>
						))}
						role="combobox"
						aria-expanded={options > 0 || hits.length > 0}
						aria-label={t("search.label")}
						aria-controls={options > 0 ? "quick-options" : "results"}
						aria-activedescendant={
							options > 0
								? `option-${active}`
								: current
									? `hit-${selected}`
									: undefined
						}
						placeholder={t(ask ? "ask.placeholder" : "search.placeholder")}
						autoFocus
						onKeyDown={onKeyDown}
					/>
					{airGap !== null && !chat && (
						<AirGapIndicator
							on={airGap}
							label={t(airGap ? "airgap.on" : "airgap.off")}
							tabIndex={-1}
							onClick={openPrivacy}
						/>
					)}
				</ChatInput>
				<div className="quick-body">
					{sheet && (
						<section className="quick-sheet" aria-label={t("quick.shortcuts")}>
							<h2 className="quick-group">{t("quick.shortcuts")}</h2>
							<dl>
								{QUICK_KEYS.map((row) => (
									<div key={row.label} className="quick-sheet-row">
										<dt>{t(row.label)}</dt>
										<dd>
											{row.keys.map((k) => (
												<KeyboardShortcut key={k.key} keys={k} />
											))}
										</dd>
									</div>
								))}
							</dl>
						</section>
					)}
					{!sheet && options > 0 && (
						<div
							id="quick-options"
							role="listbox"
							className="quick-options"
							aria-label={t(palette ? "palette.label" : "filter.suggestions")}
						>
							{palette
								? commands.map((c, i) => (
										<QuickOption
											key={c.id}
											index={i}
											selected={i === active}
											onPick={() => runCommand(c)}
										>
											{t(c.label, c.params)}
										</QuickOption>
									))
								: suggested.map((s, i) => (
										<QuickOption
											key={s.chip.text}
											index={i}
											selected={i === active}
											onPick={() => acceptSuggestion(s)}
										>
											{presetLabel(s)}
											<span className="quick-option-note">
												{s.count !== null
													? t("filter.files", { count: s.count })
													: s.preset
														? s.chip.text
														: ""}
											</span>
										</QuickOption>
									))}
						</div>
					)}
					{!sheet && palette && commands.length === 0 && (
						<p className="quick-line">{t("palette.none")}</p>
					)}
					{actionError && (
						<Banner tone="error" className="quick-banner">
							{actionError}
						</Banner>
					)}
					{guard.pending && (
						<div className="quick-pii">
							{/* An accessibility press takes focus despite the mousedown guard; give it
							back so Return and Esc still reach the field. */}
							<PiiPreview
								inline
								pending={guard.pending}
								onToggle={(kind, on) => {
									guard.toggle(kind, on);
									input.current?.focus();
								}}
								onCopy={() => {
									void guard.confirm();
									input.current?.focus();
								}}
								onCancel={() => {
									guard.cancel();
									input.current?.focus();
								}}
							/>
						</div>
					)}
					{partial && (
						<Banner tone="info" className="quick-banner">
							{partial}
						</Banner>
					)}
					{keywordOnly && !chat && (
						<Banner
							tone="info"
							className="quick-banner"
							action={
								<Button size="small" tabIndex={-1} onClick={openModels}>
									{t("quick.openModels")}
								</Button>
							}
						>
							{t("search.keywordOnly")}
						</Banner>
					)}
					{chat && (
						<QuickAnswer
							ask={ask}
							// Without the search model the banner below says what to do instead.
							hint={!noAnswers}
							question={askedQuery.current}
							hits={hits}
							airGap={airGap}
							onAirGap={openPrivacy}
							// A clicked chip or Stop takes focus from the field; give it back for typing.
							onCite={(card) => {
								select(card);
								input.current?.focus();
							}}
							onStop={() => {
								stopAsking();
								setAsk({ kind: "idle" });
								input.current?.focus();
							}}
							onOpenModels={openModels}
							onSummarizeAnyway={() => {
								startAsking(true);
								input.current?.focus();
							}}
							onCopy={
								answer
									? () => {
											void guard.copy(answer);
											input.current?.focus();
										}
									: undefined
							}
						/>
					)}
					{keywordOnly && chat && (
						<ModelMissing airGap={airGap === true} onOpenModels={openModels} />
					)}
					{!sheet && !palette && !(chat && body.kind === "tips") && (
						<PanelBody
							body={body}
							airGap={airGap === true}
							filters={filters}
							selected={selected}
							onSelect={select}
							marked={marked}
							onMark={(hit) => {
								mark(hit);
								input.current?.focus();
							}}
							onOpen={(hit) => void act("open", hit)}
							onOpenModels={openModels}
							listRef={list}
							preview={
								showPreview && current ? (
									<QuickPreview
										hit={current}
										index={selected + 1}
										level={level}
										onLevel={setLevel}
										copyChoice={copyChoice}
										onCopy={(context) => copyHit(current, context)}
										onOpen={() => void act("open", current)}
										onReveal={() => void act("reveal", current)}
										onCopyCitation={() => setCopyChoice(true)}
									/>
								) : null
							}
						/>
					)}
				</div>
				<LiveRegion
					text={
						body.kind !== "hits" || body.stale
							? null
							: reordered
								? t("search.reordered")
								: t("search.count", {
										query: fullQuery,
										count: body.shown.results.hits.length,
									})
					}
				/>
				<footer className="quick-footer">
					{footerHints(body, showPreview ? level : 0, ask !== null).map((h) => (
						<span key={h.label} className="quick-hint">
							<KeyboardShortcut keys={h.keys} />
							{t(h.label)}
						</span>
					))}
					{marked.length > 0 && (
						<Button
							size="small"
							className="quick-compare"
							tabIndex={-1}
							// The field keeps focus and its keys.
							onMouseDown={(e) => e.preventDefault()}
							disabled={marked.length < 2}
							onClick={compareMarked}
						>
							{t("compare.marked.button", { count: marked.length })}
							<KeyboardShortcut keys={accelKeys(COMPARE_ACCEL)} />
						</Button>
					)}
					{partial && (
						<span className="quick-status">
							{files
								? t("quick.indexing", { count: files })
								: progress?.ocrPages
									? t("footer.scans", { count: progress.ocrPages })
									: t("footer.scansFailed", { count: progress?.ocrFailed ?? 0 })}
						</span>
					)}
				</footer>
			</main>
			<Toast
				open={copied !== null}
				onOpenChange={(open) => !open && setCopied(null)}
				title={copied ?? ""}
				closeLabel={t("ui.close")}
				duration={COPIED_MS}
			/>
		</ToastProvider>
	);
}

/** A row of the suggestion or command list. Keys stay in the search field, which points at the
 * row with aria-activedescendant; a click must not take its focus. */
function QuickOption({
	index,
	selected,
	onPick,
	children,
}: {
	index: number;
	selected: boolean;
	onPick(): void;
	children: ReactNode;
}) {
	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: keyboard handled by the search input
		<div
			id={`option-${index}`}
			role="option"
			aria-selected={selected}
			tabIndex={-1}
			className="quick-option"
			onMouseDown={(e) => e.preventDefault()}
			onClick={onPick}
		>
			{children}
		</div>
	);
}

function ModelMissing({
	airGap,
	onOpenModels,
}: {
	airGap: boolean;
	onOpenModels(): void;
}) {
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
	marked: SearchHit[];
	onMark(hit: SearchHit): void;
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
	marked,
	onMark,
}: BodyProps) {
	switch (body.kind) {
		case "tips":
			// Usage tips only, never past searches: this panel floats over other apps.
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
					<li>
						<SquareSlash size={14} strokeWidth={1.5} aria-hidden />
						{t("quick.tipCommands")}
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
			return <ModelMissing airGap={airGap} onOpenModels={onOpenModels} />;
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
											marked={marked.some((m) => m.docId === hit.docId)}
											onMark={() => onMark(hit)}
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
