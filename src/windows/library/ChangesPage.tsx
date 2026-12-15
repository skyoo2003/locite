// SPDX-License-Identifier: GPL-3.0-or-later
// What is new, changed, renamed, or deleted in the indexed folders since a period or a snapshot.
import { invoke } from "@tauri-apps/api/core";
import { History } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { locale, t } from "../../lib/i18n";
import type { AppError } from "../../ipc/AppError";
import type { ChangeKind } from "../../ipc/ChangeKind";
import type { DocChange } from "../../ipc/DocChange";
import type { FolderInfo } from "../../ipc/FolderInfo";
import type { OpenMethod } from "../../ipc/OpenMethod";
import { openMode } from "../../lib/searchCommands";
import type { Snapshot } from "../../ipc/Snapshot";
import { Badge, type BadgeTone } from "../../ui/Badge";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { EmptyState } from "../../ui/EmptyState";
import { List } from "../../ui/List";
import { Select } from "../../ui/Select";
import { Text } from "../../ui/Text";
import { TextField } from "../../ui/TextField";

const DAYS = [7, 30] as const;
const TONE: Record<ChangeKind, BadgeTone> = {
	new: "success",
	changed: "accent",
	renamed: "neutral",
	deleted: "warning",
};

const dateTime = new Intl.DateTimeFormat(locale, {
	dateStyle: "medium",
	timeStyle: "short",
});
const nowSecs = () => Math.floor(Date.now() / 1000);

/** A period is `d<days>` or `s<snapshot id>`. */
export function sinceOf(period: string, snapshots: Snapshot[], now: number): number {
	if (period.startsWith("s"))
		return snapshots.find((s) => `s${s.id}` === period)?.createdAt ?? now;
	return now - Number(period.slice(1)) * 86_400;
}

/** The changed file's name and its folder path, or null for a deleted one. */
function place(c: DocChange, folders: FolderInfo[]) {
	const label = folders.find((f) => f.id === c.folderId)?.label ?? "";
	if (c.relPath === null) return { name: null, where: label };
	const slash = c.relPath.lastIndexOf("/");
	return {
		name: c.relPath.slice(slash + 1),
		where: slash < 0 ? label : `${label}/${c.relPath.slice(0, slash)}`,
	};
}

