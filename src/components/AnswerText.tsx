// SPDX-License-Identifier: GPL-3.0-or-later
// A checked answer's sentences, each followed by a source chip per citation. Quick search and the
// library's Ask page show answers with it, and the sentences streamed before it is checked.
import type { AnswerSentence } from "../ipc/AnswerSentence";
import type { SearchHit } from "../ipc/SearchHit";
import type { VersionValue } from "../ipc/VersionValue";
import { t } from "../lib/i18n";
import { newerVersion } from "../lib/quickSearch";
import { SourceChip } from "../ui/SourceChip";
import { Text } from "../ui/Text";
import { hitDate, hitLocation } from "./SearchResultCard";
import "./AnswerText.css";

type Props = {
	sentences: AnswerSentence[];
	/** The results the answer was built from; chip n is `hits[n - 1]`. */
	hits: SearchHit[];
	/** Opens hit `i` of `hits`. */
	onCite(i: number): void;
	/** -1 where the field keeps focus (quick search). */
	chipTabIndex?: number;
	/** Streamed before the answer is checked (ADR-086): dimmed, and out of the accessibility tree,
	 * so its chips take no focus. */
	provisional?: boolean;
};

export function AnswerText({ sentences, hits, onCite, chipTabIndex, provisional }: Props) {
	return (
		<p
			className="answer-text text-reading"
			data-provisional={provisional || undefined}
			// Screen readers get only the checked answer. WebKit announces a change inside
			// aria-live="off" for the polite region around it, so the text must not be in the tree.
			aria-hidden={provisional || undefined}
		>
			{sentences.map((s, i) => (
				// The sentences of one answer never change, so the index is stable.
				// biome-ignore lint/suspicious/noArrayIndexKey: see above
				<span key={i}>
					{s.text}{" "}
					{s.citations.map((chunkId) => {
						const card = hits.findIndex((h) => h.chunkId === chunkId);
						const hit = hits[card];
						return hit ? (
							<SourceChip
								key={chunkId}
								tabIndex={provisional ? -1 : chipTabIndex}
								index={card + 1}
								label={hit.fileName}
								location={hitLocation(hit)}
								onOpen={() => onCite(card)}
							/>
						) : null;
					})}{" "}
				</span>
			))}
		</p>
	);
}

/** The sentences that passed the citation check so far, while the rest of the checks run. */
export function ProvisionalAnswer(props: Omit<Props, "provisional">) {
	return (
		<>
			<AnswerText {...props} provisional />
			<Text variant="footnote" tone="secondary" as="p">
				{t("ask.checking")}
			</Text>
		</>
	);
}

/** Names the newer versions among `hits` of the documents an answer cites; nothing when none. */
export function NewerVersionNote({
	sentences,
	hits,
	onCite,
	chipTabIndex,
}: Omit<Props, "provisional">) {
	const cited = new Set(sentences.flatMap((s) => s.citations));
	const newer = new Map<number, SearchHit>();
	for (const hit of hits) {
		const found = cited.has(hit.chunkId) && newerVersion(hits, hit);
		if (found) newer.set(found.docId, found);
	}
	if (newer.size === 0) return null;
	return (
		<Text variant="footnote" tone="secondary" as="p">
			{t("answer.newerVersion")}{" "}
			{[...newer.values()].map((hit) => {
				const card = hits.indexOf(hit);
				return (
					<SourceChip
						key={hit.docId}
						tabIndex={chipTabIndex}
						index={card + 1}
						label={hit.fileName}
						location={hitDate(hit) ?? undefined}
						onOpen={() => onCite(card)}
					/>
				);
			})}
		</Text>
	);
}

/** Names each value of the answer that another version of a cited document states differently. */
export function VersionValuesNote({
	values,
	hits,
	onCite,
	chipTabIndex,
}: { values: VersionValue[] } & Pick<Props, "hits" | "onCite" | "chipTabIndex">) {
	return values.map((v) => {
		const card = hits.findIndex((h) => h.chunkId === v.otherChunkId);
		const hit = hits[card];
		return hit ? (
			<Text
				key={`${v.otherChunkId} ${v.cited} ${v.other}`}
				variant="footnote"
				tone="secondary"
				as="p"
			>
				{t("answer.versionValue", { cited: v.cited, other: v.other })}{" "}
				<SourceChip
					tabIndex={chipTabIndex}
					index={card + 1}
					label={hit.fileName}
					location={hitDate(hit) ?? undefined}
					onOpen={() => onCite(card)}
				/>
			</Text>
		) : null;
	});
}

/** Says that shown sentences went away once checked; nothing when none did. */
export function WithdrawnNote({ count }: { count: number }) {
	if (count === 0) return null;
	return (
		<Text variant="footnote" tone="secondary" as="p">
			{t("answer.withdrawn", { count })}
		</Text>
	);
}
