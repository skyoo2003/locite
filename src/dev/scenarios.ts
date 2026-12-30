// SPDX-License-Identifier: GPL-3.0-or-later
// Every screen × state the harness can show. A state is the backend fixture plus the user steps
// that lead to it. /__harness lists them and `pnpm ui:snap` photographs each one.
import {
	DOCUMENTS,
	favoriteFixture,
	openedBeforeFixture,
	recentFixture,
	suggestedFixture,
} from "./fixtures/documents";
import { llm, models } from "./fixtures/state";
import { CONTRACT_VIEWS, contractFile, NOTES_STALE_VIEW, NOTES_VIEW } from "./fixtures/viewer";
import type { SourceView } from "../ipc/SourceView";

type PdfView = Extract<SourceView, { kind: "pdf" }>;
import type { Accent } from "../ipc/Accent";
import type { MenuAction } from "../ipc/MenuAction";
import type { OnboardingStep } from "../ipc/OnboardingStep";
import type { SettingsPane } from "../ipc/SettingsPane";
import type { Theme } from "../ipc/Theme";
import type { Fixture } from "./mockIpc";

export const LANGS = ["en", "ko"] as const;
export type Lang = (typeof LANGS)[number];
/** Accented, 40% longer en (src/lib/i18n.ts `pseudo`), for `pnpm ui:axe`'s clipping check only. */
export const PSEUDO = "en-XA";
export const TEXT_SIZES = ["default", "large"] as const;
export const THEMES = ["light", "dark"] as const;

/** Real window sizes from tauri.conf.json and desktop.rs. "tokens" is the harness's own page
 * (TokensPage.tsx), tall enough for every token and with no strings to translate. "components" and
 * "components-overlays" are ComponentsPage.tsx: every component, and one open overlay per state. */
export const WINDOWS = {
	"quick-search": {
		label: "quick-search",
		width: 680,
		height: 520,
		langs: LANGS,
	},
	main: { label: "main", width: 1080, height: 720, langs: LANGS },
	settings: { label: "settings", width: 680, height: 560, langs: LANGS },
	onboarding: { label: "onboarding", width: 600, height: 520, langs: LANGS },
	tokens: { label: "main", width: 1080, height: 1960, langs: ["en"] },
	components: { label: "main", width: 1080, height: 3800, langs: LANGS },
	"components-overlays": {
		label: "main",
		width: 1080,
		height: 720,
		langs: LANGS,
	},
} as const;
export type Screen = keyof typeof WINDOWS;

type Text = string | Record<Lang, string>;
export type Step =
	| { fill: string; text: Text }
	| { click: string }
	| { select: string; value: string }
	| { key: string; meta?: boolean }
	| { scroll: string }
	| { focus: string }
	| { context: string }
	| { wait: string };

export type Scenario = {
	screen: Screen;
	state: string;
	note: string;
	setup?: (f: Fixture) => void;
	steps?: Step[];
};

const SEARCH = "input[type=search]";
const query = (text: Text): Step[] => [{ fill: SEARCH, text }];
const results: Step = { wait: "[role=listbox]" };
const BUDGET = { en: "budget", ko: "예산" };
const ask = (text: Text, found = true): Step[] => [
	...query(text),
	{ wait: found ? "[role=listbox]" : ".quick-line" },
	{ key: "Tab" },
	{ key: "Enter" },
];
const withAnswerModel = (f: Fixture) => {
	f.models = f.models.map((m) => (m.kind === "llm" ? llm(true) : m));
};

// Main window: folder rows in the sidebar's Folders group (fixture order), the toolbar's "+".
const folderRow = (n: number) =>
	`.sidebar-section:last-child li:nth-child(${n}) .sidebar-item`;
const ADD_FOLDER = ".toolbar-trailing .icon-btn:last-child";
const SETTINGS_ADD =
	"#pane-folders .form-group:first-child .form-row:last-child .btn";

const firstRun = (f: Fixture) => {
	f.folders = [];
	f.failed = {};
	f.models = models(false);
	f.index = {
		indexing: false,
		progress: {
			queued: 0,
			running: 0,
			done: 0,
			failed: 0,
			ocrPages: 0,
			ocrFailed: 0,
			paused: false,
			phase: null,
		},
	};
	f.schedule.current = null;
};
/** No embedding model: search finds keywords only. */
const keywordOnly = (f: Fixture) => {
	const search = f.search;
	f.search = (q) => ({ ...search(q), keywordOnly: true });
};
const searchHistory = (f: Fixture) => {
	f.settings.queryHistory = true;
	f.openedBefore = openedBeforeFixture();
};
const favorites = (f: Fixture) => {
	f.favorites = [3, 1, 4].flatMap(favoriteFixture);
};
const airGapOff = (f: Fixture) => {
	f.settings.airGap = false;
};
const indexing = (f: Fixture) => {
	f.index.progress = {
		queued: 340,
		running: 2,
		done: 1200,
		failed: 2,
		ocrPages: 0,
		ocrFailed: 0,
		paused: false,
		phase: "reading",
	};
	f.schedule.current = {
		state: "normal",
		reason: "default",
		plan: { parseWorkers: 4, embedding: true },
	};
};
const paused = (f: Fixture) => {
	f.index.progress = {
		queued: 340,
		running: 0,
		done: 1200,
		failed: 0,
		ocrPages: 0,
		ocrFailed: 0,
		paused: true,
		phase: null,
	};
	f.schedule.settings.mode = "paused";
	f.schedule.current = {
		state: "paused",
		reason: "user_paused",
		plan: { parseWorkers: 0, embedding: false },
	};
};
/** Every file is in, and only scanned pages are left. */
const scans = (f: Fixture) => {
	indexing(f);
	f.index.indexing = true;
	f.index.progress = { ...f.index.progress, queued: 0, running: 0, ocrPages: 143, phase: null };
};
// A library that was empty at launch: its folders hold no documents yet.
const firstIndexing = (done: number, queued: number) => (f: Fixture) => {
	for (const folder of f.folders) {
		folder.documents = 0;
		folder.failed = 0;
	}
	f.failed = {};
	f.index = {
		indexing: true,
		progress: {
			queued,
			running: 2,
			done,
			failed: 0,
			ocrPages: 0,
			ocrFailed: 0,
			paused: false,
			phase: "reading",
		},
	};
};
const broadPath = (f: Fixture) => {
	const folder = {
		id: 5,
		path: "/Users/demo",
		label: "demo",
		status: "active" as const,
		enabled: true,
		documents: DOCUMENTS.length,
		failed: 0,
		skipped: 0,
		indexDatasets: false,
	};
	f.addResult = { folder, warning: "broad_path", files: 48_210 };
};

