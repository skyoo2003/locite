// SPDX-License-Identifier: GPL-3.0-or-later
// The read-only pack viewer (UC-08, ADR-050). Rust holds the picked file's ciphertext;
// the decrypted pack lives in this page's state only, never in storage, and Close Pack drops it.
import { invoke } from "@tauri-apps/api/core";
import { Copy, LockKeyhole, PackageOpen, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { APP_NAME, PACK_EXT } from "../brand";
import { PiiPreview } from "../components/PiiPreview";
import { useCopyGuard } from "../lib/copyGuard";
import { locale, t } from "../lib/i18n";
import type { AppError } from "../ipc/AppError";
import type { Pack } from "../ipc/Pack";
import type { PackItem } from "../ipc/PackItem";
import { searchErrorKey } from "../lib/searchCommands";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { EmptyState } from "../ui/EmptyState";
import { Popover } from "../ui/Popover";
import { Text } from "../ui/Text";
import { TextField } from "../ui/TextField";
import { Toast } from "../ui/Toast";
import { PackItems } from "./PackItems";
import { MIN_PASSPHRASE_CHARS } from "./passphrase";

type State =
	| { kind: "closed" }
	/** A file is picked and held in Rust, waiting for its passphrase. */
	| { kind: "locked" }
	| { kind: "open"; pack: Pack };

function errorText(e: unknown): string {
	switch ((e as Partial<AppError>)?.code) {
		case "pack_passphrase_wrong":
			return t("pack.wrong");
		case "pack_passphrase_too_short":
			return t("pack.passphraseTooShort", { count: MIN_PASSPHRASE_CHARS });
		case "pack_corrupt":
			return t("pack.corrupt");
		case "pack_version_unsupported":
			return t("pack.versionUnsupported");
		case "pack_too_large":
			return t("pack.tooLarge");
		default:
			return t("pack.openFailed");
	}
}

const created = (at: string) => {
	const ms = Date.parse(at);
	return Number.isNaN(ms)
		? at
		: new Intl.DateTimeFormat(locale, {
				dateStyle: "medium",
				timeStyle: "short",
			}).format(ms);
};

/** Each change of `openRequest` (File › Open) shows the open panel. */
export function PackPage({ openRequest }: { openRequest: number }) {
	const [state, setState] = useState<State>({ kind: "closed" });
	const [passphrase, setPassphrase] = useState("");
	const [error, setError] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const [status, setStatus] = useState<string | null>(null);
	// Which Copy opened the PII preview: an item's cite_no, or "all".
	const [copying, setCopying] = useState<number | "all" | null>(null);
	const field = useRef<HTMLInputElement>(null);
	const guard = useCopyGuard(
		(s) => {
			setError(null);
			setStatus(s);
		},
		(e) => setError(t(searchErrorKey(e))),
	);

	const open = async () => {
		setBusy(true);
		setError(null);
		try {
			// False: the panel was cancelled, and what was shown stays.
			if (!(await invoke<boolean>("open_locitepack"))) return;
			guard.cancel();
			setPassphrase("");
			setState({ kind: "locked" });
		} catch (e) {
			setError(errorText(e));
		} finally {
			setBusy(false);
		}
	};

	const unlock = async () => {
		setBusy(true);
		setError(null);
		try {
			const pack = await invoke<Pack>("unlock_locitepack", { passphrase });
			setPassphrase("");
			setState({ kind: "open", pack });
		} catch (e) {
			setError(errorText(e));
			// Only a wrong or short passphrase keeps the file in Rust for another try.
			const code = (e as Partial<AppError>)?.code;
			if (code !== "pack_passphrase_wrong" && code !== "pack_passphrase_too_short")
				setState({ kind: "closed" });
			else field.current?.select();
		} finally {
			setBusy(false);
		}
	};

	const close = () => {
		guard.cancel();
		setPassphrase("");
		setError(null);
		setState({ kind: "closed" });
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: runs per request only
	useEffect(() => {
		if (openRequest > 0) void open();
	}, [openRequest]);
	useEffect(() => {
		if (state.kind === "locked") field.current?.focus();
	}, [state.kind]);

	/** Copy, with the PII preview anchored to the button that asked. */
	const copyButton = (
		key: number | "all",
		items: PackItem[],
		label: string,
		text?: string,
	) => (
		<Popover
			open={guard.pending !== null && copying === key}
			onOpenChange={(o) => !o && guard.cancel()}
			className="search-pii"
			align="end"
			trigger={
				<Button
					size={text ? "regular" : "small"}
					variant={text ? "secondary" : "plain"}
					icon={Copy}
					aria-label={text ? undefined : label}
					title={text ? undefined : label}
					onClick={() => {
						if (guard.pending !== null) return;
						setCopying(key);
						void guard.copy({ kind: "pack", items });
					}}
				>
					{text}
				</Button>
			}
		>
			{guard.pending && copying === key && (
				<PiiPreview
					pending={guard.pending}
					onToggle={guard.toggle}
					onCopy={() => void guard.confirm()}
					onCancel={guard.cancel}
				/>
			)}
		</Popover>
	);

	const toast = (
		<Toast
			open={status !== null}
			onOpenChange={(o) => !o && setStatus(null)}
			title={status ?? ""}
			closeLabel={t("ui.close")}
		/>
	);
	const errorBanner = error && <Banner tone="error">{error}</Banner>;

	if (state.kind === "closed")
		return (
			<div className="pack-page">
				{errorBanner}
				<EmptyState
					icon={PackageOpen}
					title={t("pack.open.title")}
					description={t("pack.open.body", { ext: PACK_EXT })}
					action={
						<Button variant="primary" disabled={busy} onClick={() => void open()}>
							{t("pack.open.button", { ext: PACK_EXT })}
						</Button>
					}
				/>
			</div>
		);

	if (state.kind === "locked")
		return (
			<div className="pack-page">
				<EmptyState
					icon={LockKeyhole}
					title={t("pack.unlock.title")}
					action={
						<form
							className="pack-unlock"
							onSubmit={(e) => {
								e.preventDefault();
								void unlock();
							}}
						>
							{errorBanner}
							<TextField
								ref={field}
								type="password"
								label={t("pack.passphrase")}
								autoComplete="off"
								value={passphrase}
								invalid={error !== null}
								onChange={(e) => setPassphrase(e.currentTarget.value)}
							/>
							<div className="pack-unlock-actions">
								<Button onClick={close}>{t("action.cancel")}</Button>
								<Button
									type="submit"
									variant="primary"
									disabled={busy || !passphrase}
								>
									{t("pack.unlock.button")}
								</Button>
							</div>
						</form>
					}
				/>
			</div>
		);

	const { manifest, items } = state.pack;
	return (
		<div className="pack-page">
			<header className="pack-header">
				<Text as="h1" variant="title2">
					{manifest.title.trim() || t("pack.untitled")}
				</Text>
				<Text variant="callout" tone="secondary">
					{t("pack.created", {
						date: created(manifest.created_at),
						app: APP_NAME,
						version: manifest.app_version,
					})}
				</Text>
				{manifest.note.trim() && (
					<p className="pack-note-text" data-selectable>
						{manifest.note}
					</p>
				)}
			</header>
			<Banner tone="info">{t("pack.readOnly")}</Banner>
			{errorBanner}
			<div
				className="compare-actions"
				role="toolbar"
				aria-label={t("pack.actions")}
			>
				{copyButton("all", items, t("pack.copyAll"), t("pack.copyAll"))}
				<Button icon={X} onClick={close}>
					{t("pack.close")}
				</Button>
			</div>
			<PackItems
				items={items}
				label={t("pack.items", { count: items.length })}
				action={(it) =>
					copyButton(
						it.cite_no,
						[it],
						t("pack.copyItem", { n: it.cite_no }),
					)
				}
			/>
			{toast}
		</div>
	);
}
