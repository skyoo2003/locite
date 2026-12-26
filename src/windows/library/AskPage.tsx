// SPDX-License-Identifier: GPL-3.0-or-later
// Ask (ADR-076): questions answered from the local documents as a chat, every sentence cited, as
// quick search answers. A follow-up is rewritten with the turns before it into one standalone
// search, shown as "Searched for". The conversation lives in this page's state and in Rust's
// memory only; New Chat, closing the window, and locking the screen drop it.
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { FolderPlus, MessageSquareText } from "lucide-react";
import { useEffect, useEffectEvent, useReducer, useRef } from "react";
import {
	AnswerText,
	NewerVersionNote,
	ProvisionalAnswer,
	VersionValuesNote,
	WithdrawnNote,
} from "../../components/AnswerText";
import { t } from "../../lib/i18n";
import { withdrawnCount } from "../../lib/quickSearch";
import type { Answer } from "../../ipc/Answer";
import type { AnswerResultsEvent } from "../../ipc/AnswerResultsEvent";
import type { AnswerSentence } from "../../ipc/AnswerSentence";
import type { AnswerSentenceEvent } from "../../ipc/AnswerSentenceEvent";
import type { AppError } from "../../ipc/AppError";
import type { SearchHit } from "../../ipc/SearchHit";
import { AiLabel } from "../../ui/AiLabel";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";
import { ChatBubble, ChatTyping } from "../../ui/ChatBubble";
import { ChatInput } from "../../ui/ChatInput";
import { EmptyState } from "../../ui/EmptyState";
import { NotFoundState } from "../../ui/NotFoundState";
import { SearchField } from "../../ui/SearchField";
import { Text } from "../../ui/Text";

// Must match `synthesizer::RESULTS_EVENT`, `synthesizer::SENTENCE_EVENT`,
// `desktop::ASK_ENDED_EVENT`, `conversation::MAX_TURNS`.
const RESULTS_EVENT = "answer://results";
const SENTENCE_EVENT = "answer://sentence";
const ENDED_EVENT = "ask://ended";
export const MAX_TURNS = 10;

/** An answered question: what it searched, the results, and the checked answer. */
type Turn = {
	question: string;
	searched: string | null;
	hits: SearchHit[];
	answer: Answer;
	/** Streamed sentences the checked answer left out. */
	withdrawn: number;
};

/** The question after the last turn, if any. Only answered turns are kept in the session. */
type Request =
	| { kind: "idle" }
	| {
			kind: "running";
			askId: number;
			question: string;
			searched: string | null;
			hits: SearchHit[];
			/** Sentences that passed the citation check so far; the answer replaces them. */
			provisional: AnswerSentence[];
	  }
	/** Weak evidence: not a turn yet; Summarize Anyway asks the same turn again. */
	| { kind: "weak"; question: string; searched: string | null }
	| {
			kind: "failed";
			question: string;
			reason: "llmMissing" | "modelMissing" | "error";
	  }
	/** Rust no longer has the session (idle too long); the next question starts a new one. */
	| { kind: "ended" };

export type AskPageState = {
	sessionId: string;
	/** This page's number for its latest question; replies for older ones are dropped. */
	askId: number;
	turns: Turn[];
	request: Request;
	draft: string;
};

type Action =
	| { type: "draft"; text: string }
	| { type: "send"; askId: number; sessionId: string; question: string }
	| ({ type: "results" } & AnswerResultsEvent)
	| ({ type: "sentence" } & AnswerSentenceEvent)
	| { type: "answered"; askId: number; answer: Answer }
	| { type: "failed"; askId: number; error: unknown }
	| { type: "reset"; sessionId: string };

export const initialAsk = (sessionId: string): AskPageState => ({
	sessionId,
	askId: 0,
	turns: [],
	request: { kind: "idle" },
	draft: "",
});