// A main-window state reached through the native menu bar, which sends `menu://action`.
/** The library after quick search sent a compare: the navigate action, then the request. */
const compareScenario = (
	state: string,
	note: string,
	docIds: number[] | null,
	setup?: (f: Fixture) => void,
): Scenario => ({
	screen: "main",
	state,
	note,
	setup: (f) => {
		setup?.(f);
		f.events.push(
			{ event: "menu://action", payload: { kind: "navigate", section: "compare" } },
			{
				event: "compare://request",
				payload: { query: "termination notice period", filter: "", docIds },
			},
		);
	},
	steps: [{ wait: ".compare-column[data-evidence]" }],
});

const menu = (
	state: string,
	note: string,
	action: MenuAction,
	wait?: string,
): Scenario => ({
	screen: "main",
	state,
	note,
	setup: (f) => {
		f.events.push({ event: "menu://action", payload: action });
	},
	steps: wait ? [{ wait }] : [],
});

// The library's Ask page, opened from the menu as Rust does, then `steps`.
const askState = (
	state: string,
	note: string,
	setup: ((f: Fixture) => void) | undefined,
	steps: Step[],
): Scenario => ({
	screen: "main",
	state,
	note,
	setup: (f) => {
		setup?.(f);
		f.events.push({
			event: "menu://action",
			payload: { kind: "navigate", section: "ask" },
		});
	},
	steps,
});
const askMain = (text: Text): Step[] => [
	{ fill: ".ask-input input", text },
	{ key: "Enter" },
];

// A settings state: the pane is picked as Rust does, with `settings://pane`, before any step.
const pane = (
	id: SettingsPane,
	note: string,
	more: Partial<Pick<Scenario, "state" | "setup" | "steps">> = {},
): Scenario => ({
	screen: "settings",
	state: more.state ?? id,
	note,
	setup: (f) => {
		f.events.push({ event: "settings://pane", payload: id });
		more.setup?.(f);
	},
	steps: [{ wait: `#pane-${id}:not([hidden])` }, ...(more.steps ?? [])],
});

// Onboarding: a fresh install (no folders, no model) opened at `step`.
const ONB_ADD = ".onb-drop .btn";
const ONB_DOWNLOAD = ".onb-options .onb-card:first-child .btn";
const ONB_IMPORT = ".onb-options .onb-card:last-child .btn";
const onb = (
	state: string,
	note: string,
	step: OnboardingStep,
	more: Partial<Pick<Scenario, "setup" | "steps">> = {},
): Scenario => ({
	screen: "onboarding",
	state,
	note,
	setup: (f) => {
		firstRun(f);
		f.settings.onboarding = step;
		more.setup?.(f);
	},
	steps: [{ wait: ".onb-step" }, ...(more.steps ?? [])],
});
const addedWork = (f: Fixture) => {
	const work = {
		id: 1,
		path: "/Users/demo/Documents/Work",
		label: "Work",
		status: "active" as const,
		enabled: true,
		documents: 0,
		failed: 0,
		skipped: 0,
		indexDatasets: false,
	};
	f.addResult = { folder: work, warning: null, files: 4210 };
};

// Tokens page: one state per theme with each accent, the live switch, and Increase Contrast
// (`pnpm ui:snap` emulates prefers-contrast: more for states named "increase-contrast").
const tokens = (theme: Theme, accent: Accent, note: string): Scenario => ({
	screen: "tokens",
	state: `${theme}-${accent}`,
	note,
	setup: (f) => {
		f.settings.theme = theme;
		f.settings.accent = accent;
	},
});
// Components page: everything in one state; each overlay opened by its trigger (ids in ComponentsPage).
const overlay = (
	state: string,
	note: string,
	open: Step[],
	wait: string,
): Scenario => ({
	screen: "components-overlays",
	state,
	note,
	steps: [...open, { wait }],
});
/** The library after a result was opened in the viewer, as `open_source` mode in_app sends it. */
const viewer = (
	state: string,
	note: string,
	view: SourceView,
	wait: string,
	file = contractFile,
): Scenario => ({
	screen: "main",
	state,
	note,
	setup: (f) => {
		f.sources[7001] = { view, file };
		f.events.push({
			event: "viewer://open",
			payload: { chunkId: 7001, terms: ["termination", "notice", "fee"] },
		});
	},
	steps: [{ wait }],
});
const [CONTRACT_P1, CONTRACT_P2] = CONTRACT_VIEWS as [PdfView, PdfView];

const keyOpen = (id: string): Step[] => [{ focus: id }, { key: "Enter" }];

