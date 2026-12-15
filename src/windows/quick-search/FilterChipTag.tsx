// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import { useRef, useState } from "react";
import { t } from "../../lib/i18n";
import type { FilterChip } from "../../ipc/FilterChip";
import "../../ui/Tag.css";

type Props = {
	chip: FilterChip;
	removeLabel: string;
	/** The edited chip, or null when it was removed or emptied. */
	onChange(chip: FilterChip | null): void;
	/** Editing ended either way; the search field takes focus back. */
	onDone(): void;
};

const keyLabel = (chip: FilterChip) => t(`filter.${chip.filter.key}`);
const chipLabel = (chip: FilterChip) =>
	`${keyLabel(chip)}: ${chip.filter.value}`;

/** A filter chip in the search field. A click edits its value, which Rust checks (`parse_filter`). */
export function FilterChipTag({ chip, removeLabel, onChange, onDone }: Props) {
	const [draft, setDraft] = useState<string | null>(null);
	const [invalid, setInvalid] = useState(false);
	/** Set while Enter or Esc ends the edit, so the blur that follows does not commit again. */
	const ending = useRef(false);

	const stop = () => {
		ending.current = true;
		setDraft(null);
		setInvalid(false);
		onDone();
	};
	const commit = async (value: string) => {
		if (!value.trim()) {
			onChange(null);
			return stop();
		}
		// Always quoted, so a value with spaces stays one token; Rust drops the quotes again.
		const next = await invoke<FilterChip | null>("parse_filter", {
			token: `${chip.filter.key}:"${value.trim()}"`,
		}).catch(() => null);
		if (!next) return setInvalid(true);
		onChange(next);
		stop();
	};

	if (draft !== null)
		return (
			<span className="tag filter-chip" data-editing>
				{keyLabel(chip)}:
				<input
					className="filter-chip-input"
					value={draft}
					size={Math.max(draft.length, 4)}
					aria-label={t("filter.edit", { filter: chipLabel(chip) })}
					aria-invalid={invalid || undefined}
					title={invalid ? t("filter.invalid") : undefined}
					// biome-ignore lint/a11y/noAutofocus: the click that opened the editor asked for it
					autoFocus
					onChange={(e) => {
						setDraft(e.target.value);
						setInvalid(false);
					}}
					onKeyDown={(e) => {
						if (e.nativeEvent.isComposing) return;
						e.stopPropagation();
						if (e.key === "Enter") {
							e.preventDefault();
							void commit(draft);
						} else if (e.key === "Escape") {
							e.preventDefault();
							stop();
						}
					}}
					// Leaving keeps a valid edit and drops an invalid one.
					onBlur={() =>
						!ending.current &&
						void invoke<FilterChip | null>("parse_filter", {
							token: `${chip.filter.key}:"${draft.trim()}"`,
						})
							.then((next) => {
								if (next && draft.trim()) onChange(next);
							})
							.catch(() => {})
							.finally(() => {
								setDraft(null);
								setInvalid(false);
							})
					}
				/>
			</span>
		);
	return (
		<span className="tag filter-chip">
			<button
				type="button"
				className="filter-chip-value"
				tabIndex={-1}
				aria-label={t("filter.edit", { filter: chipLabel(chip) })}
				onClick={() => {
					ending.current = false;
					setDraft(String(chip.filter.value));
				}}
			>
				{chipLabel(chip)}
			</button>
			<button
				type="button"
				className="tag-remove"
				tabIndex={-1}
				aria-label={removeLabel}
				onClick={() => {
					onChange(null);
					onDone();
				}}
			>
				<X size={10} strokeWidth={2} aria-hidden />
			</button>
		</span>
	);
}
