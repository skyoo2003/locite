// SPDX-License-Identifier: GPL-3.0-or-later
// Dev-only stand-in for the Rust backend: every command and event the frontend uses, answered from
// fixtures. Loaded only by the `mock-ipc` Vite plugin in `vite.config.ts` (dev server with
// VITE_MOCK_IPC=1). CI fails if MOCK_MARKER appears in dist/.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { favoriteFixture } from "./fixtures/documents";
import type { About } from "../ipc/About";
import type { Accent } from "../ipc/Accent";
import type { AddedFolder } from "../ipc/AddedFolder";
import type { Answer } from "../ipc/Answer";
import type { AnswerResultsEvent } from "../ipc/AnswerResultsEvent";
import type { AnswerSentenceEvent } from "../ipc/AnswerSentenceEvent";
import type { AppError } from "../ipc/AppError";
import type { AskTurn } from "../ipc/AskTurn";
import type { CopyPreview } from "../ipc/CopyPreview";
import type { CopySource } from "../ipc/CopySource";
import type { DocChange } from "../ipc/DocChange";
import type { Snapshot } from "../ipc/Snapshot";
import type { PiiKind } from "../ipc/PiiKind";
import type { FavoriteDoc } from "../ipc/FavoriteDoc";
import type { RecentDoc } from "../ipc/RecentDoc";
import type { RelatedDoc } from "../ipc/RelatedDoc";
import type { RerankedEvent } from "../ipc/RerankedEvent";
import type { SearchHit } from "../ipc/SearchHit";
import type { SuggestedDoc } from "../ipc/SuggestedDoc";
import type { Appearance } from "../ipc/Appearance";
import type { ExpandedContext } from "../ipc/ExpandedContext";
import type { FilterChip } from "../ipc/FilterChip";
import type { FilterSuggestion } from "../ipc/FilterSuggestion";
import type { PaletteCommand } from "../ipc/PaletteCommand";
import type { AvailableUpdate } from "../ipc/AvailableUpdate";
import type { Current } from "../ipc/Current";
import type { DownloadProgress } from "../ipc/DownloadProgress";
import type { ErrorCode } from "../ipc/ErrorCode";
import type { FailedDocument } from "../ipc/FailedDocument";
import type { FolderDrop } from "../ipc/FolderDrop";
import type { FolderInfo } from "../ipc/FolderInfo";
import type { ImportedFile } from "../ipc/ImportedFile";
import type { IndexProgress } from "../ipc/IndexProgress";
import type { IndexStatus } from "../ipc/IndexStatus";
import type { LegalText } from "../ipc/LegalText";
import type { MenuAction } from "../ipc/MenuAction";
import type { MenuContext } from "../ipc/MenuContext";
import type { ModelInfo } from "../ipc/ModelInfo";
import type { ModelKind } from "../ipc/ModelKind";
import type { OnboardingStep } from "../ipc/OnboardingStep";
import type { OpenMethod } from "../ipc/OpenMethod";
import type { OpenMode } from "../ipc/OpenMode";
import type { SourceView } from "../ipc/SourceView";
import type { ViewerRequest } from "../ipc/ViewerRequest";
import type { PackItem } from "../ipc/PackItem";
import type { PackRequest } from "../ipc/PackRequest";
import type { ScheduleSettings } from "../ipc/ScheduleSettings";
import type { ScheduleStatus } from "../ipc/ScheduleStatus";
import type { SearchResults } from "../ipc/SearchResults";
import type { CompareRequest } from "../ipc/CompareRequest";
import type { CompareResult } from "../ipc/CompareResult";
import type { Settings } from "../ipc/Settings";
import type { SkipCount } from "../ipc/SkipCount";
import type { SkipReason } from "../ipc/SkipReason";
import type { SettingsPane } from "../ipc/SettingsPane";
import type { SponsorLink } from "../ipc/SponsorLink";
import type { TextSize } from "../ipc/TextSize";
import type { Theme } from "../ipc/Theme";

export const MOCK_MARKER = "__LOCITE_MOCK_IPC__";

