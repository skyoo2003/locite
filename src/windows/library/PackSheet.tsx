// SPDX-License-Identifier: GPL-3.0-or-later
// Export cited excerpts as Markdown (UC-08, ADR-070). The save panel opens in Rust, so this page
// never sees where the file goes.
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { t } from "../../lib/i18n";
import type { AppError } from "../../ipc/AppError";
import type { PackItem } from "../../ipc/PackItem";
import type { PackRequest } from "../../ipc/PackRequest";
import { searchErrorKey } from "../../lib/searchCommands";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { Sheet } from "../../ui/Sheet";
import { Skeleton } from "../../ui/Skeleton";
import { TextField } from "../../ui/TextField";
import { Toast } from "../../ui/Toast";
import { PackItems } from "./PackItems";

/** What to export: chunk ids in citation order, and a title to start from. */
export type PackDraft = { chunkIds: number[]; title: string };

// As commands.rs MAX_PACK_TITLE_CHARS and MAX_PACK_NOTE_CHARS.
const MAX_TITLE = 120;
const MAX_NOTE = 2000;

function errorText(e: unknown): string {
	switch ((e as Partial<AppError>)?.code) {
		case "pack_request_invalid":
			return t("pack.requestInvalid");
		case "source_not_found":
			return t(searchErrorKey(e));
		default:
			return t("pack.failed");
	}
}

/** Open while `draft` is set; `onClose` clears it. */
export function PackSheet({
	draft,
	onClose,
}: {
	draft: PackDraft | null;
	onClose(): void;
}) {
	const [title, setTitle] = useState("");
	const [note, setNote] = useState("");
	const [maskPii, setMaskPii] = useState(true);
	const [fileNames, setFileNames] = useState(false);
	const [items, setItems] = useState<PackItem[] | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const [status, setStatus] = useState<string | null>(null);
	const gen = useRef(0);

	// Each opening starts over with the defaults.
	useEffect(() => {
		if (!draft) return;
		setTitle(draft.title);
		setNote("");
		setMaskPii(true);
		setFileNames(false);
		setError(null);
	}, [draft]);

	// The preview follows the toggles, since they change labels and masking.
	useEffect(() => {
		const id = ++gen.current;
		setItems(null);
		if (!draft) return;
		invoke<PackItem[]>("pack_preview", {
			chunkIds: draft.chunkIds,
			maskPii,
			includeFileNames: fileNames,
		}).then(
			(it) => gen.current === id && setItems(it),
			(e) => gen.current === id && setError(errorText(e)),
		);
	}, [draft, maskPii, fileNames]);

	const save = async () => {
		if (!draft || busy || !items) return;
		const request: PackRequest = {
			chunkIds: draft.chunkIds,
			title: title.trim(),
			note: note.trim(),
			maskPii,
			includeFileNames: fileNames,
		};
		setBusy(true);
		setError(null);
		try {
			const saved = await invoke<boolean>("export_pack_markdown", { request });
			// False: the save panel was cancelled, so the sheet stays as it was.
			if (!saved) return;
			setStatus(t("pack.exported"));
			onClose();
		} catch (e) {
			setError(errorText(e));
		} finally {
			setBusy(false);
		}
	};

	return (
		<>
			<Sheet
				open={draft !== null}
				onOpenChange={(o) => !o && onClose()}
				title={t("pack.title")}
				description={t("pack.description")}
				footer={
					<>
						<Button onClick={onClose}>{t("action.cancel")}</Button>
						<Button
							variant="primary"
							disabled={busy || !items}
							onClick={() => void save()}
						>
							{t("pack.export")}
						</Button>
					</>
				}
			>
				<form
					className="pack-form"
					onSubmit={(e) => {
						e.preventDefault();
						void save();
					}}
				>
					{error && <Banner tone="error">{error}</Banner>}
					<TextField
						label={t("pack.titleLabel")}
						value={title}
						maxLength={MAX_TITLE}
						onChange={(e) => setTitle(e.currentTarget.value)}
					/>
					<div className="field">
						<label htmlFor="pack-note" className="field-label">
							{t("pack.noteLabel")}
						</label>
						<textarea
							id="pack-note"
							className="field-box"
							rows={2}
							value={note}
							maxLength={MAX_NOTE}
							onChange={(e) => setNote(e.currentTarget.value)}
						/>
					</div>
					<div className="pack-options">
						<Checkbox
							label={t("pack.mask")}
							checked={maskPii}
							onCheckedChange={(c) => setMaskPii(c === true)}
						/>
						<Checkbox
							label={t("pack.fileNames")}
							checked={fileNames}
							onCheckedChange={(c) => setFileNames(c === true)}
						/>
					</div>
					<section
						className="pack-preview"
						aria-label={t("pack.preview")}
						aria-busy={!items}
						// biome-ignore lint/a11y/noNoninteractiveTabindex: it scrolls, so the keyboard must reach it
						tabIndex={0}
					>
						{items ? (
							<PackItems
								items={items}
								label={t("pack.items", { count: items.length })}
							/>
						) : (
							!error && <Skeleton lines={3} />
						)}
					</section>
					<Banner tone="warning">{t("pack.markdownWarning")}</Banner>
				</form>
			</Sheet>
			<Toast
				open={status !== null}
				onOpenChange={(o) => !o && setStatus(null)}
				title={status ?? ""}
				closeLabel={t("ui.close")}
			/>
		</>
	);
}
