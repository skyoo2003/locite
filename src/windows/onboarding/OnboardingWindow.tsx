// SPDX-License-Identifier: GPL-3.0-or-later
// First-run window: Welcome, Add a Folder, Get the Search Model, Try It. Each step can be skipped,
// and each move saves the step in Rust. Finishing or closing the window shows the library.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Download, FileInput, FolderPlus, ShieldCheck } from "lucide-react";
import {
	type KeyboardEvent,
	useCallback,
	useEffect,
	useMemo,
	useState,
} from "react";
import { APP_NAME } from "../../brand";
import { progressText } from "../../components/FolderAndSchedulePanel";
import { type Qr, QrLink } from "../../components/QrLink";
import { SearchResultCard } from "../../components/SearchResultCard";
import { addError } from "../../lib/folders";
import { t } from "../../lib/i18n";
import type { AddedFolder } from "../../ipc/AddedFolder";
import type { AppError } from "../../ipc/AppError";
import type { DownloadProgress } from "../../ipc/DownloadProgress";
import type { FolderDrop } from "../../ipc/FolderDrop";
import type { ImportedFile } from "../../ipc/ImportedFile";
import type { IndexProgress } from "../../ipc/IndexProgress";
import type { IndexStatus } from "../../ipc/IndexStatus";
import type { ModelInfo } from "../../ipc/ModelInfo";
import type { OnboardingStep } from "../../ipc/OnboardingStep";
import type { SearchResults } from "../../ipc/SearchResults";
import type { Settings } from "../../ipc/Settings";
import type { SponsorLink } from "../../ipc/SponsorLink";
import { counts } from "../../lib/firstIndex";
import {
	formatBytes,
	importText,
	MODEL_PROGRESS_EVENT,
	modelErrorText,
	percent,
} from "../../lib/models";
import { createSearcher, type SearchUpdate } from "../../lib/search";
import { formatShortcut, shortcutFromKey } from "../../lib/shortcut";
import { Alert } from "../../ui/Alert";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { ProgressBar } from "../../ui/ProgressBar";
import { SearchField } from "../../ui/SearchField";
import { Text } from "../../ui/Text";
import { filesText, next, previous, STEPS, type Step, startAt } from "./steps";
import "./onboarding.css";

// Must match `commands::FOLDER_DROP_EVENT`, `ingest::queue::PROGRESS_EVENT`, `desktop::AIR_GAP_EVENT`.
const FOLDER_DROP_EVENT = "onboarding://folder";
const PROGRESS_EVENT = "index://progress";
const AIR_GAP_EVENT = "settings://air-gap";
const SHOWN_HITS = 5;

export function OnboardingWindow() {
	const [step, setStep] = useState<Step | null>(null);
	const [settings, setSettings] = useState<Settings | null>(null);

	useEffect(() => {
		invoke<Settings>("get_settings").then(
			(s) => {
				setSettings(s);
				setStep(startAt(s.onboarding));
			},
			() => setStep("welcome"),
		);
		const airGap = listen<boolean>(AIR_GAP_EVENT, (e) =>
			setSettings((s) => (s ? { ...s, airGap: e.payload } : s)),
		);
		return () => {
			void airGap.then((f) => f());
		};
	}, []);

	if (!step) return <div className="onb" />;
	const go = (to: OnboardingStep) => {
		invoke("set_onboarding", { step: to }).catch(() => {});
		if (to !== "done") setStep(to);
	};
	const n = STEPS.indexOf(step) + 1;
	const last = step === "try";

	return (
		<div className="onb">
			<header className="onb-chrome" data-tauri-drag-region>
				<ol
					className="onb-dots"
					aria-label={t("onb.progress", { n, total: STEPS.length })}
				>
					{STEPS.map((s, i) => (
						<li
							key={s}
							data-state={i + 1 < n ? "done" : i + 1 === n ? "current" : "todo"}
						/>
					))}
				</ol>
				<Text variant="footnote" tone="secondary" aria-hidden>
					{t("onb.progress", { n, total: STEPS.length })}
				</Text>
			</header>
			<main className="onb-body" aria-label={t("onb.label")}>
				{step === "welcome" && <Welcome />}
				{step === "folder" && <AddFolder />}
				{step === "model" && <GetModel airGap={settings?.airGap ?? null} />}
				{step === "try" && (
					<TryIt settings={settings} onSettings={setSettings} />
				)}
			</main>
			<footer className="onb-footer">
				{step !== "welcome" && (
					<Button variant="plain" onClick={() => go(previous(step))}>
						{t("onb.back")}
					</Button>
				)}
				<span className="onb-spacer" />
				{step !== "welcome" && !last && (
					<Button variant="plain" onClick={() => go(next(step))}>
						{t("onb.skip")}
					</Button>
				)}
				<Button variant="primary" onClick={() => go(next(step))}>
					{last ? t("onb.done") : t("onb.continue")}
				</Button>
			</footer>
		</div>
	);
}