/** Every command the frontend invokes: arguments as the frontend sends them, results as Rust returns them. */
export type Commands = {
	search: (a: {
		query: string;
		utcOffsetMinutes: number;
		searchId?: number;
	}) => SearchResults;
	cancel_rerank: () => null;
	compare: (a: {
		askId: number;
		query: string;
		docIds: number[] | null;
		filter: string | null;
		utcOffsetMinutes: number;
		summarizeAnyway: boolean;
	}) => CompareResult;
	ask: (a: {
		askId: number;
		query: string;
		utcOffsetMinutes: number;
		summarizeAnyway: boolean;
		turn?: AskTurn;
	}) => Answer | Promise<Answer>;
	cancel_ask: (a: { askId: number }) => boolean;
	end_ask_session: (a: { sessionId: string }) => null;
	open_source: (a: {
		chunkId: number;
		mode: OpenMode;
		terms?: string[];
		query?: string;
	}) => null;
	source_view: (a: { chunkId: number }) => SourceView;
	read_source_bytes: (a: { chunkId: number }) => Promise<ArrayBuffer>;
	get_open_method: () => OpenMethod;
	set_open_method: (a: { method: OpenMethod }) => Settings;
	preview_copy: (a: { source: CopySource }) => CopyPreview;
	commit_copy: (a: {
		source: CopySource;
		masked: boolean;
		keep: PiiKind[];
	}) => number;
	expand_context: (a: {
		chunkId: number;
		before: number;
		after: number;
	}) => ExpandedContext;
	related_docs: (a: { docId: number; k?: number }) => RelatedDoc[];
	recent_docs: () => RecentDoc[];
	suggested_docs: () => SuggestedDoc[];
	opened_before: (a: { query: string }) => RecentDoc[];
	favorites: () => FavoriteDoc[];
	set_favorite: (a: { docId: number; on: boolean }) => null;
	parse_filter: (a: { token: string }) => FilterChip | null;
	suggest_filters: (a: { utcOffsetMinutes: number }) => FilterSuggestion[];
	run_palette_command: (a: { command: PaletteCommand }) => null;
	changes_since: (a: { since: number; folderId: number | null }) => DocChange[];
	list_snapshots: () => Snapshot[];
	mark_snapshot: (a: { name: string }) => Snapshot;
	get_air_gap: () => boolean;
	hide_window: () => null;
	/** `getCurrentWindow().setSize`. The harness frame takes the new height. */
	"plugin:window|set_size": (a: unknown) => null;
	list_folders: () => FolderInfo[];
	add_watched_folder: () => AddedFolder | null;
	remove_watched_folder: (a: { id: number }) => null;
	set_folder_enabled: (a: { id: number; enabled: boolean }) => null;
	list_failed_documents: (a: { folderId: number }) => FailedDocument[];
	folder_skips: (a: { folderId: number }) => SkipCount[];
	folder_skipped_files: (a: { folderId: number; reason: SkipReason }) => string[];
	set_folder_index_datasets: (a: { folderId: number; enabled: boolean }) => null;
	retry_document: (a: { docId: number }) => null;
	retry_scans: () => null;
	set_exclude_patterns: (a: { patterns: string }) => Settings;
	get_index_status: () => IndexStatus;
	get_schedule: () => ScheduleStatus;
	set_schedule: (a: { settings: ScheduleSettings }) => ScheduleStatus;
	get_settings: () => Settings;
	set_air_gap: (a: { enabled: boolean }) => null;
	set_onboarding: (a: { step: OnboardingStep }) => null;
	open_airgap_guide: () => SponsorLink | null;
	set_shortcut: (a: { shortcut: string }) => Settings;
	set_theme: (a: { theme: Theme }) => Settings;
	set_pii_warning: (a: { on: boolean }) => Settings;
	set_open_history: (a: { on: boolean }) => Settings;
	set_query_history: (a: { on: boolean }) => Settings;
	clear_history: () => null;
	set_text_size: (a: { size: TextSize }) => Settings;
	set_accent: (a: { accent: Accent }) => Settings;
	get_appearance: () => Appearance;
	dismiss_sponsor_banner: () => Settings;
	open_sponsor: (a: { channel: number }) => SponsorLink;
	list_models: () => ModelInfo[];
	download_model: (a: { id: string }) => null;
	cancel_model_download: (a: { id: string }) => boolean;
	set_model: (a: { kind: ModelKind; id: string | null }) => null;
	import_model_file: () => ImportedFile[] | null;
	check_for_update: () => AvailableUpdate | null;
	install_update: () => null;
	export_diagnostics: () => boolean;
	delete_all_indexes: () => null;
	get_about: () => About;
	read_legal_text: (a: { which: LegalText }) => string;
	open_settings: (a: { pane: SettingsPane }) => null;
	set_menu_context: (a: { context: MenuContext }) => null;
	pack_preview: (a: {
		chunkIds: number[];
		maskPii: boolean;
		includeFileNames: boolean;
	}) => PackItem[];
	export_pack_markdown: (a: { request: PackRequest }) => boolean;
};
export type Command = keyof Commands;

