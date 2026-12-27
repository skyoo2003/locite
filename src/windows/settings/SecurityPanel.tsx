// SPDX-License-Identifier: GPL-3.0-or-later
// Settings › Privacy, Models, and General › Software Update. All three read the same
// Air-Gap state, which the settings window owns (`AirGap`), so a toggle in one pane shows in all.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Download, FileInput } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { t } from "../../lib/i18n";
import type { AvailableUpdate } from "../../ipc/AvailableUpdate";
import type { DownloadProgress } from "../../ipc/DownloadProgress";
import type { ImportedFile } from "../../ipc/ImportedFile";
import type { ModelInfo } from "../../ipc/ModelInfo";
import type { ModelKind } from "../../ipc/ModelKind";
import type { Settings } from "../../ipc/Settings";
import {
	formatBytes,
	importText,
	MODEL_PROGRESS_EVENT,
	missingEmbedding,
	modelErrorText,
	percent,
} from "../../lib/models";
import { SettingsGroup, SettingsRow } from "../../ui/SettingsGroup";
import { APP_NAME } from "../../brand";
import { Alert } from "../../ui/Alert";
import { Badge } from "../../ui/Badge";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { ProgressBar } from "../../ui/ProgressBar";
import { Switch } from "../../ui/Switch";
import { updateErrorText } from "./update";

/** The algorithm's name, the same in every language, beside the hash a manual import checks. */
const HASH_NAME = "SHA-256";

/** null until get_settings answers; controls that depend on it stay disabled until then. */
export type AirGap = {
	on: boolean | null;
	set(on: boolean): void;
	error: string | null;
};

function FileList({ model }: { model: ModelInfo }) {
	return (
		<ul className="form-list">
			{model.files.map((f) => (
				<li key={f.name} className="form-mono" data-selectable>
					{f.name} ({formatBytes(f.size)})
					{f.installed ? t("models.file.installed") : ""}
					<br />
					{/* Text, not a link, because the webview must never request a URL itself (rule 2). */}
					{f.url}
					<br />
					{HASH_NAME} {f.sha256}
				</li>
			))}
		</ul>
	);
}

export function AirGapPanel({ airGap }: { airGap: AirGap }) {
	const [toggling, setToggling] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const toggle = async (next: boolean) => {
		setToggling(true);
		setError(null);
		try {
			await invoke("set_air_gap", { enabled: next });
			airGap.set(next);
		} catch {
			setError(t("security.saveFailed"));
		} finally {
			setToggling(false);
		}
	};

	return (
		<SettingsGroup title={t("settings.privacy")}>
			<SettingsRow
				label={t("security.airGapLabel")}
				note={
					<>
						<p>
							{airGap.on === false
								? t("security.airGapOff")
								: t("security.airGapOn")}
						</p>
						<p>{t("privacy.verify")}</p>
					</>
				}
			>
				<Switch
					label={t("security.airGapLabel")}
					className="form-switch-only"
					checked={airGap.on ?? true}
					disabled={airGap.on === null || toggling}
					onCheckedChange={(v) => void toggle(v)}
				/>
			</SettingsRow>
			{(error ?? airGap.error) && (
				<Banner tone="error">{error ?? airGap.error}</Banner>
			)}
			<PiiWarningRow />
			<HistoryRows />
		</SettingsGroup>
	);
}

/** Whether ⌘C previews a copy that holds sensitive details. */
function PiiWarningRow() {
	const [on, setOn] = useState<boolean | null>(null);
	const [error, setError] = useState<string | null>(null);
	useEffect(() => {
		invoke<Settings>("get_settings").then(
			(s) => setOn(s.piiWarning),
			() => {},
		);
	}, []);
	const toggle = async (next: boolean) => {
		setError(null);
		try {
			setOn(
				(await invoke<Settings>("set_pii_warning", { on: next })).piiWarning,
			);
		} catch {
			setError(t("pii.saveFailed"));
		}
	};
	return (
		<>
			<SettingsRow label={t("pii.warningLabel")} note={t("pii.warningNote")}>
				<Switch
					label={t("pii.warningLabel")}
					className="form-switch-only"
					checked={on ?? true}
					disabled={on === null}
					onCheckedChange={(v) => void toggle(v)}
				/>
			</SettingsRow>
			{error && <Banner tone="error">{error}</Banner>}
		</>
	);
}

