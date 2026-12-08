// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { APP_NAME } from "../brand";
import type { FolderInfo } from "../ipc/FolderInfo";
import type { SkipCount } from "../ipc/SkipCount";
import type { SkipReason } from "../ipc/SkipReason";
import { formatNumber, t } from "../lib/i18n";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { Sheet } from "../ui/Sheet";
import { Switch } from "../ui/Switch";
import { Text } from "../ui/Text";

/** Must match `storage::documents::SKIPPED_LIST_CAP`. */
const LIST_CAP = 1000;

/** A folder's files that were not read, grouped by reason. Paths load per group on request. */
export function FolderSkipsSheet({
	folder,
	onClose,
	onChanged,
}: {
	folder: FolderInfo | undefined;
	onClose(): void;
	/** After the dataset opt-out changes, so the folder list reloads. */
	onChanged(): void;
}) {
	const [skips, setSkips] = useState<SkipCount[] | null>(null);
	const [paths, setPaths] = useState<Partial<Record<SkipReason, string[]>>>({});
	const [failed, setFailed] = useState(false);
	const id = folder?.id;
	// Follows the folder's count, so a rescan that changes it reloads the groups.
	const total = folder?.skipped;

	useEffect(() => {
		if (id === undefined || total === undefined) return;
		setFailed(false);
		invoke<SkipCount[]>("folder_skips", { folderId: id }).then(
			// Cloud-only leads: it is the one a user can act on without changing settings.
			(list) =>
				setSkips(
					list.sort(
						(a, b) =>
							Number(b.reason === "cloud_only") -
							Number(a.reason === "cloud_only"),
					),
				),
			() => setFailed(true),
		);
		setPaths({});
	}, [id, total]);

	const toggle = (reason: SkipReason) => {
		if (paths[reason]) {
			setPaths(({ [reason]: _, ...rest }) => rest);
			return;
		}
		invoke<string[]>("folder_skipped_files", { folderId: id, reason }).then(
			(list) => setPaths((p) => ({ ...p, [reason]: list })),
			() => setFailed(true),
		);
	};

	const setIndexDatasets = (enabled: boolean) =>
		invoke("set_folder_index_datasets", { folderId: id, enabled }).then(
			onChanged,
			() => setFailed(true),
		);

	return (
		<Sheet
			open={folder !== undefined}
			onOpenChange={(open) => open || onClose()}
			title={t("folders.skips.title", { label: folder?.label ?? "" })}
			description={t("folders.skips.description", { app: APP_NAME })}
			footer={
				<Button variant="primary" onClick={onClose}>
					{t("ui.close")}
				</Button>
			}
		>
			{failed && <Banner tone="error">{t("folders.skips.loadFailed")}</Banner>}
			{skips?.map(({ reason, count }) => {
				const list = paths[reason];
				return (
					<section key={reason} className="skips-group">
						<div className="skips-head">
							<Text variant="headline">
								{t(`folders.skip.${reason}`)}{" "}
								<span className="skips-count">{formatNumber(count)}</span>
							</Text>
							<Button
								size="small"
								variant="plain"
								aria-expanded={list !== undefined}
								onClick={() => toggle(reason)}
							>
								{list ? t("folders.skips.hide") : t("folders.skips.show")}
							</Button>
						</div>
						<Text as="p" tone="secondary">
							{t(`folders.skipHelp.${reason}`, { app: APP_NAME })}
						</Text>
						{reason === "machine_named_set" && folder && (
							<Switch
								label={t("folders.skips.indexDatasets")}
								checked={folder.indexDatasets}
								onCheckedChange={(v) => void setIndexDatasets(v)}
							/>
						)}
						{list && (
							<ul className="form-list skips-list">
								{list.map((p) => (
									<li key={p} className="form-mono" data-selectable>
										{p}
									</li>
								))}
								{count > LIST_CAP && (
									<li>
										{t("folders.skips.more", {
											shown: formatNumber(LIST_CAP),
											count: formatNumber(count),
										})}
									</li>
								)}
							</ul>
						)}
					</section>
				);
			})}
			{folder?.indexDatasets &&
				!skips?.some((s) => s.reason === "machine_named_set") && (
					<Switch
						label={t("folders.skips.indexDatasets")}
						checked
						onCheckedChange={(v) => void setIndexDatasets(v)}
					/>
				)}
		</Sheet>
	);
}