/** Events Rust emits that the frontend listens to, with their payloads. */
export type Events = {
	"index://progress": IndexProgress;
	"answer://results": AnswerResultsEvent;
	"answer://sentence": AnswerSentenceEvent;
	"ask://ended": null;
	"search://reranked": RerankedEvent;
	"index://schedule": Current;
	"models://progress": DownloadProgress;
	"sponsor://qr": SponsorLink;
	"ui://accent": string;
	"ui://appearance": Appearance;
	"menu://action": MenuAction;
	"compare://request": CompareRequest;
	"viewer://open": ViewerRequest;
	"settings://pane": SettingsPane;
	"settings://air-gap": boolean;
	"settings://link-qr": SponsorLink;
	"onboarding://folder": FolderDrop;
	/** Tauri's own drag events on the webview. The page uses them for the hover look only. */
	"tauri://drag-enter": { paths: string[]; position: { x: number; y: number } };
};
export type MockEvent = {
	[E in keyof Events]: { event: E; payload: Events[E] };
}[keyof Events];

/** The backend state one scenario runs against. */
export type Fixture = {
	settings: Settings;
	/** NSColor.controlAccentColor as Rust reports it. */
	systemAccent: string | null;
	folders: FolderInfo[];
	failed: Record<number, FailedDocument[]>;
	/** Each folder's `skipped_files` rows, by reason. */
	skips: Record<number, Partial<Record<SkipReason, string[]>>>;
	index: IndexStatus;
	schedule: ScheduleStatus;
	models: ModelInfo[];
	about: About;
	legal: string;
	search: (query: string) => SearchResults;
	compare: (query: string, docIds: number[] | null) => CompareResult;
	/** "weak": `ask` answers weak_evidence unless asked to summarize anyway. */
	evidence: "strong" | "weak";
	/** Questions an Ask session takes before `ask` says it ended; Rust's cap is 10. */
	askTurns: number;
	/** `ask` sends its checked sentences and never returns, as while the support check runs. */
	askStreamsOnly: boolean;
	/** The change history `changes_since` filters, newest first. */
	changes: DocChange[];
	snapshots: Snapshot[];
	/** `expand_context` for a chunk; null is a chunk that no longer exists. */
	context: (chunkId: number, level: number) => ExpandedContext | null;
	/** `related_docs` for a document. */
	related: (docId: number) => RelatedDoc[];
	/** `favorites`, newest first. */
	favorites: FavoriteDoc[];
	/** `recent_docs`, newest first. */
	recent: RecentDoc[];
	/** `suggested_docs`. */
	suggested: SuggestedDoc[];
	/** `opened_before` for any query, while search history is on. */
	openedBefore: RecentDoc[];
	sponsorQr: SponsorLink;
	update: AvailableUpdate | null;
	/** What the folder picker "picks"; null is a cancelled picker. */
	addResult: AddedFolder | null;
	/** What the save panel "picks"; false is a cancelled panel. */
	saveResult: boolean;
	/** `source_view` by chunk id, and the file `read_source_bytes` returns for it. */
	sources: Record<number, { view: SourceView; file: () => Promise<ArrayBuffer> }>;
	/** Commands that reject with this error code; "*" for every command. */
	fail: Partial<Record<Command | "*", ErrorCode>>;
	/** Commands that never answer, for loading states. */
	hang: Command[] | "all";
	/** Emitted once the UI has mounted, in order. */
	events: MockEvent[];
};