/** Whether opened documents and the searches they came from are kept, and Clear for both. */
function HistoryRows() {
	const [saved, setSaved] = useState<Settings | null>(null);
	const [status, setStatus] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	useEffect(() => {
		invoke<Settings>("get_settings").then(
			setSaved,
			() => {},
		);
	}, []);
	const toggle = async (
		command: "set_open_history" | "set_query_history",
		on: boolean,
	) => {
		setError(null);
		setStatus(null);
		try {
			setSaved(await invoke<Settings>(command, { on }));
		} catch {
			setError(t("pii.saveFailed"));
		}
	};
	const clear = async () => {
		setError(null);
		setStatus(null);
		try {
			await invoke("clear_history");
			setStatus(t("history.cleared"));
		} catch {
			setError(t("history.clearFailed"));
		}
	};
	return (
		<>
			<SettingsRow label={t("history.label")} note={t("history.note")}>
				<Switch
					label={t("history.label")}
					className="form-switch-only"
					checked={saved?.openHistory ?? true}
					disabled={saved === null}
					onCheckedChange={(v) => void toggle("set_open_history", v)}
				/>
			</SettingsRow>
			<SettingsRow
				label={t("history.queryLabel")}
				note={t("history.queryNote")}
			>
				<Switch
					label={t("history.queryLabel")}
					className="form-switch-only"
					checked={saved?.queryHistory ?? false}
					disabled={saved === null}
					onCheckedChange={(v) => void toggle("set_query_history", v)}
				/>
			</SettingsRow>
			<SettingsRow label={<span role="status">{status}</span>}>
				<Button
					disabled={!saved?.openHistory && !saved?.queryHistory}
					onClick={() => void clear()}
				>
					{t("history.clear")}
				</Button>
			</SettingsRow>
			{error && <Banner tone="error">{error}</Banner>}
		</>
	);
}

/** Settings › Models shows one group per role, in the order search uses them (ADR-079). */
const KINDS: ModelKind[] = ["embedding", "reranker", "llm", "vision"];