function Title({ children }: { children: string }) {
	return (
		<Text as="h1" variant="title1">
			{children}
		</Text>
	);
}

function Welcome() {
	// With Air-Gap on, Rust opens nothing and hands back the guide's QR code.
	const [guideQr, setGuideQr] = useState<Qr | null>(null);
	return (
		<section className="onb-step">
			<Title>{t("onb.welcome.title")}</Title>
			<Text as="p">{t("onb.welcome.body", { app: APP_NAME })}</Text>
			<div className="onb-card onb-promise">
				<ShieldCheck
					className="onb-promise-icon"
					size={24}
					strokeWidth={1.5}
					aria-hidden
				/>
				<div>
					<Text as="p" variant="headline">
						{t("onb.welcome.promise")}
					</Text>
					<Text as="p" tone="secondary">
						{t("onb.welcome.promiseBody")}
					</Text>
					<Button
						variant="plain"
						size="small"
						className="onb-link"
						onClick={() =>
							void invoke<SponsorLink | null>("open_airgap_guide").then((l) =>
								setGuideQr(l?.kind === "qr" ? l : null),
							)
						}
					>
						{t("onb.welcome.verify")}
					</Button>
					{guideQr && <QrLink qr={guideQr} />}
				</div>
			</div>
		</section>
	);
}

function AddFolder() {
	const [added, setAdded] = useState<AddedFolder[]>([]);
	const [error, setError] = useState<string | null>(null);
	const [hover, setHover] = useState(false);
	const [busy, setBusy] = useState(false);

	useEffect(() => {
		const dropped = listen<FolderDrop>(FOLDER_DROP_EVENT, ({ payload: d }) => {
			setHover(false);
			if (d.kind === "added") {
				setError(null);
				setAdded((a) => [...a, d.added]);
			} else setError(addError(d.error));
		});
		// The page only styles the hover. Rust takes the dropped path from the window itself.
		const drag = getCurrentWebview().onDragDropEvent((e) =>
			setHover(e.payload.type === "enter" || e.payload.type === "over"),
		);
		return () => {
			void dropped.then((f) => f());
			void drag.then((f) => f());
		};
	}, []);

	const choose = async () => {
		setBusy(true);
		setError(null);
		try {
			const a = await invoke<AddedFolder | null>("add_watched_folder");
			if (a) setAdded((list) => [...list, a]);
		} catch (e) {
			setError(addError(e));
		} finally {
			setBusy(false);
		}
	};

	return (
		<section className="onb-step">
			<Title>{t("onb.folder.title")}</Title>
			<Text as="p">{t("onb.folder.body")}</Text>
			<div className="onb-drop" data-hover={hover || undefined}>
				<FolderPlus
					className="onb-drop-icon"
					size={32}
					strokeWidth={1.5}
					aria-hidden
				/>
				<Text tone="secondary">
					{hover ? t("onb.folder.dropActive") : t("onb.folder.drop")}
				</Text>
				<Button disabled={busy} onClick={() => void choose()}>
					{t("onb.folder.choose")}
				</Button>
			</div>
			{error && <Banner tone="error">{error}</Banner>}
			{added.map((a) => (
				<Banner
					key={a.folder.id}
					tone={a.warning ? "warning" : "success"}
					title={t("onb.folder.added", { label: a.folder.label })}
				>
					{[a.warning && t("folders.broadPath"), filesText(a.files)]
						.filter(Boolean)
						.join(" ")}
				</Banner>
			))}
		</section>
	);
}