/** As `pii_guard::scan` at its stub stage: emails only. */
const EMAIL = /[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g;

/** As commands.rs `preview_copy`: the citation or answer text from the hits the UI was shown,
 * with PII looked for in excerpts and sentences only. */
function copyPreview(
	f: Fixture,
	shown: Map<number, SearchHit>,
	source: CopySource,
): CopyPreview {
	const hit = (id: number) => {
		const h = shown.get(id);
		if (!h)
			throw { code: "source_not_found", message: "mock" } satisfies AppError;
		return h;
	};
	const head = (h: SearchHit) =>
		[h.fileName, h.page !== null ? `p.${h.page}` : h.sectionPath]
			.filter(Boolean)
			.join(", ");
	let text = "";
	const prose: Array<[number, number]> = [];
	const add = (s: string, isProse = false) => {
		if (isProse) prose.push([text.length, text.length + s.length]);
		text += s;
	};
	if (source.kind === "citation") {
		const h = hit(source.chunkId);
		const ctx =
			source.before + source.after > 0
				? f.context(source.chunkId, source.before)
				: null;
		add(`[${head(h)}] "`);
		add((ctx?.text ?? h.snippet).split(/\s+/).join(" "), true);
		add('"');
	} else if (source.kind === "citations")
		source.chunkIds.forEach((id, i) => {
			const h = hit(id);
			add(`${i ? "\n" : ""}[${i + 1}] [${head(h)}] "`);
			add(h.snippet.split(/\s+/).join(" "), true);
			add('"');
		});
	else
		for (const s of source.sentences) {
			if (text) add(" ");
			add(s.text, true);
			for (const id of s.citations) {
				const h = shown.get(id);
				if (h) add(` [${head(h)}]`);
			}
		}
	const matches = prose.flatMap(([a, b]) =>
		[...text.slice(a, b).matchAll(EMAIL)].map((m) => ({
			kind: "email" as const,
			start: a + m.index,
			end: a + m.index + m[0].length,
		})),
	);
	return { text, matches, warn: f.settings.piiWarning };
}

/** As `rag::pack::items`: "Document A".. per document unless names are asked for, the
 * snippet masked with labels. The hash is a stand-in. */
function packItems(
	shown: Map<number, SearchHit>,
	chunkIds: number[],
	maskPii: boolean,
	includeFileNames: boolean,
): PackItem[] {
	if (chunkIds.length < 1 || chunkIds.length > 100)
		throw { code: "pack_request_invalid", message: "mock" } satisfies AppError;
	const docs: number[] = [];
	return chunkIds.map((id, i) => {
		const h = shown.get(id);
		if (!h) throw { code: "source_not_found", message: "mock" } satisfies AppError;
		if (!docs.includes(h.docId)) docs.push(h.docId);
		const masked = maskPii && h.snippet.search(EMAIL) !== -1;
		return {
			cite_no: i + 1,
			file_label: includeFileNames
				? h.fileName
				: `Document ${String.fromCharCode(64 + docs.indexOf(h.docId) + 1)}`,
			page: h.page,
			section: h.sectionPath,
			snippet: masked ? h.snippet.replace(EMAIL, "[REDACTED:EMAIL]") : h.snippet,
			masked,
			sha256_of_source_chunk: masked ? null : "0".repeat(64),
		};
	});
}

function handlers(f: Fixture): Commands {
	// Ask sessions: the questions answered in each, as `conversation::Sessions` keeps them.
	const sessions = new Map<string, string[]>();
	// Hits the UI was shown, by chunk id, so a copy can cite them.
	const shown = new Map<number, SearchHit>();
	const remember = (r: SearchResults) => {
		for (const h of r.hits) shown.set(h.chunkId, h);
		return r;
	};
	const settings = (patch: Partial<Settings>) => {
		Object.assign(f.settings, patch);
		return { ...f.settings };
	};
	const appearance = (): Appearance => ({
		theme: f.settings.theme,
		accent: f.settings.accent,
		textSize: f.settings.textSize,
		systemAccent: f.systemAccent,
		reduceTransparency: false,
	});
	// As appearance.rs does: a theme or accent change reaches every window as an event.
	const appearanceChanged = (s: Settings) => {
		emit("ui://appearance", appearance());
		return s;
	};
	// As lib.rs `load_model`: an installed model starts indexing the registered folders.
	const install = (id: string) => {
		for (const m of f.models)
			if (m.id === id) {
				m.installed = true;
				for (const file of m.files) file.installed = true;
				m.active ||= !f.models.some((x) => x.active);
			}
		const some = f.folders.length > 0;
		f.index = {
			indexing: true,
			progress: {
				queued: some ? 80 : 0,
				running: 0,
				done: some ? 40 : 0,
				failed: 0,
				ocrPages: 0,
				ocrFailed: 0,
				paused: false,
				phase: some ? "reading" : null,
			},
		};
		void emit("index://progress", f.index.progress);
	};
	return {
		search: ({ query }) => {
			// As lib.rs: with no embedding model loaded, search is off.
			if (!f.models.some((m) => m.kind === "embedding" && m.installed))
				throw { code: "model_missing", message: "mock" } satisfies AppError;
			return remember(f.search(query));
		},
		cancel_rerank: () => null,
		compare: ({ query, docIds }) => {
			const r = f.compare(query, docIds);
			for (const c of r.columns)
				for (const h of c.hits) shown.set(h.hit.chunkId, h.hit);
			return r;
		},
		// As commands.rs `ask`: no answer model is an error; otherwise one sentence citing the top hit.
		// A follow-up searches the questions before it joined, standing in for the rewrite.
		ask: ({ askId, query, summarizeAnyway, turn }) => {
			if (!f.models.some((m) => m.kind === "llm" && m.installed))
				throw { code: "llm_missing", message: "mock" } satisfies AppError;
			if (turn?.turn === 0) sessions.set(turn.sessionId, []);
			const asked = turn ? sessions.get(turn.sessionId) : [];
			if (turn && (turn.turn >= f.askTurns || asked?.length !== turn.turn))
				throw { code: "ask_session_ended", message: "mock" } satisfies AppError;
			const searched = asked?.length ? [...asked.slice(-3), query].join(" ") : null;
			const results = remember(f.search(searched ?? query));
			void emit("answer://results", { askId, results, searched });
			const top = results.hits[0];
			const answer: Answer = !top
				? { sentences: [], dropped: 0, versionValues: [], status: "insufficient_evidence" }
				: f.evidence === "weak" && !summarizeAnyway
					? { sentences: [], dropped: 0, versionValues: [], status: "weak_evidence" }
					: {
							sentences: [{ text: top.snippet, citations: [top.chunkId] }],
							dropped: 0,
							versionValues: [],
							status: "ok",
						};
			// As the guard streams them: each checked sentence before the answer returns.
			for (const sentence of answer.sentences)
				void emit("answer://sentence", { askId, sentence });
			if (f.askStreamsOnly) return new Promise<Answer>(() => {});
			if (answer.status !== "weak_evidence") asked?.push(query);
			return answer;
		},
		cancel_ask: () => false,
		end_ask_session: ({ sessionId }) => {
			sessions.delete(sessionId);
			return null;
		},
		open_source: () => null,
		source_view: ({ chunkId }) => {
			const s = f.sources[chunkId];
			if (!s) throw { code: "source_not_found", message: "mock" } satisfies AppError;
			return s.view;
		},
		read_source_bytes: async ({ chunkId }) => {
			const s = f.sources[chunkId];
			if (!s) throw { code: "source_not_found", message: "mock" } satisfies AppError;
			return s.file();
		},
		get_open_method: () => f.settings.openMethod,
		set_open_method: ({ method }) => settings({ openMethod: method }),
		preview_copy: ({ source }) => copyPreview(f, shown, source),
		commit_copy: ({ source, masked, keep }) =>
			masked
				? copyPreview(f, shown, source).matches.filter(
						(m) => !keep.includes(m.kind),
					).length
				: 0,
		expand_context: ({ chunkId, before }) => {
			const ctx = f.context(chunkId, before);
			if (!ctx) throw { code: "source_not_found", message: "mock" } satisfies AppError;
			return ctx;
		},
		related_docs: ({ docId }) => f.related(docId),
		recent_docs: () => [...f.recent],
		suggested_docs: () => [...f.suggested],
		opened_before: () => (f.settings.queryHistory ? [...f.openedBefore] : []),
		favorites: () => [...f.favorites],
		set_favorite: ({ docId, on }) => {
			const rest = f.favorites.filter((d) => d.docId !== docId);
			f.favorites = on ? [...favoriteFixture(docId), ...rest] : rest;
			return null;
		},
		parse_filter: ({ token }) => mockFilter(token),
		suggest_filters: () =>
			[
				...f.folders.map((x) => mockFilter(`folder:"${x.label}"`)),
				...["pdf", "md", "docx"].map((e) => mockFilter(`ext:${e}`)),
			].flatMap((chip, i) =>
				chip
					? [
							{
								chip,
								count: chip.filter.key === "ext" ? 12 - i : null,
								preset: null,
							},
						]
					: [],
			),
		run_palette_command: ({ command }) => {
			if (command.kind === "air_gap_on") {
				settings({ airGap: true });
				void emit("settings://air-gap", true);
			}
			return null;
		},
		changes_since: ({ since, folderId }) =>
			f.changes.filter(
				(c) => c.at >= since && (folderId === null || c.folderId === folderId),
			),
		list_snapshots: () => [...f.snapshots],
		// As commands.rs: trimmed, no quotes, and an existing name (any case) moves to now.
		mark_snapshot: ({ name }) => {
			const n = name.trim();
			if (!n || n.length > 80 || /["“”]/.test(n))
				throw { code: "snapshot_name_invalid", message: "mock" } satisfies AppError;
			const old = f.snapshots.find((s) => s.name.toLowerCase() === n.toLowerCase());
			const s = {
				id: old?.id ?? f.snapshots.length + 1,
				name: n,
				createdAt: Math.floor(Date.now() / 1000),
			};
			f.snapshots = [s, ...f.snapshots.filter((x) => x !== old)];
			return s;
		},
		get_air_gap: () => f.settings.airGap,
		hide_window: () => null,
		"plugin:window|set_size": (a) => {
			const height = /"height":([\d.]+)/.exec(JSON.stringify(a))?.[1];
			if (height) window.frameElement?.setAttribute("height", height);
			return null;
		},
		list_folders: () => f.folders.map((x) => ({ ...x })),
		add_watched_folder: () => {
			if (f.addResult) f.folders.push(f.addResult.folder);
			return f.addResult;
		},
		remove_watched_folder: ({ id }) => {
			f.folders = f.folders.filter((x) => x.id !== id);
			return null;
		},
		set_folder_enabled: ({ id, enabled }) => {
			for (const x of f.folders) if (x.id === id) x.enabled = enabled;
			return null;
		},
		list_failed_documents: ({ folderId }) => f.failed[folderId] ?? [],
		folder_skips: ({ folderId }) =>
			(Object.entries(f.skips[folderId] ?? {}) as [SkipReason, string[]][])
				.map(([reason, paths]) => ({ reason, count: paths.length }))
				.sort((a, b) => b.count - a.count),
		folder_skipped_files: ({ folderId, reason }) =>
			(f.skips[folderId]?.[reason] ?? []).slice(0, 1000),
		set_folder_index_datasets: ({ folderId, enabled }) => {
			const folder = f.folders.find((x) => x.id === folderId);
			if (folder) folder.indexDatasets = enabled;
			return null;
		},
		retry_document: () => null,
		retry_scans: () => null,
		set_exclude_patterns: ({ patterns }) =>
			settings({ excludePatterns: patterns }),
		get_index_status: () => f.index,
		get_schedule: () => f.schedule,
		set_schedule: ({ settings: s }) => {
			f.schedule = { ...f.schedule, settings: s };
			return f.schedule;
		},
		get_settings: () => ({ ...f.settings }),
		set_air_gap: ({ enabled }) => {
			settings({ airGap: enabled });
			return null;
		},
		set_onboarding: ({ step }) => {
			settings({ onboarding: step });
			return null;
		},
		open_airgap_guide: () => (f.settings.airGap ? f.sponsorQr : { kind: "browser" }),
		set_shortcut: ({ shortcut }) =>
			settings({ shortcut, shortcutRegistered: true }),
		set_theme: ({ theme }) => appearanceChanged(settings({ theme })),
		set_pii_warning: ({ on }) => settings({ piiWarning: on }),
		set_open_history: ({ on }) => {
			if (!on) f.recent = [];
			return settings({ openHistory: on });
		},
		set_query_history: ({ on }) => {
			if (!on) f.openedBefore = [];
			return settings({ queryHistory: on });
		},
		clear_history: () => {
			f.recent = [];
			f.openedBefore = [];
			return null;
		},
		set_accent: ({ accent }) => appearanceChanged(settings({ accent })),
		set_text_size: ({ size }) => appearanceChanged(settings({ textSize: size })),
		get_appearance: appearance,
		dismiss_sponsor_banner: () => settings({ sponsorBanner: false }),
		open_sponsor: () => (f.settings.airGap ? f.sponsorQr : { kind: "browser" }),
		list_models: () => f.models.map((m) => ({ ...m })),
		download_model: ({ id }) => {
			install(id);
			return null;
		},
		cancel_model_download: () => true,
		// The real app relaunches for an embedding model; the mock just moves the active flag.
		set_model: ({ kind, id }) => {
			for (const m of f.models) {
				if (m.kind === kind) m.active = m.id === id;
			}
			return null;
		},
		// The picker "picks" the models kit: every file of the first embedding model.
		import_model_file: () => {
			const m = f.models.find((x) => x.kind === "embedding" && !x.installed);
			if (!m) return null;
			install(m.id);
			return m.files.map((file, i) => ({
				id: m.id,
				name: file.name,
				modelInstalled: i === m.files.length - 1,
			}));
		},
		check_for_update: () => f.update,
		install_update: () => null,
		export_diagnostics: () => true,
		delete_all_indexes: () => null,
		get_about: () => f.about,
		read_legal_text: () => f.legal,
		open_settings: () => null,
		set_menu_context: () => null,
		pack_preview: ({ chunkIds, maskPii, includeFileNames }) =>
			packItems(shown, chunkIds, maskPii, includeFileNames),
		export_pack_markdown: ({ request }) => {
			packItems(shown, request.chunkIds, request.maskPii, request.includeFileNames);
			return f.saveResult;
		},
	};
}

/** Installs the mock as the Tauri IPC of this page, as window `label`. Returns a function that
 * emits the fixture's events and resolves once every command so far has answered. */
export function installMockIpc(label: string, f: Fixture) {
	const h = handlers(f);
	let inFlight = 0;
	mockWindows(label);
	mockIPC(
		async (cmd, args) => {
			if (!(cmd in h)) throw new Error(`mockIpc: no handler for "${cmd}"`);
			const name = cmd as Command;
			if (f.hang === "all" || f.hang.includes(name))
				return new Promise(() => {});
			inFlight++;
			try {
				// One macrotask, as a real IPC round trip would take.
				await new Promise((r) => setTimeout(r, 0));
				const code = f.fail[name] ?? f.fail["*"];
				if (code) throw { code, message: `mock ${code}` } satisfies AppError;
				return (h[name] as (a: unknown) => unknown)(args);
			} finally {
				inFlight--;
			}
		},
		{ shouldMockEvents: true },
	);
	(window as unknown as Record<string, boolean>)[MOCK_MARKER] = true;
	return {
		emitEvents: async () => {
			for (const e of f.events) await emit(e.event, e.payload);
		},
		idle: () => inFlight === 0,
	};
}

/** A stand-in for Rust's `parse_filter`: one `key:value` with a plausible value, else null. */
function mockFilter(token: string): FilterChip | null {
	const m = /^(type|ext|folder|after|before|changed):["“”]?([^"“”]+)["“”]?$/i.exec(
		token,
	);
	if (!m?.[1] || !m[2]) return null;
	const key = m[1].toLowerCase();
	const value = key === "ext" ? m[2].toLowerCase().replace(/^\./, "") : m[2];
	const valid =
		key === "type"
			? ["pdf", "doc", "text", "image"].includes(value.toLowerCase())
			: key === "ext"
				? /^[a-z0-9]+$/.test(value)
				: key === "folder" || key === "changed"
					? value.trim() !== ""
					: /^\d{4}(-(0[1-9]|1[0-2])(-(0[1-9]|[12]\d|3[01]))?)?$/.test(value);
	if (!valid) return null;
	const v = key === "type" ? value.toLowerCase() : value;
	const text = `${key}:${/\s/.test(v) ? `"${v}"` : v}`;
	return { filter: { key, value: v }, text } as FilterChip;
}