export function ModelsPanel({ airGap }: { airGap: AirGap }) {
	const [models, setModels] = useState<ModelInfo[]>([]);
	const [progress, setProgress] = useState<Record<string, DownloadProgress>>(
		{},
	);
	const [notice, setNotice] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	// A pick that relaunches the app waits for a confirmation; `id: null` is the system OCR.
	const [choosing, setChoosing] = useState<{
		kind: ModelKind;
		id: string | null;
	} | null>(null);

	const refresh = useCallback(() => {
		invoke<ModelInfo[]>("list_models").then(setModels, () =>
			setError(t("models.listFailed")),
		);
	}, []);

	useEffect(() => {
		refresh();
		const unlisten = listen<DownloadProgress>(MODEL_PROGRESS_EVENT, (e) =>
			setProgress((p) => ({ ...p, [e.payload.id]: e.payload })),
		);
		return () => {
			void unlisten.then((f) => f());
		};
	}, [refresh]);

	// Rust lifts Air-Gap for this click only; the buttons say so while it is on.
	const download = async (id: string) => {
		setError(null);
		setNotice(null);
		setModels((ms) =>
			ms.map((m) => (m.id === id ? { ...m, downloading: true } : m)),
		);
		try {
			await invoke("download_model", { id });
			setNotice(t("models.installed", { id }));
		} catch (e) {
			setError(modelErrorText(e));
		} finally {
			setProgress(({ [id]: _, ...rest }) => rest);
			refresh();
		}
	};

	const importFile = async () => {
		setError(null);
		setNotice(null);
		try {
			const r = await invoke<ImportedFile[] | null>("import_model_file");
			if (r) setNotice(importText(r, models));
		} catch (e) {
			setError(modelErrorText(e));
		} finally {
			refresh();
		}
	};

	// An embedding or vision model relaunches the app on success, so only a failure comes back.
	// An answer model takes effect from the next question.
	const use = async (kind: ModelKind, id: string | null) => {
		setChoosing(null);
		setError(null);
		try {
			await invoke("set_model", { kind, id });
		} catch (e) {
			setError(modelErrorText(e));
		} finally {
			if (kind === "llm") refresh();
		}
	};

	// Takes effect from the next search; no relaunch. Turning it on loads the model, which takes
	// seconds, so the switch shows the new state at once and stays disabled until the load ends.
	const [reranking, setReranking] = useState(false);
	const rerank = async (model: string, on: boolean) => {
		setError(null);
		setNotice(null);
		setReranking(true);
		setModels((ms) =>
			ms.map((m) =>
				m.kind === "reranker" ? { ...m, active: on && m.id === model } : m,
			),
		);
		try {
			await invoke("set_model", { kind: "reranker", id: on ? model : null });
		} catch (e) {
			setError(modelErrorText(e));
		} finally {
			setReranking(false);
			refresh();
		}
	};

	const firstRun = missingEmbedding(models);

	return (
		<>
			{firstRun && (
				<SettingsGroup title={t("models.firstRun.legend")}>
					<SettingsRow
						label={t("models.firstRun.install", {
							id: firstRun.id,
							size: formatBytes(firstRun.size),
						})}
						note={airGap.on ? t("models.firstRun.airGapNote") : undefined}
					>
						<Button
							variant="primary"
							icon={Download}
							disabled={firstRun.downloading || airGap.on === null}
							onClick={() => void download(firstRun.id)}
						>
							{airGap.on
								? t("models.firstRun.downloadAirGap")
								: t("models.download")}
						</Button>
					</SettingsRow>
					<SettingsRow
						label={t("models.firstRun.offline")}
						note={
							<details>
								<summary>{t("models.manualFiles")}</summary>
								<FileList model={firstRun} />
							</details>
						}
					>
						<Button icon={FileInput} onClick={() => void importFile()}>
							{t("models.importFile")}
						</Button>
					</SettingsRow>
				</SettingsGroup>
			)}
			{KINDS.map((kind, i) => (
				<SettingsGroup
					key={kind}
					title={t(`models.group.${kind}`)}
					description={t(`models.groupNote.${kind}`)}
				>
					{kind === "vision" && (
						<SettingsRow
							label={
								<>
									<strong>{t("models.systemOcr")}</strong>
									<div className="form-row-note">
										{t("models.systemOcrNote")}
									</div>
								</>
							}
						>
							{models.some((m) => m.kind === "vision" && m.active) ? (
								<Button
									size="small"
									onClick={() => setChoosing({ kind: "vision", id: null })}
								>
									{t("models.use")}
								</Button>
							) : (
								<Badge tone="success">{t("models.activeBadge")}</Badge>
							)}
						</SettingsRow>
					)}
					{models
						.filter((m) => m.kind === kind)
						.map((m) => {
							const p = progress[m.id];
							return (
								<SettingsRow
									key={m.id}
									label={
										<>
											<strong>{m.id}</strong>
											<div className="form-row-note">
												{m.license} ·{" "}
												{formatBytes(
													// What is left to fetch: a file another model shares may be here already.
													m.files
														.filter((f) => !f.installed)
														.reduce((n, f) => n + f.size, 0) || m.size,
												)}
											</div>
										</>
									}
									note={
										<>
											{!m.installed &&
												!m.downloading &&
												airGap.on !== false &&
												t("models.airGapOnNote")}
											{!m.installed && (
												<details>
													<summary>{t("models.manualFiles")}</summary>
													<FileList model={m} />
												</details>
											)}
										</>
									}
								>
									{m.kind === "reranker" && m.installed ? (
										<Switch
											label={t("models.rerank")}
											checked={m.active}
											disabled={reranking}
											onCheckedChange={(on) => void rerank(m.id, on)}
										/>
									) : m.active ? (
										<Badge tone="success">{t("models.activeBadge")}</Badge>
									) : m.installed ? (
										<>
											<Badge>{t("models.installedBadge")}</Badge>
											<Button
												size="small"
												onClick={() =>
													m.kind === "embedding" || m.kind === "vision"
														? setChoosing({ kind: m.kind, id: m.id })
														: void use(m.kind, m.id)
												}
											>
												{t("models.use")}
											</Button>
										</>
									) : m.downloading ? (
										<>
											<ProgressBar
												label={t("models.downloading", { id: m.id })}
												value={p ? percent(p.done, p.total) / 100 : undefined}
											/>
											<span>
												{p
													? `${percent(p.done, p.total)}%`
													: t("models.starting")}
											</span>
											<Button
												size="small"
												onClick={() =>
													void invoke("cancel_model_download", { id: m.id })
												}
											>
												{t("action.cancel")}
											</Button>
										</>
									) : (
										<Button
											size="small"
											icon={Download}
											disabled={airGap.on === null}
											onClick={() => void download(m.id)}
										>
											{airGap.on
												? t("models.firstRun.downloadAirGap")
												: t("models.download")}
										</Button>
									)}
								</SettingsRow>
							);
						})}
					{i === KINDS.length - 1 && (
						<SettingsRow>
							<Button icon={FileInput} onClick={() => void importFile()}>
								{t("models.importModelFile")}
							</Button>
						</SettingsRow>
					)}
				</SettingsGroup>
			))}
			{notice && <Banner tone="success">{notice}</Banner>}
			{error && <Banner tone="error">{error}</Banner>}
			<Alert
				open={choosing !== null}
				onOpenChange={(open) => !open && setChoosing(null)}
				title={
					choosing?.kind === "vision"
						? t("models.useVisionTitle", {
								id: choosing.id ?? t("models.systemOcr"),
							})
						: t("models.useTitle", { id: choosing?.id ?? "" })
				}
				message={
					choosing?.kind === "vision"
						? t("models.useVisionBody", { app: APP_NAME })
						: t("models.useBody", { app: APP_NAME })
				}
				confirmLabel={t("models.useConfirm")}
				cancelLabel={t("action.cancel")}
				tone="default"
				onConfirm={() => choosing && void use(choosing.kind, choosing.id)}
			/>
		</>
	);
}

