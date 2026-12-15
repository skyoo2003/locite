// SPDX-License-Identifier: GPL-3.0-or-later
// The Q&A view of quick search, laid out as a chat: a header with the Air-Gap status, the question,
// and the cited answer, above the search results it was built from. The field below is the input.
import { Copy } from "lucide-react";
import type { ReactNode } from "react";
import { APP_NAME } from "../../brand";
import { t } from "../../lib/i18n";
import type { SearchHit } from "../../ipc/SearchHit";
import type { AskState } from "../../lib/quickSearch";
import { AiLabel } from "../../ui/AiLabel";
import { AirGapIndicator } from "../../ui/AirGapIndicator";
import { Avatar } from "../../ui/Avatar";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { ChatBubble, ChatTyping } from "../../ui/ChatBubble";
import { NotFoundState } from "../../ui/NotFoundState";
import { SourceChip } from "../../ui/SourceChip";
import { hitLocation } from "../../components/SearchResultCard";

type Props = {
	ask: AskState;
	/** Says how to ask, before the first question. */
	hint: boolean;
	/** What was asked; shown once an answer is on its way. */
	question: string;
	hits: SearchHit[];
	/** Null until known; the indicator stays hidden rather than guess. */
	airGap: boolean | null;
	onAirGap(): void;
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
	hint,
	question,
	airGap,
	onAirGap,
	...rest
}: Props) {
	return (
		<div className="quick-chat">
			<header className="quick-chat-head">
				<Avatar size="large" />
				<span className="quick-chat-name">{APP_NAME}</span>
				{airGap !== null && (
					<AirGapIndicator
						on={airGap}
						label={t(airGap ? "airgap.on" : "airgap.off")}
						tabIndex={-1}
						onClick={onAirGap}
					/>
				)}
			</header>
			{ask.kind === "idle" ? (
				hint && <p className="quick-line">{t("ask.hint")}</p>
			) : (
				<div className="quick-chat-body">
					<ChatBubble side="question" speaker={t("ask.question")}>
						{question}
					</ChatBubble>
					<Reply ask={ask} {...rest} />
				</div>
			)}
		</div>
	);
}

function Reply({
	ask,
	hits,
	onCite,
	onStop,
	onOpenModels,
	onSummarizeAnyway,
	onCopy,
}: Omit<Props, "hint" | "question" | "airGap" | "onAirGap">): ReactNode {
	switch (ask.kind) {
		case "idle":
			return null;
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
					<ChatBubble side="answer" speaker={t("ask.answer")}>
						<NotFoundState
							className="quick-not-found"
							title={t("answer.notFound")}
							description={
								ask.answer.status === "insufficient_evidence"
									? t("ask.insufficient")
									: undefined
							}
						/>
					</ChatBubble>
				);
	}
	const running = ask.kind === "running";
	const sentences = running ? [] : ask.answer.sentences;
	return (
		<ChatBubble
			side="answer"
			speaker={t("ask.answer")}
			className="quick-answer"
			aria-busy={running}
			aria-live="polite"
		>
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
			{running ? (
				<ChatTyping label={t("ask.answering")} />
			) : (
				<p className="quick-answer-text text-reading">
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
										location={hitLocation(hit)}
										onOpen={() => onCite(card)}
									/>
								) : null;
							})}{" "}
						</span>
					))}
				</p>
			)}
		</ChatBubble>
	);
}
