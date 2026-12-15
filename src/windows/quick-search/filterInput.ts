// SPDX-License-Identifier: GPL-3.0-or-later
// The search field as chips plus free text. Rust parses and formats every operator
// (`parse_filter`, `suggest_filters`); this file only finds the token the user is on.
import type { FilterChip } from "../../ipc/FilterChip";
import type { FilterSuggestion } from "../../ipc/FilterSuggestion";
import type { PaletteCommand } from "../../ipc/PaletteCommand";
import type { MessageKey } from "../../lib/i18n";

const QUOTES = /["“”]/gu;

/** What `search` and `ask` receive: each chip's canonical token, then the text. */
export function chipQuery(chips: FilterChip[], text: string): string {
	return [...chips.map((c) => c.text), text.trim()].filter(Boolean).join(" ");
}

/** The `key:value` token `value` just finished with whitespace, outside an open phrase, and the
 * text before it. Whether it is an operator is for `parse_filter` to say. */
export function finishedToken(
	value: string,
): { token: string; before: string } | null {
	const m = /(^|\s)([A-Za-z]+:(?:["“”][^"“”]*["“”]|[^\s"“”]\S*))\s+$/u.exec(
		value,
	);
	if (!m) return null;
	const [, lead = "", token = ""] = m;
	const before = value.slice(0, m.index + lead.length);
	if ((before.match(QUOTES)?.length ?? 0) % 2) return null;
	return { token, before };
}

export type ActiveOperator = { key: string; prefix: string; start: number };

/** The operator the caret is still typing at the end of `value`, for autocomplete. */
export function activeOperator(value: string): ActiveOperator | null {
	const m =
		/(^|\s)(type|ext|folder|after|before):(?:["“”]([^"“”]*)|([^\s"“”]*))$/iu.exec(
			value,
		);
	if (!m) return null;
	const [, lead = "", key = "", quoted, bare = ""] = m;
	return {
		key: key.toLowerCase(),
		prefix: quoted ?? bare,
		start: m.index + lead.length,
	};
}

const MAX_SUGGESTIONS = 6;

/** Suggestions for `op` whose value contains its prefix, ignoring case, minus chips already set. */
export function matchSuggestions(
	all: FilterSuggestion[],
	op: ActiveOperator,
	chips: FilterChip[],
): FilterSuggestion[] {
	const prefix = op.prefix.toLocaleLowerCase();
	return all
		.filter(
			(s) =>
				s.chip.filter.key === op.key &&
				String(s.chip.filter.value).toLocaleLowerCase().includes(prefix) &&
				!chips.some((c) => c.text === s.chip.text),
		)
		.slice(0, MAX_SUGGESTIONS);
}

export const withChip = (chips: FilterChip[], chip: FilterChip) =>
	chips.some((c) => c.text === chip.text) ? chips : [...chips, chip];

export type PaletteItem = {
	id: string;
	label: MessageKey;
	/** Values for `label`'s placeholders. */
	params?: Record<string, string>;
	/** Sent to `run_palette_command`; Q&A mode is the popup's own. */
	command: PaletteCommand | "ask";
};

const compare = (query: string): PaletteCommand => ({
	kind: "compare",
	query,
	filter: "",
	docIds: null,
});

/** The "/" commands matching `filter`. Air-Gap is left out until its state is known.
 * `compare <question>` is the one command that takes text: it runs Compare on the question. */
export function paletteItems(
	airGap: boolean | null,
	filter: string,
	label: (k: MessageKey) => string,
): PaletteItem[] {
	const question = /^compare\s+(\S.*)$/iu.exec(filter.trim())?.[1];
	if (question)
		return [
			{
				id: "compare",
				label: "palette.compareQuestion",
				params: { query: question },
				command: compare(question),
			},
		];
	const items: PaletteItem[] = [
		{
			id: "addFolder",
			label: "palette.addFolder",
			command: { kind: "add_folder" },
		},
		{
			id: "pause",
			label: "palette.pause",
			command: { kind: "pause_indexing" },
		},
		...(airGap === null
			? []
			: [
					{
						id: "airGap",
						label: airGap ? "palette.airGapSettings" : "palette.airGapOn",
						command: { kind: airGap ? "air_gap_settings" : "air_gap_on" },
					} satisfies PaletteItem,
				]),
		{ id: "ask", label: "palette.ask", command: "ask" },
		{ id: "compare", label: "palette.compare", command: compare("") },
	];
	const f = filter.trim().toLocaleLowerCase();
	return items.filter((i) => label(i.label).toLocaleLowerCase().includes(f));
}
