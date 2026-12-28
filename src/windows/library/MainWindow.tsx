// SPDX-License-Identifier: GPL-3.0-or-later
// The main window: the library. Sidebar (sections, folders, indexing status), toolbar (history,
// search, Air-Gap, add folder), and the current route's page. See docs/design/ia.md.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
	ChevronLeft,
	ChevronRight,
	Columns2,
	Folder,
	FolderX,
	History as HistoryIcon,
	MessageSquareText,
	PauseCircle,
	Plus,
	Search,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { SponsorBanner } from "./SponsorBanner";
import { addError, FOLDERS_EVENT } from "../../lib/folders";
import { t } from "../../lib/i18n";
import type { AddedFolder } from "../../ipc/AddedFolder";
import type { CompareRequest } from "../../ipc/CompareRequest";
import type { FolderInfo } from "../../ipc/FolderInfo";
import type { IndexProgress } from "../../ipc/IndexProgress";
import type { IndexStatus } from "../../ipc/IndexStatus";
import type { MenuAction } from "../../ipc/MenuAction";
import type { MenuContext } from "../../ipc/MenuContext";
import type { Settings } from "../../ipc/Settings";
import type { ViewerRequest } from "../../ipc/ViewerRequest";
import { actOnHit, hitTerms } from "../../lib/searchCommands";
import { formatShortcut } from "../../lib/shortcut";
import { AirGapIndicator } from "../../ui/AirGapIndicator";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { IconButton } from "../../ui/IconButton";
import { SearchField } from "../../ui/SearchField";
import { Sheet } from "../../ui/Sheet";
import { Sidebar, type SidebarItem } from "../../ui/Sidebar";
import { SplitView } from "../../ui/SplitView";
import { Toast, ToastProvider } from "../../ui/Toast";
import { Toolbar } from "../../ui/Toolbar";
import {
	counts,
	firstIndex,
	partialText,
	type Sample,
	type ScanSample,
} from "../../lib/firstIndex";
import { FolderPage } from "./FolderPage";
import {
	current,
	forgetFolder,
	go,
	type History,
	push,
	type Route,
	routeFromKey,
	routeKey,
	section,
	START,
} from "./history";
import { IndexFooter } from "./IndexFooter";
import { AskPage } from "./AskPage";
import { ChangesPage } from "./ChangesPage";
import { ComparePage } from "./ComparePage";
import { type PackDraft, PackSheet } from "./PackSheet";
import { useFavorites } from "./Favorites";
import { SearchPage } from "./SearchPage";
import { ShortcutTable } from "../../components/ShortcutTable";
import { useLibrarySearch } from "./useLibrarySearch";
import { useStoredNumber } from "./useStoredNumber";
import { ViewerPage } from "./viewer/ViewerPage";
import { accelKeys } from "../../ui/KeyboardShortcut";
import { SHORTCUTS } from "../../ui/shortcuts";
import "./library.css";

// Must match `ingest::queue::PROGRESS_EVENT`, `desktop::menu::MENU_EVENT`, `desktop::AIR_GAP_EVENT`.
const PROGRESS_EVENT = "index://progress";
const MENU_EVENT = "menu://action";
const AIR_GAP_EVENT = "settings://air-gap";
// Must match `commands::COMPARE_EVENT`: quick search's marked results or `/compare <question>`.
const COMPARE_EVENT = "compare://request";
// Must match `commands::VIEWER_EVENT`: a result opened in the viewer, from either window.
const VIEWER_EVENT = "viewer://open";

const SECTIONS: SidebarItem[] = [
	{ id: "search", label: t("nav.search"), icon: Search },
	{ id: "ask", label: t("nav.ask"), icon: MessageSquareText },
	{ id: "compare", label: t("nav.compare"), icon: Columns2 },
	{ id: "changes", label: t("nav.changes"), icon: HistoryIcon },
];

const folderItem = (f: FolderInfo): SidebarItem => ({
	id: routeKey({ kind: "folder", id: f.id }),
	label: f.label,
	// Shape, not color, tells the states apart. The folder page says it in words.
	icon: f.status === "unavailable" ? FolderX : f.enabled ? Folder : PauseCircle,
	count: f.documents,
});

