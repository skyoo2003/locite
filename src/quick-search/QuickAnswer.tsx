// SPDX-License-Identifier: GPL-3.0-or-later
// The Q&A view of quick search: the cited answer above the search results it was built from.
import { Copy } from "lucide-react";
import { t } from "../lib/i18n";
import type { SearchHit } from "../ipc/SearchHit";
import type { AskState } from "../lib/quickSearch";
import { AiLabel } from "../ui/AiLabel";
import { Banner } from "../ui/Banner";
import { Button } from "../ui/Button";
import { NotFoundState } from "../ui/NotFoundState";
import { SourceChip } from "../ui/SourceChip";
import { hitPlace } from "../components/SearchResultCard";

type Props = {
	ask: AskState;
	hits: SearchHit[];
	/** Selects result card `i`. */
	onCite(i: number): void;
	onStop(): void;
	onOpenModels(): void;
	/** Asks the model despite weak evidence. */
	onSummarizeAnyway(): void;
	/** Copies the answer with its citations; set while an answer is shown. */
	onCopy?: () => void;
};

export function QuickAnswer({
	ask,
	hits,
	onCite,
	onStop,
	onOpenModels,
	onSummarizeAnyway,
	onCopy,
}: Props) {
	switch (ask.kind) {
		case "idle":
			return <p className="quick-line">{t("ask.hint")}</p>;
		case "llmMissing":
			return (
				<Banner
					tone="info"
					className="quick-banner"
					action={
						<Button size="small" tabIndex={-1} onClick={onOpenModels}>
							{t("quick.openModels")}
						</Button>
					}
				>
					{t("ask.llmMissing")}
				</Banner>
			);
		case "error":
			return (
				<Banner tone="error" className="quick-banner">
					{t("ask.failed")}
				</Banner>
			);
		case "done":
			if (ask.answer.status === "weak_evidence")
				return (
					<Banner
						tone="warning"
						className="quick-banner"
						action={
							<Button size="small" tabIndex={-1} onClick={onSummarizeAnyway}>
								{t("ask.summarizeAnyway")}
							</Button>
						}
					>
						{t("ask.weak")}
					</Banner>
				);
			if (ask.answer.status !== "ok")
				return (
					<NotFoundState
						className="quick-not-found"
						title={t("answer.notFound")}
						description={
							ask.answer.status === "insufficient_evidence"
								? t("ask.insufficient")
								: undefined
						}
					/>
				);
	}
	const running = ask.kind === "running";
	const sentences = running ? [] : ask.answer.sentences;
	return (
		<section className="quick-answer" aria-busy={running} aria-live="polite">
			<div className="quick-answer-head">
				<AiLabel label={t("answer.aiLabel")} />
				{running && (
					<Button size="small" tabIndex={-1} onClick={onStop}>
						{t("ask.stop")}
					</Button>
				)}
				{!running && onCopy && (
					<Button size="small" icon={Copy} tabIndex={-1} onClick={onCopy}>
						{t("copy.label")}
					</Button>
				)}
			</div>
			<p className="quick-answer-text text-reading">
				{running && t("ask.answering")}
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
									tabIndex={-1}
									index={card + 1}
									label={hit.fileName}
									location={hitPlace(hit)}
									onOpen={() => onCite(card)}
								/>
							) : null;
						})}{" "}
					</span>
				))}
			</p>
		</section>
	);
}
