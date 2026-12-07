// SPDX-License-Identifier: GPL-3.0-or-later
// What a copy holds before it reaches the clipboard: the text with each sensitive detail marked,
// one mask toggle per kind found, and Copy (Return) or Cancel (Esc).
import type { KeyboardEvent, ReactNode } from "react";
import { kindsOf, type PendingCopy } from "../lib/copyGuard";
import { t } from "../lib/i18n";
import type { PiiKind } from "../ipc/PiiKind";
import { Button } from "../ui/Button";
import { Checkbox } from "../ui/Checkbox";
import { accelKeys, KeyboardShortcut } from "../ui/KeyboardShortcut";
import { PiiCount } from "../ui/PiiCount";
import { SHORTCUTS } from "../ui/shortcuts";
import "../ui/Trust.css";

type Props = {
	pending: PendingCopy;
	onToggle(kind: PiiKind, on: boolean): void;
	onCopy(): void;
	onCancel(): void;
	/** Quick search keeps focus in its field, so nothing here takes it and the field handles
	 * Return and Esc. */
	inline?: boolean;
};

const kindLabel = (kind: PiiKind, count: number) =>
	t(`pii.kind.${kind}`, { count });

/** "3 sensitive items (2 emails, 1 card number)". */
export function piiSummary(pending: PendingCopy): string {
	const { matches } = pending.preview;
	const kinds = kindsOf(pending.preview).map((k) =>
		kindLabel(k, matches.filter((m) => m.kind === k).length),
	);
	return t("pii.summary", { count: matches.length, kinds: kinds.join(", ") });
}

function marked(pending: PendingCopy): ReactNode[] {
	const { text, matches } = pending.preview;
	const out: ReactNode[] = [];
	let at = 0;
	for (const m of matches) {
		out.push(text.slice(at, m.start));
		out.push(
			<mark
				key={m.start}
				className="pii-mark"
				data-kind={m.kind}
				data-masked={pending.mask.includes(m.kind)}
			>
				{text.slice(m.start, m.end)}
			</mark>,
		);
		at = m.end;
	}
	out.push(text.slice(at));
	return out;
}

export function PiiPreview({
	pending,
	onToggle,
	onCopy,
	onCancel,
	inline,
}: Props) {
	const { matches } = pending.preview;
	const tabIndex = inline ? -1 : undefined;
	const onKeyDown = (e: KeyboardEvent) => {
		if (inline || e.key !== "Enter" || e.metaKey || e.nativeEvent.isComposing)
			return;
		// Return on Cancel or Copy presses that button; a checkbox has no Return of its own.
		const el = e.target as HTMLElement;
		if (el.tagName === "BUTTON" && el.getAttribute("role") !== "checkbox")
			return;
		e.preventDefault();
		onCopy();
	};
	return (
		<section
			className="pii-preview"
			aria-label={t("pii.preview")}
			onKeyDown={onKeyDown}
			// The field keeps focus in quick search; a click must not take it.
			onMouseDown={inline ? (e) => e.preventDefault() : undefined}
		>
			<PiiCount count={matches.length} label={piiSummary(pending)} />
			<p className="pii-preview-text text-reading" data-selectable>
				{marked(pending)}
			</p>
			{/* biome-ignore lint/a11y/useSemanticElements: a few checkboxes, not a form */}
			<div
				className="pii-preview-kinds"
				role="group"
				aria-label={t("pii.mask")}
			>
				<span className="pii-preview-label">{t("pii.mask")}</span>
				{kindsOf(pending.preview).map((k) => (
					<Checkbox
						key={k}
						tabIndex={tabIndex}
						label={kindLabel(k, matches.filter((m) => m.kind === k).length)}
						checked={pending.mask.includes(k)}
						onCheckedChange={(on) => onToggle(k, on === true)}
					/>
				))}
			</div>
			<div className="pii-preview-actions">
				<Button size="small" tabIndex={tabIndex} onClick={onCancel}>
					<KeyboardShortcut keys={accelKeys("Escape")} />
					{t("action.cancel")}
				</Button>
				<Button
					size="small"
					variant="primary"
					tabIndex={tabIndex}
					onClick={onCopy}
				>
					<KeyboardShortcut keys={accelKeys(SHORTCUTS.open.accel)} />
					{t("copy.label")}
				</Button>
			</div>
		</section>
	);
}