export function MainWindow() {
	const [history, setHistory] = useState<History>(START);
	const route = current(history);
	const navigate = useCallback((r: Route) => setHistory((h) => push(h, r)), []);
	// null until the first list arrives, so first run is never shown for a list that failed to load.
	const [folders, setFolders] = useState<FolderInfo[] | null>(null);
	const [status, setStatus] = useState<IndexStatus | null>(null);
	const [settings, setSettings] = useState<Settings | null>(null);
	const [sidebarWidth, setSidebarWidth] = useStoredNumber(
		"sidebar-width:main",
		220,
	);
	const [sidebarVisible, setSidebarVisible] = useState(true);
	const [query, setQuery] = useState("");
	const openMethod = settings?.openMethod ?? "viewer";
	const search = useLibrarySearch(query, openMethod);
	const [shortcutsOpen, setShortcutsOpen] = useState(false);
	const [compareRequest, setCompareRequest] = useState<CompareRequest | null>(
		null,
	);
	// What Compare can export, and the export sheet's draft while it is open.
	const [comparePack, setComparePack] = useState<PackDraft | null>(null);
	const [packDraft, setPackDraft] = useState<PackDraft | null>(null);
	const [notice, setNotice] = useState<{
		tone: "info" | "error";
		text: string;
		/** The folder list did not load: offer to read everything again. */
		retry?: boolean;
	} | null>(null);
	const favorites = useFavorites((text) =>
		setNotice(text === null ? null : { tone: "error", text }),
	);
	// Whether the library was empty when this window first read it. Only then is indexing "first".
	const [firstRun, setFirstRun] = useState<boolean | null>(null);
	const start = useRef<Sample | null>(null);
	const scanStart = useRef<ScanSample | null>(null);
	const [finished, setFinished] = useState<number | null>(null);
	const field = useRef<HTMLInputElement>(null);
	const [askOpened, setAskOpened] = useState(false);
	if (route.kind === "ask" && !askOpened) setAskOpened(true);
	const [compareOpened, setCompareOpened] = useState(false);
	if (route.kind === "compare" && !compareOpened) setCompareOpened(true);

	const loadFolders = useCallback(() => {
		invoke<FolderInfo[]>("list_folders").then(
			(fs) => {
				setFirstRun((v) => v ?? fs.every((f) => f.documents === 0));
				setFolders(fs);
			},
			() =>
				setNotice({
					tone: "error",
					text: t("folders.listFailed"),
					retry: true,
				}),
		);
	}, []);
	const loadSettings = useCallback(() => {
		invoke<Settings>("get_settings").then(setSettings, () => {});
	}, []);

	// Settings is another window, so re-read what it may have changed when this one comes back.
	useEffect(() => {
		loadFolders();
		loadSettings();
		invoke<IndexStatus>("get_index_status").then(setStatus, () => {});
		const onFocus = () => {
			loadFolders();
			loadSettings();
		};
		window.addEventListener("focus", onFocus);
		const progress = listen<IndexProgress>(PROGRESS_EVENT, (e) => {
			setStatus({ indexing: true, progress: e.payload });
			loadFolders();
		});
		const folders = listen(FOLDERS_EVENT, () => loadFolders());
		const airGap = listen<boolean>(AIR_GAP_EVENT, (e) =>
			setSettings((s) => (s ? { ...s, airGap: e.payload } : s)),
		);
		// The navigate action that comes with it opens the page.
		const compare = listen<CompareRequest>(COMPARE_EVENT, (e) =>
			setCompareRequest(e.payload),
		);
		const viewer = listen<ViewerRequest>(VIEWER_EVENT, ({ payload: v }) =>
			navigate({ kind: "viewer", chunkId: v.chunkId, terms: v.terms }),
		);
		return () => {
			void folders.then((f) => f());
			void compare.then((f) => f());
			void viewer.then((f) => f());
			window.removeEventListener("focus", onFocus);
			void progress.then((f) => f());
			void airGap.then((f) => f());
		};
	}, [loadFolders, loadSettings, navigate]);

	// A folder removed in Settings leaves history too.
	useEffect(() => {
		const ids = new Set((folders ?? []).map((f) => f.id));
		setHistory((h) =>
			h.stack.reduce(
				(acc, r) =>
					r.kind === "folder" && !ids.has(r.id) ? forgetFolder(acc, r.id) : acc,
				h,
			),
		);
	}, [folders]);

	const addFolder = useCallback(async () => {
		setNotice(null);
		try {
			const added = await invoke<AddedFolder | null>("add_watched_folder");
			if (!added) return;
			if (added.warning === "broad_path")
				setNotice({ tone: "info", text: t("folders.broadPath") });
			navigate({ kind: "folder", id: added.folder.id });
		} catch (e) {
			setNotice({ tone: "error", text: addError(e) });
		} finally {
			loadFolders();
		}
	}, [loadFolders, navigate]);

	const focusSearch = useCallback(() => {
		field.current?.focus();
		field.current?.select();
	}, []);

	// Actions from the native menu bar reach this window.
	const searchRef = useRef(search);
	searchRef.current = search;
	// What File › Export takes: Compare's result, or the marked search results.
	const exportable =
		route.kind === "compare"
			? comparePack
			: route.kind === "search" && search.markedIds.length > 0
				? { chunkIds: search.markedIds, title: query.trim() }
				: null;
	const exportableRef = useRef(exportable);
	exportableRef.current = exportable;
	useEffect(() => {
		const unlisten = listen<MenuAction>(MENU_EVENT, ({ payload: a }) => {
			switch (a.kind) {
				case "navigate":
					if (a.section !== "folder") navigate({ kind: a.section });
					break;
				case "toggle_sidebar":
					setSidebarVisible((v) => !v);
					break;
				case "find":
					navigate({ kind: "search" });
					focusSearch();
					break;
				case "add_folder":
					void addFolder();
					break;
				case "copy_citation":
				case "copy_masked": {
					const s = searchRef.current;
					if (!s.current) break;
					if (a.kind === "copy_masked") void s.copyMasked(s.current);
					else void s.copy(s.current);
					break;
				}
				case "show_shortcuts":
					setShortcutsOpen(true);
					break;
				case "export_pack":
					if (exportableRef.current) setPackDraft(exportableRef.current);
					break;
			}
		});
		return () => {
			void unlisten.then((f) => f());
		};
	}, [navigate, focusSearch, addFolder]);

	// This window sets which menu bar items are enabled.
	const hasSelectedHit =
		route.kind === "search" && search.current !== undefined;
	const canExportPack = exportable !== null;
	useEffect(() => {
		const context: MenuContext = {
			section: section(route),
			folderId: route.kind === "folder" ? route.id : null,
			hasSelectedHit,
			sidebarVisible,
			canExportPack,
		};
		invoke("set_menu_context", { context }).catch(() => {});
	}, [route, hasSelectedHit, sidebarVisible, canExportPack]);

	// ⌘[ and ⌘] as in Finder; the menu bar has no Go menu.
	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			// ⌘ and the bracket character only, because on German and Nordic layouts [ itself needs ⌥.
			const back = e.metaKey && e.key === accelKeys(SHORTCUTS.back.accel).key;
			if (!back && !(e.metaKey && e.key === accelKeys(SHORTCUTS.forward.accel).key)) return;
			e.preventDefault();
			setHistory((h) => go(h, back ? -1 : 1));
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, []);

	const pending = status ? status.progress.queued + status.progress.running : 0;
	const partial = status ? partialText(status.progress) : null;
	if (status?.indexing && pending > 0 && !start.current)
		start.current = { at: Date.now(), finished: counts(status).finished };
	const pages = status?.progress.ocrPages ?? 0;
	// A pause or a new file starts the pace over.
	if (pending || !pages || status?.progress.paused) scanStart.current = null;
	else scanStart.current ??= { at: Date.now(), pages };
	const first =
		folders?.length && firstRun
			? firstIndex(status, start.current, Date.now(), scanStart.current)
			: null;

	// The first indexing just ended. Say so once, and then the page shows the usual hint.
	const wasFirst = useRef(false);
	useEffect(() => {
		if (wasFirst.current && !first && status?.indexing) {
			setFinished(status.progress.done);
			setFirstRun(false);
		}
		wasFirst.current = first !== null && first.phase !== "model";
	}, [first, status]);
	const folder =
		route.kind === "folder"
			? folders?.find((f) => f.id === route.id)
			: undefined;

	const sidebar = (
		<div className="library-sidebar">
			<Sidebar
				label={t("nav.label")}
				selectedId={routeKey(route)}
				onSelect={(id) => {
					const r = routeFromKey(id);
					if (r) navigate(r);
				}}
				sections={[
					{ id: "library", items: SECTIONS },
					{
						id: "folders",
						title: t("nav.folders"),
						collapsible: true,
						items: (folders ?? []).map(folderItem),
					},
				]}
			/>
			<IndexFooter status={status} noFolders={folders?.length === 0} />
		</div>
	);

	const content = (
		<div className="library-main">
			<header>
				<Toolbar
					label={t("toolbar.label")}
					inset={!sidebarVisible}
					leading={
						<>
							<IconButton
								label={t("toolbar.back")}
								icon={ChevronLeft}
								disabled={history.index === 0}
								onClick={() => setHistory((h) => go(h, -1))}
							/>
							<IconButton
								label={t("toolbar.forward")}
								icon={ChevronRight}
								disabled={history.index === history.stack.length - 1}
								onClick={() => setHistory((h) => go(h, 1))}
							/>
						</>
					}
					center={
						<SearchField
							ref={field}
							className="library-search-field"
							size="large"
							role="combobox"
							aria-label={t("search.label")}
							aria-expanded={search.hits.length > 0 && route.kind === "search"}
							aria-controls="results"
							aria-activedescendant={
								route.kind === "search" && search.current
									? `hit-${search.selected}`
									: undefined
							}
							placeholder={t("search.placeholder")}
							clearLabel={t("ui.clear")}
							value={query}
							onChange={(v) => {
								setQuery(v);
								if (route.kind !== "search") navigate({ kind: "search" });
							}}
							onKeyDown={route.kind === "search" ? search.onKeyDown : undefined}
						/>
					}
					trailing={
						<>
							<AirGapIndicator
								on={settings?.airGap ?? true}
								label={
									settings?.airGap === false ? t("airgap.off") : t("airgap.on")
								}
								onClick={() =>
									void invoke("open_settings", { pane: "privacy" })
								}
							/>
							<IconButton
								label={t("toolbar.addFolder")}
								icon={Plus}
								onClick={() => void addFolder()}
							/>
						</>
					}
				/>
			</header>
			<main className="library-content" data-route={route.kind}>
				<SponsorBanner />
				{notice && (
					<Banner
						tone={notice.tone}
						onDismiss={() => setNotice(null)}
						dismissLabel={t("ui.dismiss")}
						action={
							notice.retry && (
								<Button
									size="small"
									onClick={() => {
										setNotice(null);
										loadFolders();
										loadSettings();
										invoke<IndexStatus>("get_index_status").then(
											setStatus,
											() => {},
										);
									}}
								>
									{t("error.retry")}
								</Button>
							)
						}
					>
						{notice.text}
					</Banner>
				)}
				{route.kind === "search" && (
					<SearchPage
						query={query}
						onQueryChange={(q) => {
							setQuery(q);
							field.current?.focus();
						}}
						search={search}
						favorites={favorites}
						partial={partial}
						onAddFolder={
							folders?.length === 0 ? () => void addFolder() : undefined
						}
						firstIndex={first}
						onExportMarks={() => setPackDraft(exportable)}
					/>
				)}
				{/* Kept mounted once opened, so the conversation survives a visit to a cited source. */}
				{(route.kind === "ask" || askOpened) && (
					<div className="ask-route" hidden={route.kind !== "ask"}>
						<AskPage
							folders={folders ? folders.length : null}
							airGap={settings?.airGap === true}
							partial={partial}
							onAddFolder={() => void addFolder()}
							// Through Rust, which keeps the open history. When it refuses, the viewer says why.
							onCite={(hit) =>
								void actOnHit("open", hit, "viewer").catch(() =>
									navigate({
										kind: "viewer",
										chunkId: hit.chunkId,
										terms: hitTerms(hit),
									}),
								)
							}
						/>
					</div>
				)}
				{/* Kept mounted once opened, so back and forward return to the same run or result. */}
				{(compareOpened || compareRequest) && (
					<div className="compare-route" hidden={route.kind !== "compare"}>
						<ComparePage
							request={compareRequest}
							onPackChange={setComparePack}
							onExportPack={setPackDraft}
							openMethod={openMethod}
							visible={route.kind === "compare"}
						/>
					</div>
				)}
				{route.kind === "changes" && (
					<ChangesPage folders={folders ?? []} openMethod={openMethod} />
				)}
				{route.kind === "viewer" && (
					<ViewerPage
						key={route.chunkId}
						chunkId={route.chunkId}
						terms={route.terms}
						favorites={favorites}
					/>
				)}
				{route.kind === "folder" && (
					<FolderPage
						folder={folder}
						onChanged={loadFolders}
						onSearchIn={(f) => {
							setQuery(`folder:${f.label} `);
							navigate({ kind: "search" });
							focusSearch();
						}}
					/>
				)}
			</main>
		</div>
	);

	return (
		<ToastProvider label={t("ui.notifications")}>
			<div
				className="library"
				data-sidebar={sidebarVisible ? "shown" : "hidden"}
			>
				{sidebarVisible ? (
					<SplitView
						size={sidebarWidth}
						onSizeChange={setSidebarWidth}
						dividerLabel={t("ui.resize")}
						leadingLabel={t("nav.sidebar")}
						leading={sidebar}
						trailing={content}
					/>
				) : (
					content
				)}
				<Sheet
					open={shortcutsOpen}
					onOpenChange={setShortcutsOpen}
					title={t("shortcuts.title")}
				>
					<ShortcutTable
						quickSearch={
							settings?.shortcutRegistered
								? formatShortcut(settings.shortcut)
								: null
						}
					/>
				</Sheet>
				<PackSheet draft={packDraft} onClose={() => setPackDraft(null)} />
				<Toast
					open={finished !== null}
					onOpenChange={(open) => !open && setFinished(null)}
					title={t("first.done")}
					description={t("first.doneBody", { count: finished ?? 0 })}
					closeLabel={t("ui.close")}
				/>
			</div>
		</ToastProvider>
	);
}
