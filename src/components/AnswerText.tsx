// SPDX-License-Identifier: GPL-3.0-or-later
// A checked answer's sentences, each followed by a source chip per citation. Quick search and the
// library's Ask page show answers with it.
import type { AnswerSentence } from "../ipc/AnswerSentence";
import type { SearchHit } from "../ipc/SearchHit";
import { SourceChip } from "../ui/SourceChip";
import { hitLocation } from "./SearchResultCard";
import "./AnswerText.css";

type Props = {
	sentences: AnswerSentence[];
	/** The results the answer was built from; chip n is `hits[n - 1]`. */
	hits: SearchHit[];
	/** Opens hit `i` of `hits`. */
	onCite(i: number): void;
	/** -1 where the field keeps focus (quick search). */
	chipTabIndex?: number;
};

export function AnswerText({ sentences, hits, onCite, chipTabIndex }: Props) {
	return (
		<p className="answer-text text-reading">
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
								tabIndex={chipTabIndex}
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