/** Whether the next question starts a new session: the last one ended or is full. */
export const startsFresh = (s: AskPageState) =>
	s.request.kind === "ended" || s.turns.length >= MAX_TURNS;

export function askReducer(s: AskPageState, a: Action): AskPageState {
	switch (a.type) {
		case "draft":
			return { ...s, draft: a.text };
		case "send":
			return {
				...s,
				askId: a.askId,
				sessionId: a.sessionId,
				turns: a.sessionId === s.sessionId ? s.turns : [],
				draft: "",
				request: {
					kind: "running",
					askId: a.askId,
					question: a.question,
					searched: null,
					hits: [],
					provisional: [],
				},
			};
		case "results":
			if (s.request.kind !== "running" || s.request.askId !== a.askId) return s;
			return {
				...s,
				request: { ...s.request, hits: a.results.hits, searched: a.searched },
			};
		case "sentence":
			if (s.request.kind !== "running" || s.request.askId !== a.askId) return s;
			return {
				...s,
				request: { ...s.request, provisional: [...s.request.provisional, a.sentence] },
			};
		case "answered": {
			const r = s.request;
			if (r.kind !== "running" || r.askId !== a.askId) return s;
			if (a.answer.status === "weak_evidence")
				return {
					...s,
					request: { kind: "weak", question: r.question, searched: r.searched },
				};
			const turn = {
				question: r.question,
				searched: r.searched,
				hits: r.hits,
				answer: a.answer,
				withdrawn: withdrawnCount(r.provisional, a.answer),
			};
			return { ...s, turns: [...s.turns, turn], request: { kind: "idle" } };
		}
		case "failed": {
			const r = s.request;
			if (r.kind !== "running" || r.askId !== a.askId) return s;
			switch ((a.error as Partial<AppError>)?.code) {
				// Stopped here or replaced by another window's question: the question goes back.
				case "answer_cancelled":
					return {
						...s,
						request: { kind: "idle" },
						draft: s.draft || r.question,
					};
				// The question goes back too: Return asks it again in a new chat.
				case "ask_session_ended":
					return {
						...s,
						request: { kind: "ended" },
						draft: s.draft || r.question,
					};
				case "llm_missing":
					return failed(s, r.question, "llmMissing");
				case "model_missing":
					return failed(s, r.question, "modelMissing");
				default:
					return failed(s, r.question, "error");
			}
		}
		case "reset":
			return { ...initialAsk(a.sessionId), askId: s.askId + 1, draft: s.draft };
	}
}

const failed = (
	s: AskPageState,
	question: string,
	reason: Extract<Request, { kind: "failed" }>["reason"],
): AskPageState => ({ ...s, request: { kind: "failed", question, reason } });

type Props = {
	/** Null until the list loads. */
	folders: number | null;
	airGap: boolean;
	/** Files still to index, so an answer may miss what they say. */
	indexing: number;
	onAddFolder(): void;
	/** Opens a cited hit in the viewer. */
	onCite(hit: SearchHit): void;
};

