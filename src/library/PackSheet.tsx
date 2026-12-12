// SPDX-License-Identifier: GPL-3.0-or-later
// Export cited excerpts as an encrypted pack, or as plain Markdown (UC-08, ADR-050). The save
// panel opens in Rust, so this page never sees where the file goes.
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { PACK_EXT } from "../brand";
import { t } from "../lib/i18n";
import type { AppError } from "../ipc/AppError";
import type { PackItem } from "../ipc/PackItem";
import type { PackRequest } from "../ipc/PackRequest";
import { searchErrorKey } from "../lib/searchCommands";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { Checkbox } from "../ui/Checkbox";
import { ProgressBar } from "../ui/ProgressBar";
import { Sheet } from "../ui/Sheet";
import { Skeleton } from "../ui/Skeleton";
import { TextField } from "../ui/TextField";
import { Toast } from "../ui/Toast";
import { PackItems } from "./PackItems";
import { MIN_PASSPHRASE_CHARS, passphraseStrength } from "./passphrase";

/** What to export: chunk ids in citation order, and a title to start from. */
export type PackDraft = { chunkIds: number[]; title: string };

// As commands.rs MAX_PACK_TITLE_CHARS and MAX_PACK_NOTE_CHARS.
const MAX_TITLE = 120;
const MAX_NOTE = 2000;
const STEPS = ["too_short", "fair", "good", "strong"] as const;

function errorText(e: unknown): string {
	switch ((e as Partial<AppError>)?.code) {
		case "pack_passphrase_too_short":
			return t("pack.passphraseTooShort", { count: MIN_PASSPHRASE_CHARS });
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
	const [passphrase, setPassphrase] = useState("");
	const [items, setItems] = useState<PackItem[] | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const [status, setStatus] = useState<string | null>(null);
	const gen = useRef(0);

	// Each opening starts over: the defaults, and no passphrase left from the last one.
	useEffect(() => {
		if (!draft) return;
		setTitle(draft.title);
		setNote("");
		setMaskPii(true);
		setFileNames(false);
		setPassphrase("");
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

	const close = () => {
		setPassphrase("");
		onClose();
	};

	const strength = passphraseStrength(passphrase);
	const ready = strength !== "too_short";

	const save = async (markdown: boolean) => {
		if (!draft || busy) return;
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
			const saved = markdown
				? await invoke<boolean>("export_pack_markdown", { request })
				: await invoke<boolean>("export_locitepack", { request, passphrase });
			// False: the save panel was cancelled, so the sheet stays as it was.
			if (!saved) return;
			setStatus(t(markdown ? "pack.exportedMarkdown" : "pack.exported"));
			close();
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
				onOpenChange={(o) => !o && close()}
				title={t("pack.title", { ext: PACK_EXT })}
				description={t("pack.description")}
				footer={
					<>
						<Button onClick={close}>{t("action.cancel")}</Button>
						<Button
							variant="primary"
							disabled={busy || !ready || !items}
							onClick={() => void save(false)}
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
						if (ready) void save(false);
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
					<TextField
						type="password"
						label={t("pack.passphrase")}
						description={t("pack.passphraseNote", {
							count: MIN_PASSPHRASE_CHARS,
						})}
						autoComplete="new-password"
						value={passphrase}
						onChange={(e) => setPassphrase(e.currentTarget.value)}
					/>
					<div className="pack-strength">
						<ProgressBar
							label={t("pack.strength")}
							value={STEPS.indexOf(strength) / (STEPS.length - 1)}
						/>
						<span className="pack-strength-text" aria-live="polite">
							{t(`pack.strength.${strength}`)}
						</span>
					</div>
					<Banner
						tone="warning"
						action={
							<Button
								size="small"
								disabled={busy || !items}
								onClick={() => void save(true)}
							>
								{t("pack.exportMarkdown")}
							</Button>
						}
					>
						{t("pack.markdownWarning")}
					</Banner>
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