export const SCENARIOS: Scenario[] = [
	// Onboarding window: four steps, each state of each step
	onb("welcome", "Step 1: what it does, the promise, how to verify", "welcome"),
	onb(
		"welcome-guide-qr",
		"Step 1: How to Verify with Air-Gap on: QR, nothing opened",
		"welcome",
		{
			setup: (f) => {
				f.settings.airGap = true;
			},
			steps: [{ click: ".onb-link" }, { wait: ".qr-link" }],
		},
	),
	onb("folder", "Step 2: drop zone and Choose Folder…", "folder"),
	onb(
		"folder-drop-hover",
		"Step 2: a folder dragged over the window",
		"folder",
		{
			setup: (f) => {
				f.events.push({
					event: "tauri://drag-enter",
					payload: { paths: [], position: { x: 300, y: 260 } },
				});
			},
			steps: [{ wait: ".onb-drop[data-hover]" }],
		},
	),
	onb(
		"folder-added",
		"Step 2: a folder added, with its file estimate",
		"folder",
		{
			setup: addedWork,
			steps: [{ click: ONB_ADD }, { wait: ".onb-step .banner-success" }],
		},
	),
	onb("folder-broad", "Step 2: a very broad folder, warned", "folder", {
		setup: broadPath,
		steps: [{ click: ONB_ADD }, { wait: ".onb-step .banner-warning" }],
	}),
	onb(
		"folder-drop-error",
		"Step 2: a dropped folder overlaps a watched one",
		"folder",
		{
			setup: (f) => {
				f.events.push({
					event: "onboarding://folder",
					payload: {
						kind: "failed",
						error: { code: "folder_overlap", message: "mock" },
					},
				});
			},
			steps: [{ wait: ".onb-step [role=alert]" }],
		},
	),
	onb("model", "Step 3: download or import, Air-Gap on", "model", {
		steps: [{ wait: ".onb-options" }],
	}),
	onb(
		"model-confirm",
		"Step 3: confirm turning Air-Gap off for the download",
		"model",
		{
			steps: [
				{ wait: ".onb-options" },
				{ click: ONB_DOWNLOAD },
				{ wait: "[role=alertdialog]" },
			],
		},
	),
	onb("model-downloading", "Step 3: downloading at 40%", "model", {
		setup: (f) => {
			f.hang = ["download_model"];
			airGapOff(f);
		},
		steps: [
			{ wait: ".onb-options" },
			{ click: ONB_DOWNLOAD },
			{ wait: ".onb-card .progress-bar" },
		],
	}),
	onb("model-installed", "Step 3: downloaded; Air-Gap is on again", "model", {
		steps: [
			{ wait: ".onb-options" },
			{ click: ONB_DOWNLOAD },
			{ click: ".alert-buttons .btn-primary" },
			{ wait: ".onb-step .banner-success" },
		],
	}),
	onb(
		"model-imported",
		"Step 3: imported; the integrity check passed",
		"model",
		{
			steps: [
				{ wait: ".onb-options" },
				{ click: ONB_IMPORT },
				{ wait: ".onb-step .banner-success" },
			],
		},
	),
	onb(
		"model-hash-mismatch",
		"Step 3: an imported file failed its integrity check",
		"model",
		{
			setup: (f) => {
				f.fail.import_model_file = "hash_mismatch";
			},
			steps: [
				{ wait: ".onb-options" },
				{ click: ONB_IMPORT },
				{ wait: ".onb-step [role=alert]" },
			],
		},
	),
	onb("try", "Step 4: the shortcut and a search field, indexing", "try", {
		setup: (f) => {
			f.models = models(true);
			firstIndexing(46, 72)(f);
		},
	}),
	onb(
		"try-results",
		"Step 4: a first search finds passages while indexing runs",
		"try",
		{
			setup: (f) => {
				f.models = models(true);
				firstIndexing(46, 72)(f);
			},
			steps: [...query(BUDGET), results],
		},
	),
	onb("try-scans", "Step 4: only scanned pages are left to read", "try", {
		setup: (f) => {
			f.models = models(true);
			scans(f);
		},
	}),
	onb("try-no-model", "Step 4: skipped the model, so search is off", "try", {
		steps: [...query(BUDGET), { wait: ".onb-step .banner-info" }],
	}),
	onb(
		"try-shortcut-conflict",
		"Step 4: another app holds the shortcut",
		"try",
		{
			setup: (f) => {
				f.models = models(true);
				f.settings.shortcutRegistered = false;
			},
		},
	),

	// Quick search (QuickSearchModal): the panel grows with its content, up to 520.
	{
		screen: "quick-search",
		state: "empty",
		note: "Just opened: usage tips, never recent queries",
	},
	{
		screen: "quick-search",
		state: "demo",
		note: "Just opened, answer model installed: where the landing page demo starts (pnpm ui:demo)",
		setup: withAnswerModel,
	},
	{
		screen: "quick-search",
		state: "loading",
		note: "Query typed, search still running: skeleton after 150ms",
		setup: (f) => {
			f.hang = ["search"];
		},
		steps: [...query(BUDGET), { wait: ".quick-loading" }],
	},
	{
		screen: "quick-search",
		state: "results",
		note: "Hits with highlights; first selected; group headers when there are more than four",
		steps: [...query(BUDGET), results],
	},
	{
		screen: "quick-search",
		state: "marked",
		note: "Two results marked for Compare with ⌘X; the footer offers Compare",
		steps: [
			...query(BUDGET),
			results,
			{ key: "x", meta: true },
			{ key: "ArrowDown" },
			{ key: "x", meta: true },
		],
	},
	{
		screen: "quick-search",
		state: "results-mixed",
		note: "Korean and English hits, long file name",
		steps: [...query("budget 예산"), results],
	},
	{
		screen: "quick-search",
		state: "keyboard-nav",
		note: "Arrow Down twice: selection on the third hit",
		steps: [
			...query(BUDGET),
			results,
			{ key: "ArrowDown" },
			{ key: "ArrowDown" },
		],
	},
	{
		screen: "quick-search",
		state: "keyboard-scroll",
		note: "Arrow Down ten times: the list scrolls to keep the selection in view",
		steps: [
			...query({ en: "the", ko: "the" }),
			results,
			...Array.from({ length: 10 }, (): Step => ({ key: "ArrowDown" })),
		],
	},
	{
		screen: "quick-search",
		state: "results-max",
		note: "50 hits, the most `search` returns (MAX_LIMIT): the list scrolls, rows keep their height",
		setup: (f) => {
			const search = f.search;
			f.search = (q) => {
				const r = search(q);
				const hits = Array.from({ length: 50 }, (_, i) => {
					const h = r.hits[i % r.hits.length];
					return h && { ...h, chunkId: 1000 + i };
				}).filter((h) => h !== undefined);
				return { ...r, hits };
			};
		},
		steps: [...query(BUDGET), results],
	},
	{
		screen: "quick-search",
		state: "typing",
		note: "Query changed, new results not back yet: the last ones stay, dimmed",
		setup: (f) => {
			const search = f.search;
			f.search = (q) => {
				// The first search answers; every later one hangs.
				f.hang = ["search"];
				return search(q);
			};
		},
		steps: [
			...query(BUDGET),
			results,
			...query({ en: "budget plan", ko: "예산 계획" }),
			{ wait: ".quick-results[data-stale]" },
		],
	},
	{
		screen: "quick-search",
		state: "preview",
		note: "→ on the first hit: expanded context with its source chip",
		steps: [
			...query(BUDGET),
			results,
			{ key: "ArrowRight" },
			{ wait: ".hit-context-near" },
		],
	},
	{
		screen: "quick-search",
		state: "preview-keyboard",
		note: "↓ with the preview open moves the preview along",
		steps: [
			...query(BUDGET),
			results,
			{ key: "ArrowRight" },
			{ key: "ArrowDown" },
			{ wait: ".hit-context-near" },
		],
	},
	{
		screen: "quick-search",
		state: "filters",
		note: "Operators parsed into chips inside the field",
		steps: [...query("budget type:pdf after:2026-01"), results],
	},
	{
		screen: "quick-search",
		state: "filters-no-results",
		note: "Nothing matches with filters: suggest removing one",
		steps: [...query("zebra type:pdf after:2026-01"), { wait: ".quick-line" }],
	},
	{
		screen: "quick-search",
		state: "ask-empty",
		note: "Tab on an empty field: the chat layout at once",
		steps: [{ key: "Tab" }, { wait: ".quick-chat" }],
	},
	{
		screen: "quick-search",
		state: "ask",
		note: "Tab: Q&A mode, results kept below the hint",
		steps: [...query(BUDGET), results, { key: "Tab" }, { wait: ".quick-line" }],
	},
	{
		screen: "quick-search",
		state: "ask-answer",
		note: "Return in Q&A: cited sentences with source chips above their cards",
		setup: withAnswerModel,
		steps: [...ask(BUDGET), { wait: ".quick-answer .source-chip" }],
	},
	{
		screen: "quick-search",
		state: "ask-running",
		note: "The answer model is writing: the typing indicator and Stop",
		setup: (f) => {
			withAnswerModel(f);
			f.hang = ["ask"];
		},
		steps: [...ask(BUDGET), { wait: ".chat-typing" }],
	},
	{
		screen: "quick-search",
		state: "ask-streaming",
		note: "Checked sentences shown dimmed while the rest of the checks run",
		setup: (f) => {
			withAnswerModel(f);
			f.askStreamsOnly = true;
		},
		steps: [...ask(BUDGET), { wait: ".answer-text[data-provisional]" }],
	},
	{
		screen: "quick-search",
		state: "ask-llm-missing",
		note: "No answer model: install guidance, the results stay",
		steps: [...ask(BUDGET), { wait: ".quick-banner" }],
	},
	{
		screen: "quick-search",
		state: "ask-not-found",
		note: "Nothing to answer from: the not-found message, no model call",
		setup: withAnswerModel,
		steps: [
			...ask({ en: "zebra", ko: "zebra" }, false),
			{ wait: ".quick-not-found" },
		],
	},
	{
		screen: "quick-search",
		state: "partial-indexing",
		note: "Results while 342 files are still indexing: banner and footer status",
		setup: indexing,
		steps: [...query(BUDGET), results],
	},
	{
		screen: "quick-search",
		state: "partial-scans",
		note: "Results while 143 scanned pages wait for OCR: banner and footer status",
		setup: scans,
		steps: [...query(BUDGET), results],
	},
	{
		screen: "quick-search",
		state: "no-results",
		note: "Nothing matches",
		steps: [
			...query({ en: "zebra crossing", ko: "얼룩말" }),
			{ wait: ".quick-line" },
		],
	},
	{
		screen: "quick-search",
		state: "ask-model-missing",
		note: "Tab with no embedding model: the chat layout, the install banner, and no send",
		setup: (f) => {
			f.fail.search = "model_missing";
		},
		steps: [
			...query(BUDGET),
			{ wait: ".quick-body .banner" },
			{ key: "Tab" },
			{ wait: ".quick-chat" },
		],
	},
	{
		screen: "quick-search",
		state: "model-missing",
		note: "Search refused: no embedding model (Air-Gap off); ↵ opens Settings › Models",
		setup: (f) => {
			airGapOff(f);
			f.fail.search = "model_missing";
		},
		steps: [...query(BUDGET), { wait: ".quick-body .banner" }],
	},
	{
		screen: "quick-search",
		state: "keyword-only",
		note: "No embedding model: keyword matches, and a line that says so",
		setup: keywordOnly,
		steps: [...query(BUDGET), { wait: ".quick-body .banner" }],
	},
	{
		screen: "quick-search",
		state: "ask-keyword-only",
		note: "Tab with no embedding model: answers still need it, and there is no send",
		setup: keywordOnly,
		steps: [
			...query(BUDGET),
			{ wait: ".quick-body .banner" },
			{ key: "Tab" },
			{ wait: ".quick-chat" },
		],
	},
	{
		screen: "quick-search",
		state: "airgap-blocked",
		note: "No model and Air-Gap on: the download is blocked, so import a file instead",
		setup: (f) => {
			f.fail.search = "model_missing";
		},
		steps: [...query(BUDGET), { wait: ".quick-body .banner" }],
	},
	{
		screen: "quick-search",
		state: "error",
		note: "Search failed",
		setup: (f) => {
			f.fail.search = "search_failed";
		},
		steps: [...query(BUDGET), { wait: "[role=alert]" }],
	},
	{
		screen: "quick-search",
		state: "source-missing",
		note: "Enter on a hit whose file was moved",
		setup: (f) => {
			f.fail.open_source = "source_not_found";
		},
		steps: [
			...query(BUDGET),
			results,
			{ key: "Enter" },
			{ wait: "[role=alert]" },
		],
	},
	{
		screen: "quick-search",
		state: "copied",
		note: "⌘C copied the citation: a toast for 1.5s",
		steps: [
			...query(BUDGET),
			results,
			{ key: "c", meta: true },
			{ wait: ".toast" },
		],
	},

	// Main window: the library (docs/design/ia.md)
	{ screen: "main", state: "search-empty", note: "Opens on Search: hint only" },
	{
		screen: "main",
		state: "search-recent",
		note: "Opens on Search: hint, then recently opened documents, one of them changed since",
		setup: (f) => {
			f.recent = recentFixture();
		},
		steps: [{ wait: ".doc-list-row" }],
	},
	{
		screen: "main",
		state: "search-favorites",
		note: "Opens on Search: hint, then the favorites, each with its star on",
		setup: favorites,
		steps: [{ wait: ".doc-list-row" }],
	},
	{
		screen: "main",
		state: "search-favorites-recent",
		note: "Opens on Search: hint, favorites, then recently opened documents",
		setup: (f) => {
			favorites(f);
			f.recent = recentFixture();
		},
		steps: [{ wait: ".doc-list + .doc-list" }],
	},
	{
		screen: "main",
		state: "search-similar",
		note: "Opens on Search: hint, favorites, recent documents, then documents similar to them",
		setup: (f) => {
			favorites(f);
			f.recent = recentFixture();
			f.suggested = [
				...suggestedFixture(1, false, [[15, ["budget", "field"]]]),
				...suggestedFixture(2, false, [[7, ["예산", "검토"]]]),
				...suggestedFixture(3, false, [[23, ["budget", "review"]]]),
				...suggestedFixture(4, true, [[21, ["days", "claim"]]]),
			];
		},
		steps: [
			{ wait: ".doc-list + .doc-list + .doc-list" },
			{ focus: ".doc-list:last-child li:last-child button" },
		],
	},
	{
		screen: "main",
		state: "search-similar-favorites",
		note: "Opens on Search: nothing opened, so only favorites and documents similar to them",
		setup: (f) => {
			favorites(f);
			f.suggested = [
				...suggestedFixture(3, true, [[29, ["budget", "review"]]]),
				...suggestedFixture(1, true, [[15, ["budget", "field"]]]),
				...suggestedFixture(4, true, [[21, ["days", "claim"]]]),
			];
		},
		steps: [{ wait: ".doc-list + .doc-list" }],
	},
	{
		screen: "main",
		state: "search-favorite-on",
		note: "The selected hit's document is a favorite: its star is on",
		setup: (f) => {
			f.favorites = DOCUMENTS.flatMap((d) => favoriteFixture(d.docId));
		},
		steps: [
			...query(BUDGET),
			results,
			{ wait: ".search-detail .favorite[aria-pressed=true]" },
		],
	},
	{
		screen: "main",
		state: "search-results",
		note: "Toolbar search: hits, first selected",
		steps: [...query(BUDGET), results],
	},
	{
		screen: "main",
		state: "search-opened-before",
		note: "Search history on: the documents opened from this search before, above the results",
		setup: searchHistory,
		steps: [...query(BUDGET), results, { wait: ".library-search > .doc-list" }],
	},
	{
		screen: "main",
		state: "search-no-results-opened-before",
		note: "Search history on: nothing matches now, but documents were opened from this search",
		setup: searchHistory,
		steps: [
			...query({ en: "zebra crossing", ko: "얼룩말" }),
			{ wait: ".library-search .empty-state" },
			{ wait: ".library-search > .doc-list" },
		],
	},
	{
		screen: "main",
		state: "search-keyboard",
		note: "Arrow Down twice from the toolbar field",
		steps: [
			...query(BUDGET),
			results,
			{ key: "ArrowDown" },
			{ key: "ArrowDown" },
		],
	},
	{
		screen: "main",
		state: "search-versions",
		note: "→ shows the selected hit's other versions",
		steps: [
			...query(BUDGET),
			results,
			{ key: "ArrowRight" },
			{ wait: ".hit-nested" },
		],
	},
	{
		screen: "main",
		state: "search-filters",
		note: "Operators parsed into tags",
		steps: [...query("budget type:pdf after:2026-01"), results],
	},
	{
		screen: "main",
		state: "search-partial-indexing",
		note: "Results while 342 files are still indexing",
		setup: indexing,
		steps: [...query(BUDGET), results],
	},
	{
		screen: "main",
		state: "search-no-results",
		note: "Nothing matches",
		steps: [
			...query({ en: "zebra crossing", ko: "얼룩말" }),
			{ wait: ".library-search .empty-state" },
		],
	},
	{
		screen: "main",
		state: "search-keyword-only",
		note: "No embedding model: keyword matches under a line that says so",
		setup: keywordOnly,
		steps: [...query(BUDGET), results],
	},
	{
		screen: "main",
		state: "search-model-missing",
		note: "Search refused: no embedding model",
		setup: (f) => {
			f.fail.search = "model_missing";
		},
		steps: [...query(BUDGET), { wait: "[role=alert]" }],
	},
	{
		screen: "main",
		state: "search-copied",
		note: "⌘C on the selected hit copied its citation",
		steps: [...query(BUDGET), results, { key: "c", meta: true }],
	},
	{
		screen: "main",
		state: "search-marked",
		note: "Two results marked with ⌘X and ⌘-click, and Export 2… above the list",
		steps: [
			...query(BUDGET),
			results,
			{ key: "x", meta: true },
			{ key: "ArrowDown" },
			{ key: "ArrowDown" },
			{ key: "x", meta: true },
			{ wait: ".search-export" },
		],
	},
	askState("ask", "Ask before a question: what answers come from, and the input bar", undefined, [
		{ wait: ".ask-page .empty-state" },
	]),
	askState("ask-no-folders", "Ask with no folders yet: Add Folder…", (f) => {
		f.folders = [];
	}, [{ wait: ".ask-page .empty-state .btn" }]),
	askState(
		"ask-running",
		"The answer model is writing: the question, the typing indicator, and Stop",
		(f) => {
			withAnswerModel(f);
			f.hang = ["ask"];
		},
		[...askMain(BUDGET), { wait: ".ask-page .chat-typing" }],
	),
	askState(
		"ask-streaming",
		"Checked sentences shown dimmed while the rest of the checks run",
		(f) => {
			withAnswerModel(f);
			f.askStreamsOnly = true;
		},
		[...askMain(BUDGET), { wait: ".ask-page .answer-text[data-provisional]" }],
	),
	askState("ask-answer", "A cited answer, as quick search shows it", withAnswerModel, [
		...askMain(BUDGET),
		{ wait: ".ask-answer .source-chip" },
	]),
	askState(
		"ask-follow-up",
		"A follow-up: \"Searched for\" the rewritten query, then its cited answer",
		withAnswerModel,
		[
			...askMain(BUDGET),
			{ wait: ".ask-answer .source-chip" },
			...askMain({ en: "and the quarterly report?", ko: "분기 보고서는?" }),
			{ wait: ".ask-thread > p + .chat-answer-row .source-chip" },
		],
	),
	askState(
		"ask-partial-indexing",
		"An answer while 342 files are still indexing",
		(f) => {
			indexing(f);
			withAnswerModel(f);
		},
		[...askMain(BUDGET), { wait: ".ask-answer .source-chip" }],
	),
	askState(
		"ask-weak",
		"Weak evidence: the warning and Summarize Anyway, no model call",
		(f) => {
			withAnswerModel(f);
			f.evidence = "weak";
		},
		[...askMain(BUDGET), { wait: ".ask-thread .banner" }],
	),
	askState("ask-not-found", "Nothing to answer from: the not-found message", withAnswerModel, [
		...askMain({ en: "zebra", ko: "zebra" }),
		{ wait: ".ask-not-found" },
	]),
	askState("ask-llm-missing", "No answer model: install it in Settings › Models", airGapOff, [
		...askMain(BUDGET),
		{ wait: ".ask-thread .banner" },
	]),
	askState(
		"ask-airgap-blocked",
		"No answer model and Air-Gap on: import the file instead",
		undefined,
		[...askMain(BUDGET), { wait: ".ask-thread .banner" }],
	),
	askState(
		"ask-model-missing",
		"No search model: install it in Settings › Models",
		(f) => {
			airGapOff(f);
			withAnswerModel(f);
			f.fail.ask = "model_missing";
		},
		[...askMain(BUDGET), { wait: ".ask-thread .banner" }],
	),
	askState(
		"ask-error",
		"The answer failed: error banner, ask again",
		(f) => {
			withAnswerModel(f);
			f.fail.ask = "answer_failed";
		},
		[...askMain(BUDGET), { wait: ".ask-thread .banner" }],
	),
	askState(
		"ask-ended",
		"The session ended (idle or 10 questions): the next question starts a new chat",
		(f) => {
			withAnswerModel(f);
			f.askTurns = 1;
		},
		[
			...askMain(BUDGET),
			{ wait: ".ask-answer .source-chip" },
			...askMain({ en: "and the quarterly report?", ko: "분기 보고서는?" }),
			{ wait: ".ask-thread .banner" },
		],
	),
	menu("compare-empty", "Compare with no question yet", {
		kind: "navigate",
		section: "compare",
	}),
	viewer(
		"viewer-pdf",
		"A scanned contract's clause 7 lit on page 1, boxes from the Rust DoD test's OCR",
		CONTRACT_P1,
		'.viewer-page[data-page="1"][data-rendered] .viewer-highlight',
	),
	viewer(
		"viewer-pdf-rotated",
		"Schedule A on page 2, a page stored with /Rotate 90",
		CONTRACT_P2,
		'.viewer-page[data-page="2"][data-rendered] .viewer-highlight',
	),
	viewer(
		"viewer-stale",
		"The PDF changed after indexing: warning, page 1, no boxes",
		{ ...CONTRACT_P1, sha256: "0".repeat(64) },
		'.viewer-page[data-page="1"][data-rendered]',
	),
	viewer("viewer-text", "A Markdown note with the chunk marked", NOTES_VIEW, ".viewer-chunk"),
	viewer(
		"viewer-text-stale",
		"The note changed after indexing: warning, scrolled to its section",
		NOTES_STALE_VIEW,
		".viewer-stale",
	),
	compareScenario(
		"compare",
		"Compare: “termination notice period” across three contracts, a source in each column",
		null,
	),
	{
		...compareScenario(
			"compare-running",
			"Compare: the model is writing, with Stop above the loading columns",
			null,
			(f) => {
				f.hang = ["compare"];
			},
		),
		steps: [{ wait: ".compare-running" }],
	},
	{
		...compareScenario(
			"compare-stopped",
			"Compare: stopped by the user or by a newer question, ready to run again",
			null,
			(f) => {
				f.fail.compare = "answer_cancelled";
			},
		),
		steps: [{ wait: ".compare-page .banner" }],
	},
	{
		...compareScenario(
			"compare-conflicts",
			"Compare: the possible-conflict sheet, notice periods side by side with the values marked",
			null,
		),
		steps: [
			{ wait: ".compare-column[data-evidence]" },
			{ click: ".compare-conflict-badge" },
			{ wait: ".compare-conflict-pair" },
		],
	},
	{
		...compareScenario(
			"compare-export",
			"Compare: the export sheet with the three excerpts, masking on and file names off",
			null,
		),
		steps: [
			{ wait: ".compare-column[data-evidence]" },
			{ click: ".compare-actions .btn:last-child" },
			{ wait: ".pack-items" },
		],
	},
	compareScenario(
		"compare-not-found",
		"Compare: one of the three marked documents says nothing on the question",
		[101, 102, 104],
	),
	menu(
		"changes",
		"Changes: the past week, with a deleted and a renamed file",
		{ kind: "navigate", section: "changes" },
		".changes-list",
	),
	{
		screen: "main",
		state: "folder",
		note: "A folder with two failed files",
		steps: [{ click: folderRow(1) }, { wait: ".folder-failed" }],
	},
	{
		screen: "main",
		state: "folder-paused",
		note: "A paused folder, left out of search",
		steps: [{ click: folderRow(3) }, { wait: ".folder-page" }],
	},
	{
		screen: "main",
		state: "folder-unavailable",
		note: "A folder on a disconnected volume",
		steps: [{ click: folderRow(4) }, { wait: ".folder-page" }],
	},
	{
		screen: "main",
		state: "folder-failed-reasons",
		note: "Every reason a file fails, each with what to do",
		setup: (f) => {
			const reasons = [
				["Legal/Signed NDA (locked).pdf", "encrypted"],
				["Drafts/minutes 2003.docx", "old_format"],
				["Drafts/broken export.docx", "corrupted"],
				["Scans/2019 archive (612 pages).pdf", "too_large"],
				["Scans/receipt photo.jpg", "ocr_failed"],
				["Shared/permissions test.txt", "read_failed"],
				["Notes/long meeting.md", "embed_failed"],
				["Drafts/odd format.docx", "parse_failed"],
				["Scans/vendor brochure.pdf", "crashed"],
				["Scans/site survey photo.png", "timed_out"],
			] as const;
			f.failed = {
				1: reasons.map(([relPath, reason], i) => ({
					docId: 901 + i,
					relPath,
					reason,
				})),
			};
			const work = f.folders[0];
			if (work) work.failed = reasons.length;
		},
		steps: [{ click: folderRow(1) }, { wait: ".folder-failed" }],
	},
	{
		screen: "main",
		state: "first-indexing-model",
		note: "First indexing: folders added, the search model is not loaded",
		setup: (f) => {
			firstIndexing(0, 0)(f);
			f.index.indexing = false;
			f.models = models(false);
		},
		steps: [{ wait: ".empty-state .btn" }],
	},
	{
		screen: "main",
		state: "first-indexing",
		note: "First indexing: nothing searchable yet",
		setup: firstIndexing(0, 118),
		steps: [{ wait: ".first-index" }],
	},
	{
		screen: "main",
		state: "first-indexing-partial",
		note: "First indexing: some documents in, search already works",
		setup: firstIndexing(46, 72),
		steps: [{ wait: ".first-index" }],
	},
	{
		screen: "main",
		state: "first-indexing-scans",
		note: "First indexing: every file is in, scanned pages are left",
		setup: (f) => {
			firstIndexing(118, 0)(f);
			f.index.progress = { ...f.index.progress, running: 0, ocrPages: 143, phase: null };
		},
		steps: [{ wait: ".empty-state" }],
	},
	{
		screen: "main",
		state: "first-indexing-done",
		note: "First indexing finished: completion toast",
		setup: (f) => {
			firstIndexing(118, 0)(f);
			f.events.push({
				event: "index://progress",
				payload: {
					queued: 0,
					running: 0,
					done: 120,
					failed: 0,
					ocrPages: 0,
					ocrFailed: 0,
					paused: false,
					phase: null,
				},
			});
		},
		steps: [{ wait: ".toast" }],
	},
	{
		screen: "main",
		state: "first-run",
		note: "No folders, never indexed",
		setup: firstRun,
	},
	{
		screen: "main",
		state: "indexing",
		note: "Sidebar footer while indexing, details open",
		setup: indexing,
		steps: [{ click: ".index-footer" }, { wait: ".index-footer-details" }],
	},
	{
		screen: "main",
		state: "reading-scans",
		note: "Sidebar footer while only scanned pages are left, details open",
		setup: scans,
		steps: [{ click: ".index-footer" }, { wait: ".index-footer-details" }],
	},
	{
		screen: "main",
		state: "scans-failed",
		note: "Sidebar footer when scanned pages failed every retry, details open",
		setup: (f) => {
			scans(f);
			f.index.progress = { ...f.index.progress, ocrPages: 0, ocrFailed: 3 };
		},
		steps: [{ click: ".index-footer" }, { wait: ".index-footer-details" }],
	},
	{
		screen: "main",
		state: "indexing-paused",
		note: "Indexing paused by the user",
		setup: paused,
		steps: [{ click: ".index-footer" }, { wait: ".index-footer-details" }],
	},
	{
		screen: "main",
		state: "airgap-off",
		note: "Toolbar indicator with Air-Gap off",
		setup: airGapOff,
	},
	{
		screen: "main",
		state: "add-folder-broad-path",
		note: "Added a very broad folder: notice, folder page",
		setup: broadPath,
		steps: [{ click: ADD_FOLDER }, { wait: ".folder-page" }],
	},
	{
		screen: "main",
		state: "add-folder-error",
		note: "Adding an overlapping folder fails",
		setup: (f) => {
			f.fail.add_watched_folder = "folder_overlap";
		},
		steps: [{ click: ADD_FOLDER }, { wait: "[role=alert]" }],
	},
	menu(
		"shortcuts",
		"Help › Keyboard Shortcuts sheet",
		{ kind: "show_shortcuts" },
		"[role=dialog]",
	),
	menu(
		"sidebar-hidden",
		"View › Hide Sidebar",
		{ kind: "toggle_sidebar" },
		".library[data-sidebar=hidden]",
	),
	{
		screen: "main",
		state: "sponsor-banner",
		note: "One-time milestone banner: quiet, inline, dismissed in Rust as soon as it shows",
		setup: (f) => {
			f.settings.sponsorBanner = true;
		},
		steps: [{ wait: ".banner-neutral" }],
	},
	{
		screen: "main",
		state: "theme-oled-dark",
		note: "OLED dark theme picked",
		setup: (f) => {
			f.settings.theme = "oled_dark";
		},
		steps: [...query(BUDGET), results],
	},
	{
		screen: "main",
		state: "theme-terminal",
		note: "Terminal theme picked",
		setup: (f) => {
			f.settings.theme = "terminal";
		},
		steps: [...query(BUDGET), results],
	},
	{
		screen: "main",
		state: "loading",
		note: "Backend has not answered yet",
		setup: (f) => {
			f.hang = "all";
		},
	},
	{
		screen: "main",
		state: "backend-error",
		note: "Every command fails",
		setup: (f) => {
			f.fail["*"] = "internal";
		},
	},

	// Settings window: one state per tab, then the states each tab holds
	pane("general", "General: software update, data"),
	pane("general", "Update check: 0.2.0 available", {
		state: "general-update-available",
		setup: airGapOff,
		steps: [
			{ click: "#pane-general .form-group:nth-child(2) .btn" },
			{ wait: "#pane-general .btn-primary" },
		],
	}),
	pane("general", "Update check failed", {
		state: "general-update-error",
		setup: (f) => {
			airGapOff(f);
			f.fail.check_for_update = "update_failed";
		},
		steps: [{ click: "#pane-general .form-group:nth-child(2) .btn" }],
	}),
	pane("general", "Delete all indexes: destructive alert", {
		state: "general-delete-confirm",
		steps: [
			{ click: "#pane-general .btn-destructive" },
			{ wait: "[role=alertdialog]" },
		],
	}),
	pane("general", "Export diagnostics failed", {
		state: "general-export-failed",
		setup: (f) => {
			f.fail.export_diagnostics = "internal";
		},
		steps: [
			{ click: "#pane-general .form-group:nth-child(3) .btn" },
			{ wait: "#pane-general .form-group:nth-child(3) [role=status]" },
		],
	}),
	pane("folders", "Folders & Indexing: active, paused, unavailable folders"),
	pane("folders", "A folder's failed files listed", {
		state: "folders-errors",
		steps: [
			{ click: "#pane-folders button[aria-expanded]" },
			{ wait: "#pane-folders .form-row-note .form-list" },
		],
	}),
	pane("folders", "A folder's files not read, by reason, cloud-only paths shown", {
		state: "folders-skips",
		steps: [
			{ click: "#pane-folders button[aria-haspopup=dialog]" },
			{ wait: ".sheet .skips-group" },
			{ click: ".sheet .skips-group button[aria-expanded]" },
			{ wait: ".sheet .skips-list" },
		],
	}),
	pane("folders", "Remove folder: destructive alert", {
		state: "folders-remove-confirm",
		steps: [
			{ click: "#pane-folders .form-row-control > .btn:last-child" },
			{ wait: "[role=alertdialog]" },
		],
	}),
	pane("folders", "Added a very broad folder: warning", {
		state: "folders-broad-path",
		setup: broadPath,
		steps: [{ click: SETTINGS_ADD }, { wait: "#pane-folders .banner-info" }],
	}),
	pane("folders", "Adding an overlapping folder fails", {
		state: "folders-add-error",
		setup: (f) => {
			f.fail.add_watched_folder = "folder_overlap";
		},
		steps: [{ click: SETTINGS_ADD }, { wait: "#pane-folders [role=alert]" }],
	}),
	pane("folders", "Schedule with allowed hours", {
		state: "folders-schedule",
		setup: (f) => {
			f.schedule.settings = {
				mode: "auto",
				allowedHours: { startMinute: 22 * 60, endMinute: 7 * 60 },
				lowPower: "one_worker",
			};
			f.schedule.current = {
				state: "low_power",
				reason: "outside_hours",
				plan: { parseWorkers: 1, embedding: false },
			};
		},
		steps: [{ scroll: "#schedule-status" }],
	}),
	pane("folders", "No folders yet", {
		state: "folders-first-run",
		setup: firstRun,
	}),
	pane("models", "Models: one installed, one not"),
	pane("models", "First run: no embedding model", {
		state: "models-first-run",
		setup: firstRun,
	}),
	pane("models", "A model download at 40%", {
		state: "models-downloading",
		setup: (f) => {
			airGapOff(f);
			const m = f.models[1];
			if (m) m.downloading = true;
			f.events.push({
				event: "models://progress",
				payload: {
					id: "bge-small-en-v1.5",
					done: 53_671_377,
					total: 134_178_443,
				},
			});
		},
	}),
	pane("models", "Imported a file that fails its integrity check", {
		state: "models-hash-mismatch",
		setup: (f) => {
			firstRun(f);
			f.fail.import_model_file = "hash_mismatch";
		},
		steps: [
			{
				click: "#pane-models .form-group:first-child .form-row:last-child .btn",
			},
			{ wait: "#pane-models [role=alert]" },
			{ scroll: "#pane-models [role=alert]" },
		],
	}),
	pane("privacy", "Privacy: on"),
	pane("privacy", "Search history on", {
		state: "privacy-search-history",
		setup: searchHistory,
	}),
	pane("privacy", "Air-Gap off", {
		state: "privacy-airgap-off",
		setup: airGapOff,
	}),
	pane("shortcuts", "Shortcuts: recorder and the shortcut list"),
	pane("shortcuts", "Another app holds the quick-search shortcut", {
		state: "shortcuts-conflict",
		setup: (f) => {
			f.settings.shortcutRegistered = false;
		},
	}),
	pane("appearance", "Appearance: theme and accent"),
	pane("sponsor", "Sponsor: channels and the thank-you badge switch"),
	pane("sponsor", "A tray sponsor click with Air-Gap on: QR", {
		state: "sponsor-qr",
		setup: (f) => {
			f.events.push({ event: "sponsor://qr", payload: f.sponsorQr });
		},
		steps: [{ wait: "#pane-sponsor figure" }],
	}),
	pane("general", "Help › How to Verify Air-Gap with Air-Gap on: QR sheet", {
		state: "link-qr",
		setup: (f) => {
			f.events.push({ event: "settings://link-qr", payload: f.sponsorQr });
		},
		steps: [{ wait: ".sheet .qr-link" }],
	}),
	pane("about", "About and license"),
	pane("about", "License text expanded", {
		state: "about-license-open",
		steps: [
			{ click: "#pane-about summary" },
			{ wait: ".form-legal:not(:empty)" },
		],
	}),
	pane("general", "Backend has not answered yet", {
		state: "loading",
		setup: (f) => {
			f.hang = "all";
		},
	}),
	pane("folders", "Every command fails", {
		state: "backend-error",
		setup: (f) => {
			f.fail["*"] = "internal";
		},
	}),
	tokens("system", "system", "Follows the system scheme, macOS Blue accent"),
	tokens("system", "brand", "Follows the system scheme, brand indigo"),
	tokens("light", "brand", "Light"),
	tokens("dark", "brand", "Dark"),
	tokens("oled_dark", "brand", "OLED dark"),
	tokens("terminal", "brand", "Terminal"),
	{
		...tokens("system", "brand", ""),
		state: "switched",
		note: "System/brand, then Dark, System accent, and a system change to Pink",
		steps: [
			{ select: "#pick-theme", value: "dark" },
			{ select: "#pick-accent", value: "system" },
			{ select: "#pick-system-accent", value: "pink" },
		],
	},
	{
		...tokens("system", "system", ""),
		state: "increase-contrast",
		note: "prefers-contrast: more",
	},
	{
		screen: "components",
		state: "all",
		note: "Every component × state, light and dark; Smart Folders collapsed",
		steps: [
			{
				click:
					".cp-sidebar .sidebar-section:last-child .sidebar-section-trigger",
			},
			{ wait: ".cp-sidebar [data-state=closed]" },
		],
	},
	overlay(
		"popover",
		"Popover with arrow",
		[{ click: "#ov-popover" }],
		"[role=dialog]",
	),
	overlay(
		"menu",
		"Dropdown menu, opened by keyboard",
		keyOpen("#ov-menu"),
		"[role=menu]",
	),
	overlay(
		"context-menu",
		"Context menu on a right-click",
		[{ context: "#ov-context" }],
		"[role=menu]",
	),
	overlay(
		"select",
		"Pop-up button menu",
		keyOpen("#ov-select"),
		"[role=listbox]",
	),
	overlay(
		"tooltip",
		"Source chip excerpt on focus",
		[{ focus: "#ov-tooltip" }],
		"[role=tooltip]",
	),
	overlay(
		"sheet",
		"Sheet under the toolbar",
		[{ click: "#ov-sheet" }],
		"[role=dialog]",
	),
	overlay(
		"alert",
		"Alert, Return confirms",
		[{ click: "#ov-alert" }],
		"[role=alertdialog]",
	),
	overlay(
		"alert-destructive",
		"Destructive alert, focus starts on Cancel",
		[{ click: "#ov-alert-destructive" }],
		"[role=alertdialog]",
	),
	overlay("toast", "Toast with an action", [{ click: "#ov-toast" }], ".toast"),
];

export const scenario = (screen: string | null, state: string | null) =>
	SCENARIOS.find((s) => s.screen === screen && s.state === state);