export function AskPage({ folders, airGap, indexing, onAddFolder, onCite }: Props) {
	const [s, dispatch] = useReducer(askReducer, null, () =>
		initialAsk(crypto.randomUUID()),
	);
	const field = useRef<HTMLInputElement>(null);

	const cancelRunning = () => {
		if (s.request.kind === "running")
			void invoke("cancel_ask", { askId: s.request.askId }).catch(() => {});
	};

	const send = (question: string, anyway = false) => {
		if (!question.trim() || s.request.kind === "running") return;
		const fresh = startsFresh(s);
		const sessionId = fresh ? crypto.randomUUID() : s.sessionId;
		if (fresh) endSession(s.sessionId);
		const askId = s.askId + 1;
		const turn = fresh ? 0 : s.turns.length;
		dispatch({ type: "send", askId, sessionId, question });
		invoke<Answer>("ask", {
			askId,
			query: question,
			utcOffsetMinutes: -new Date().getTimezoneOffset(),
			summarizeAnyway: anyway,
			turn: { sessionId, turn },
		}).then(
			(answer) => dispatch({ type: "answered", askId, answer }),
			(error) => dispatch({ type: "failed", askId, error }),
		);
	};

	const newChat = () => {
		cancelRunning();
		endSession(s.sessionId);
		dispatch({ type: "reset", sessionId: crypto.randomUUID() });
		field.current?.focus();
	};

	// Rust dropped this window's sessions (closed, Cmd+Q, screen locked).
	const onEnded = useEffectEvent(() => {
		cancelRunning();
		dispatch({ type: "reset", sessionId: crypto.randomUUID() });
	});
	useEffect(() => {
		// This webview only: quick search numbers its questions from 0 too.
		const webview = getCurrentWebview();
		const results = webview.listen<AnswerResultsEvent>(
			RESULTS_EVENT,
			({ payload }) => dispatch({ type: "results", ...payload }),
		);
		const sentence = webview.listen<AnswerSentenceEvent>(
			SENTENCE_EVENT,
			({ payload }) => dispatch({ type: "sentence", ...payload }),
		);
		const ended = webview.listen(ENDED_EVENT, () => onEnded());
		return () => {
			void results.then((f) => f());
			void sentence.then((f) => f());
			void ended.then((f) => f());
		};
	}, []);

	const r = s.request;
	const empty = s.turns.length === 0 && r.kind === "idle";
	const openModels = () => void invoke("open_settings", { pane: "models" });

	const pending = () => {
		switch (r.kind) {
			case "idle":
				return (
					s.turns.length >= MAX_TURNS && (
						<Banner tone="info">
							{t("ask.endedCap", { count: MAX_TURNS })}
						</Banner>
					)
				);
			case "ended":
				return <Banner tone="info">{t("ask.ended")}</Banner>;
		}
		return (
			<>
				<ChatBubble side="question" speaker={t("ask.question")}>
					{r.question}
				</ChatBubble>
				{r.kind !== "failed" && <Searched query={r.searched} />}
				{r.kind === "running" && (
					<ChatBubble
						side="answer"
						speaker={t("ask.answer")}
						className="ask-answer"
						aria-busy
					>
						<div className="ask-answer-head">
							<AiLabel label={t("answer.aiLabel")} />
							<Button
								size="small"
								onClick={() =>
									void invoke("cancel_ask", { askId: r.askId }).catch(() => {})
								}
							>
								{t("ask.stop")}
							</Button>
						</div>
						{r.provisional.length > 0 ? (
							<ProvisionalAnswer
								sentences={r.provisional}
								hits={r.hits}
								onCite={(i) => {
									const hit = r.hits[i];
									if (hit) onCite(hit);
								}}
							/>
						) : (
							<ChatTyping label={t("ask.answering")} />
						)}
					</ChatBubble>
				)}
				{r.kind === "weak" && (
					<Banner
						tone="warning"
						action={
							<Button size="small" onClick={() => send(r.question, true)}>
								{t("ask.summarizeAnyway")}
							</Button>
						}
					>
						{t("ask.weak")}
					</Banner>
				)}
				{r.kind === "failed" && r.reason === "error" && (
					<Banner tone="error">{t("ask.error")}</Banner>
				)}
				{r.kind === "failed" && r.reason !== "error" && (
					<Banner
						tone="info"
						action={
							<Button size="small" onClick={openModels}>
								{t("quick.openModels")}
							</Button>
						}
					>
						{r.reason === "llmMissing"
							? t(airGap ? "ask.llmMissingAirGap" : "ask.llmMissing")
							: t(airGap ? "quick.modelMissingAirGap" : "search.modelMissing")}
					</Banner>
				)}
			</>
		);
	};

	return (
		<div className="ask-page">
			<header className="ask-head">
				<Text as="h1" variant="title2">
					{t("nav.ask")}
				</Text>
				<Button size="small" disabled={empty} onClick={newChat}>
					{t("ask.newChat")}
				</Button>
			</header>
			{indexing > 0 && (
				<Banner tone="info">{t("search.indexing", { count: indexing })}</Banner>
			)}
			<div className="ask-thread" aria-live="polite">
				{folders === 0 && empty ? (
					<EmptyState
						icon={FolderPlus}
						title={t("ask.noFolders")}
						description={t("search.firstRunNote")}
						action={
							<Button variant="primary" onClick={onAddFolder}>
								{t("toolbar.addFolder")}
							</Button>
						}
					/>
				) : empty ? (
					<EmptyState
						icon={MessageSquareText}
						title={t("ask.emptyTitle")}
						description={t("ask.emptyBody")}
					/>
				) : (
					<>
						{s.turns.map((turn, i) => (
							// Turns are only ever appended, so the index is stable.
							// biome-ignore lint/suspicious/noArrayIndexKey: see above
							<TurnView key={i} turn={turn} onCite={onCite} />
						))}
						{pending()}
					</>
				)}
				{/* A new key on each turn or request change remounts it, which scrolls it into view. */}
				<div
					key={`${s.turns.length}-${r.kind}`}
					ref={(el) => el?.scrollIntoView?.({ block: "end" })}
				/>
			</div>
			<ChatInput
				className="ask-input"
				sendLabel={t("ask.send")}
				onSend={() => send(s.draft)}
				sendDisabled={!s.draft.trim() || r.kind === "running"}
			>
				<SearchField
					ref={field}
					aria-label={t("ask.fieldLabel")}
					placeholder={t("ask.placeholder")}
					clearLabel={t("ui.clear")}
					value={s.draft}
					onChange={(text) => dispatch({ type: "draft", text })}
					onKeyDown={(e) => {
						if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
						e.preventDefault();
						send(s.draft);
					}}
				/>
			</ChatInput>
		</div>
	);
}