function GetModel({ airGap }: { airGap: boolean | null }) {
	const [models, setModels] = useState<ModelInfo[] | null>(null);
	const [progress, setProgress] = useState<DownloadProgress | null>(null);
	const [confirm, setConfirm] = useState(false);
	const [notes, setNotes] = useState<string[]>([]);
	const [error, setError] = useState<string | null>(null);

	const refresh = useCallback(
		() =>
			invoke<ModelInfo[]>("list_models").then(setModels, () =>
				setError(t("models.listFailed")),
			),
		[],
	);
	useEffect(() => {
		void refresh();
		const unlisten = listen<DownloadProgress>(MODEL_PROGRESS_EVENT, (e) =>
			setProgress(e.payload),
		);
		return () => {
			void unlisten.then((f) => f());
		};
	}, [refresh]);

	const embedding = (models ?? []).filter((m) => m.kind === "embedding");
	const model = embedding.find((m) => m.installed) ?? embedding[0];
	if (!models) return <section className="onb-step" />;
	if (!model)
		return (
			<section className="onb-step">
				{error && <Banner tone="error">{error}</Banner>}
			</section>
		);
	const size = formatBytes(model.size);

	const download = async (airGapOffForDownload: boolean) => {
		setError(null);
		setNotes([]);
		setProgress({ id: model.id, done: 0, total: model.size });
		try {
			await invoke("download_model", { id: model.id });
			if (airGapOffForDownload) setNotes([t("onb.model.airGapBack")]);
		} catch (e) {
			setError(
				[
					modelErrorText(e),
					airGapOffForDownload ? t("onb.model.airGapBack") : "",
				]
					.join(" ")
					.trim(),
			);
		} finally {
			setProgress(null);
			void refresh();
		}
	};

	const importFile = async () => {
		setError(null);
		setNotes([]);
		try {
			const r = await invoke<ImportedFile[] | null>("import_model_file");
			if (r) setNotes([t("onb.model.hashOk"), importText(r, models)]);
		} catch (e) {
			setError(modelErrorText(e));
		} finally {
			void refresh();
		}
	};

	return (
		<section className="onb-step">
			<Title>{t("onb.model.title")}</Title>
			<Text as="p">{t("onb.model.body")}</Text>
			<Text as="p" tone="secondary">
				<span className="onb-mono">{model.id}</span> ·{" "}
				{t("onb.model.details", { size, license: model.license })}
			</Text>
			{model.installed ? (
				<Banner tone="success" title={t("onb.model.installed")}>
					{notes.join(" ")}
				</Banner>
			) : progress ? (
				<div className="onb-card">
					<ProgressBar
						label={t("models.downloading", { id: model.id })}
						value={percent(progress.done, progress.total) / 100}
					/>
					<div className="onb-row">
						<Text tone="secondary">
							{percent(progress.done, progress.total)}%
						</Text>
						<Button
							size="small"
							onClick={() =>
								void invoke("cancel_model_download", { id: model.id })
							}
						>
							{t("action.cancel")}
						</Button>
					</div>
				</div>
			) : (
				<div className="onb-options">
					<div className="onb-card">
						<Button
							variant="primary"
							icon={Download}
							disabled={airGap === null}
							onClick={() => (airGap ? setConfirm(true) : void download(false))}
						>
							{t("onb.model.download", { size })}
						</Button>
						<Text as="p" variant="callout" tone="secondary">
							{t("onb.model.downloadNote")}
						</Text>
					</div>
					<div className="onb-card">
						<Button icon={FileInput} onClick={() => void importFile()}>
							{t("onb.model.import")}
						</Button>
						<Text as="p" variant="callout" tone="secondary">
							{t("onb.model.importNote")}
						</Text>
					</div>
				</div>
			)}
			{notes.length > 0 && !model.installed && (
				<Banner tone="success">{notes.join(" ")}</Banner>
			)}
			{error && <Banner tone="error">{error}</Banner>}
			<Alert
				open={confirm}
				onOpenChange={setConfirm}
				title={t("onb.model.confirmTitle")}
				message={t("onb.model.confirmBody")}
				confirmLabel={t("onb.model.confirm")}
				cancelLabel={t("action.cancel")}
				tone="default"
				onConfirm={() => {
					setConfirm(false);
					void download(true);
				}}
			/>
		</section>
	);
}