export function UpdatePanel({ airGap }: { airGap: AirGap }) {
	const [updating, setUpdating] = useState(false);
	const [status, setStatus] = useState<string | null>(null);
	const [available, setAvailable] = useState<string | null>(null);

	const check = async () => {
		setUpdating(true);
		setStatus(t("update.checking"));
		setAvailable(null);
		try {
			const u = await invoke<AvailableUpdate | null>("check_for_update");
			setAvailable(u?.version ?? null);
			setStatus(
				u
					? t("update.available", { version: u.version })
					: t("update.upToDate"),
			);
		} catch (e) {
			setStatus(updateErrorText(e));
		} finally {
			setUpdating(false);
		}
	};

	// On success the app relaunches, so only a failure comes back.
	const install = async () => {
		setUpdating(true);
		setStatus(t("update.installing"));
		try {
			await invoke("install_update");
		} catch (e) {
			setAvailable(null);
			setStatus(updateErrorText(e));
		} finally {
			setUpdating(false);
		}
	};

	const unknown = airGap.on === null;
	return (
		<SettingsGroup
			title={t("update.heading")}
			description={t("update.manualNote")}
		>
			<SettingsRow
				label={<span role="status">{status}</span>}
				note={airGap.on ? t("update.airGapOnNote") : undefined}
			>
				<Button disabled={unknown || updating} onClick={() => void check()}>
					{t("update.check")}
				</Button>
				{available && (
					<Button
						variant="primary"
						disabled={unknown || updating}
						onClick={() => void install()}
					>
						{t("update.install")}
					</Button>
				)}
			</SettingsRow>
		</SettingsGroup>
	);
}