/** `openMethod`: where a change opens; Settings picks it. */
export function ChangesPage({
	folders,
	openMethod = "viewer",
}: {
	folders: FolderInfo[];
	openMethod?: OpenMethod;
}) {
	const [snapshots, setSnapshots] = useState<Snapshot[]>([]);
	const [period, setPeriod] = useState("d7");
	const [folder, setFolder] = useState("all");
	const [changes, setChanges] = useState<DocChange[] | null>(null);
	const [selected, setSelected] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [naming, setNaming] = useState<string | null>(null);
	const [invalid, setInvalid] = useState(false);

	useEffect(() => {
		invoke<Snapshot[]>("list_snapshots").then(setSnapshots, () =>
			setError(t("changes.failed")),
		);
	}, []);

	const load = useCallback(() => {
		let live = true;
		invoke<DocChange[]>("changes_since", {
			since: sinceOf(period, snapshots, nowSecs()),
			folderId: folder === "all" ? null : Number(folder),
		}).then(
			(c) => {
				if (!live) return;
				setChanges(c);
				setError(null);
			},
			() => live && setError(t("changes.failed")),
		);
		return () => {
			live = false;
		};
	}, [period, folder, snapshots]);
	useEffect(load, [load]);

	const mark = async () => {
		try {
			const s = await invoke<Snapshot>("mark_snapshot", { name: naming ?? "" });
			setSnapshots((all) => [s, ...all.filter((x) => x.id !== s.id)]);
			setPeriod(`s${s.id}`);
			setNaming(null);
		} catch (err) {
			if ((err as AppError).code === "snapshot_name_invalid") setInvalid(true);
			else setError(t("error.generic"));
		}
	};

	const key = (c: DocChange) => `${c.kind}-${c.docId}-${c.at}`;
	const items = changes ?? [];
	const count = (k: ChangeKind) => items.filter((c) => c.kind === k).length;
	const open = (k: string) => {
		const chunkId = items.find((c) => key(c) === k)?.chunkId;
		if (chunkId != null)
			invoke("open_source", {
				chunkId,
				mode: openMode("open", openMethod),
			}).catch(() =>
				setError(t("error.generic")),
			);
	};

	return (
		<div className="changes-page">
			<header className="changes-header">
				<Text as="h1" variant="title2">
					{t("changes.title")}
				</Text>
				<div className="changes-controls">
					<Select
						label={t("changes.since")}
						value={period}
						onValueChange={setPeriod}
						options={[
							...DAYS.map((d) => ({
								value: `d${d}`,
								label: t("changes.days", { count: d }),
							})),
							...snapshots.map((s) => ({
								value: `s${s.id}`,
								label: t("changes.snapshot", {
									name: s.name,
									date: dateTime.format(s.createdAt * 1000),
								}),
							})),
						]}
					/>
					<Select
						label={t("changes.folder")}
						value={folder}
						onValueChange={setFolder}
						options={[
							{ value: "all", label: t("changes.allFolders") },
							...folders.map((f) => ({ value: String(f.id), label: f.label })),
						]}
					/>
					{naming === null && (
						<Button
							onClick={() => {
								setInvalid(false);
								setNaming(dateTime.format(Date.now()));
							}}
						>
							{t("changes.mark")}
						</Button>
					)}
				</div>
				{naming !== null && (
					<form
						className="changes-mark"
						onSubmit={(e) => {
							e.preventDefault();
							void mark();
						}}
					>
						<TextField
							label={t("changes.markName")}
							description={
								invalid
									? t("changes.nameInvalid")
									: t("changes.markNote", { example: "7d" })
							}
							invalid={invalid}
							value={naming}
							maxLength={80}
							autoFocus
							onChange={(e) => {
								setNaming(e.target.value);
								setInvalid(false);
							}}
							onKeyDown={(e) => e.key === "Escape" && setNaming(null)}
						/>
						<Button type="submit" variant="primary" disabled={!naming.trim()}>
							{t("changes.save")}
						</Button>
						<Button variant="plain" onClick={() => setNaming(null)}>
							{t("changes.cancel")}
						</Button>
					</form>
				)}
				{changes && changes.length > 0 && (
					<Text tone="secondary">
						{t("changes.summary", {
							new: count("new"),
							changed: count("changed"),
							renamed: count("renamed"),
							deleted: count("deleted"),
						})}
					</Text>
				)}
			</header>
			{error && <Banner tone="error">{error}</Banner>}
			{changes?.length === 0 && (
				<EmptyState icon={History} title={t("changes.none")} />
			)}
			{items.length > 0 && (
				<List
					className="changes-list"
					label={t("changes.list")}
					items={items}
					itemKey={key}
					itemText={(c) => place(c, folders).name ?? ""}
					selectedKey={selected}
					onSelectedKeyChange={setSelected}
					onOpen={open}
					onDoubleClick={() => selected !== null && open(selected)}
					density="two-line"
				>
					{(c) => {
						const { name, where } = place(c, folders);
						return (
							<div className="changes-row">
								<Badge tone={TONE[c.kind]}>{t(`changes.kind.${c.kind}`)}</Badge>
								<div className="changes-file">
									{name !== null ? (
										<Text variant="headline">{name}</Text>
									) : (
										<Text tone="secondary">{t("changes.deletedFile")}</Text>
									)}
									<Text variant="callout" tone="secondary">
										{where} · {dateTime.format(c.at * 1000)}
									</Text>
								</div>
							</div>
						);
					}}
				</List>
			)}
		</div>
	);
}