function TryIt({
	settings,
	onSettings,
}: {
	settings: Settings | null;
	onSettings(s: Settings): void;
}) {
	const [recording, setRecording] = useState(false);
	const [shortcutError, setShortcutError] = useState<string | null>(null);
	const [status, setStatus] = useState<IndexStatus | null>(null);
	const [query, setQuery] = useState("");
	const [update, setUpdate] = useState<SearchUpdate<SearchResults>>({
		kind: "idle",
	});
	const [selected, setSelected] = useState(0);
	const searcher = useMemo(
		() =>
			createSearcher(
				(q) => invoke<SearchResults>("search", { query: q }),
				setUpdate,
			),
		[],
	);

	useEffect(() => {
		invoke<IndexStatus>("get_index_status").then(setStatus, () => {});
		const unlisten = listen<IndexProgress>(PROGRESS_EVENT, (e) =>
			setStatus({ indexing: true, progress: e.payload }),
		);
		return () => {
			searcher.cancel();
			void unlisten.then((f) => f());
		};
	}, [searcher]);

	const record = async (e: KeyboardEvent<HTMLButtonElement>) => {
		if (!recording || e.key === "Tab") return;
		e.preventDefault();
		if (e.key === "Escape") return setRecording(false);
		const shortcut = shortcutFromKey(e.nativeEvent);
		if (!shortcut) return;
		setRecording(false);
		try {
			onSettings(await invoke<Settings>("set_shortcut", { shortcut }));
			setShortcutError(null);
		} catch (err) {
			const keys = formatShortcut(shortcut);
			setShortcutError(
				(err as Partial<AppError>)?.code === "shortcut_unavailable"
					? t("shortcut.inUse", { keys })
					: t("shortcut.invalid", { keys }),
			);
		}
	};

	const missing =
		update.kind === "error"
			? (update.error as Partial<AppError>)?.code === "model_missing"
			: update.kind === "done" && update.result.keywordOnly;
	const hits =
		update.kind === "done" ? update.result.hits.slice(0, SHOWN_HITS) : [];
	const progress = status?.indexing ? counts(status) : null;
	const registered = settings?.shortcutRegistered;

	return (
		<section className="onb-step">
			<Title>{t("onb.try.title")}</Title>
			<div className="onb-row">
				<Text>{t("onb.try.shortcut")}</Text>
				<kbd className="onb-keys">
					{recording
						? t("shortcut.recording")
						: registered && settings
							? formatShortcut(settings.shortcut)
							: t("onb.try.noShortcut")}
				</kbd>
				<Button
					size="small"
					onClick={() => setRecording(true)}
					onKeyDown={(e) => void record(e)}
					onBlur={() => setRecording(false)}
				>
					{t("onb.try.change")}
				</Button>
			</div>
			{shortcutError && <Banner tone="error">{shortcutError}</Banner>}
			<SearchField
				size="large"
				value={query}
				onChange={(q) => {
					setQuery(q);
					setSelected(0);
					searcher.set(q);
				}}
				placeholder={t("onb.try.placeholder")}
				clearLabel={t("ui.clear")}
				aria-label={t("search.label")}
			/>
			{status && !status.indexing ? (
				<Text as="p" tone="secondary">
					{t("onb.try.waiting")}
				</Text>
			) : (
				progress &&
				(progress.finished < progress.total || status?.progress.ocrPages !== 0) && (
					<Text as="p" tone="secondary">
						{progress.finished < progress.total
							? t("onb.try.indexing", {
									done: progress.finished,
									total: progress.total,
								})
							: progressText(true, status?.progress ?? null)}
					</Text>
				)
			)}
			{missing && <Banner tone="info">{t("onb.try.noModel")}</Banner>}
			{update.kind === "error" && !missing && (
				<Banner tone="error">{t("search.failed")}</Banner>
			)}
			{update.kind === "done" && hits.length === 0 && (
				<Text as="p" tone="secondary">
					{t("search.noResults")}
				</Text>
			)}
			{hits.length > 0 && (
				<div
					className="onb-results"
					role="listbox"
					aria-label={t("search.results")}
				>
					{hits.map((hit, i) => (
						<SearchResultCard
							key={hit.chunkId}
							id={`onb-hit-${i}`}
							hit={hit}
							selected={i === selected}
							onOpen={() => setSelected(i)}
						/>
					))}
				</div>
			)}
		</section>
	);
}