function endSession(sessionId: string) {
	void invoke("end_ask_session", { sessionId }).catch(() => {});
}

function Searched({ query }: { query: string | null }) {
	if (query === null) return null;
	return (
		<Text variant="footnote" tone="secondary" as="p">
			{t("ask.searched", { query })}
		</Text>
	);
}

function TurnView({
	turn,
	onCite,
}: {
	turn: Turn;
	onCite(hit: SearchHit): void;
}) {
	const { answer, hits } = turn;
	return (
		<>
			<ChatBubble side="question" speaker={t("ask.question")}>
				{turn.question}
			</ChatBubble>
			<Searched query={turn.searched} />
			{answer.status === "ok" ? (
				<ChatBubble side="answer" speaker={t("ask.answer")} className="ask-answer">
					<div className="ask-answer-head">
						<AiLabel label={t("answer.aiLabel")} />
					</div>
					<AnswerText
						sentences={answer.sentences}
						hits={hits}
						onCite={(i) => {
							const hit = hits[i];
							if (hit) onCite(hit);
						}}
					/>
					<NewerVersionNote
						sentences={answer.sentences}
						hits={hits}
						onCite={(i) => {
							const hit = hits[i];
							if (hit) onCite(hit);
						}}
					/>
					<VersionValuesNote
						values={answer.versionValues}
						hits={hits}
						onCite={(i) => {
							const hit = hits[i];
							if (hit) onCite(hit);
						}}
					/>
					<WithdrawnNote count={turn.withdrawn} />
				</ChatBubble>
			) : (
				<ChatBubble side="answer" speaker={t("ask.answer")}>
					<NotFoundState
						className="ask-not-found"
						title={t("answer.notFound")}
						description={
							answer.status === "insufficient_evidence"
								? t("ask.insufficient")
								: undefined
						}
					/>
					<WithdrawnNote count={turn.withdrawn} />
				</ChatBubble>
			)}
		</>
	);
}
