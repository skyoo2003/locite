// SPDX-License-Identifier: GPL-3.0-or-later
// 30 synthetic documents for the UI harness. Invented text only: no real content, names, or paths.
import type { CompareColumn } from "../../ipc/CompareColumn";
import type { CompareResult } from "../../ipc/CompareResult";
import type { ConflictFlag } from "../../ipc/ConflictFlag";
import type { ConflictSide } from "../../ipc/ConflictSide";
import type { ExpandedContext } from "../../ipc/ExpandedContext";
import type { FavoriteDoc } from "../../ipc/FavoriteDoc";
import type { QueryFilter } from "../../ipc/QueryFilter";
import type { RecentDoc } from "../../ipc/RecentDoc";
import type { RelatedDoc } from "../../ipc/RelatedDoc";
import type { DocChange } from "../../ipc/DocChange";
import type { SearchHit } from "../../ipc/SearchHit";
import type { SuggestedDoc } from "../../ipc/SuggestedDoc";
import type { SearchResults } from "../../ipc/SearchResults";

type Doc = Omit<SearchHit, "chunkId" | "highlights" | "score" | "matchKind" | "reranked">;

// 2026-01-05 to 2026-11-20, fixed so dates render the same on every run.
const day = (d: number) => Date.UTC(2026, 0, 5) + d * 86_400_000;

// [fileName, relPath dir, folderLabel, page, sectionPath, snippet, day offset]
const ROWS: Array<
	[string, string, string, number | null, string | null, string, number]
> = [
	[
		"2026 budget plan.pdf",
		"Planning",
		"Work",
		4,
		null,
		"The 2026 budget allocates 18% more to field research and freezes travel spending until the second quarter review.",
		10,
	],
	[
		"2026 예산안.pdf",
		"기획",
		"Work",
		2,
		null,
		"2026년 예산은 현장 조사에 18% 더 배정하고, 2분기 검토 전까지 출장비를 동결한다.",
		12,
	],
	[
		"Q3 budget review.docx",
		"Planning",
		"Work",
		null,
		"Summary › Variance",
		"Q3 spending came in 4% under budget, mostly from deferred hardware purchases.",
		270,
	],
	[
		"Vendor contract draft.docx",
		"Legal",
		"Work",
		null,
		"Section 7 › Termination",
		"Either party may end this agreement with 60 days of written notice; the budget for exit costs is capped.",
		140,
	],
	[
		"임대차 계약서.pdf",
		"법무",
		"Work",
		3,
		null,
		"임차인은 계약 종료 30일 전까지 서면으로 갱신 여부를 통보해야 한다.",
		88,
	],
	[
		"Meeting notes 2026-03-14.md",
		"Notes",
		"Work",
		null,
		"Decisions",
		"We agreed to move the launch to May and revisit the budget once the pilot numbers land.",
		68,
	],
	[
		"회의록 2026-04-02.md",
		"노트",
		"Work",
		null,
		"결정 사항",
		"파일럿 결과를 본 뒤 예산을 다시 논의하기로 했다. 출시는 5월로 미룬다.",
		87,
	],
	[
		"Onboarding checklist.txt",
		"HR",
		"Work",
		null,
		null,
		"Day one: laptop setup, security training, and a walkthrough of the expense policy.",
		30,
	],
	[
		"Expense policy.pdf",
		"HR",
		"Work",
		9,
		null,
		"Receipts over 50,000 KRW must be attached within 14 days or the expense is not reimbursed.",
		45,
	],
	[
		"Field survey results.pdf",
		"Studies",
		"Research",
		22,
		null,
		"Respondents in rural areas reported 2.3× longer travel times to the nearest clinic.",
		150,
	],
	[
		"Literature review.docx",
		"Studies",
		"Research",
		null,
		"2 › Prior work",
		"Earlier studies measured access by distance alone and ignored public transport schedules.",
		160,
	],
	[
		"Interview transcript 07.txt",
		"Interviews",
		"Research",
		null,
		null,
		"She said the bus runs twice a day, so a clinic visit takes the whole afternoon.",
		172,
	],
	[
		"인터뷰 녹취 12.txt",
		"인터뷰",
		"Research",
		null,
		null,
		"버스가 하루에 두 번뿐이라 병원에 한 번 가려면 오후를 통째로 비워야 한다고 했다.",
		175,
	],
	[
		"Sampling method.md",
		"Methods",
		"Research",
		null,
		"Stratification",
		"We stratified villages by population and distance, then drew 40 households from each stratum.",
		120,
	],
	[
		"Grant proposal v3.pdf",
		"Grants",
		"Research",
		6,
		null,
		"The requested budget covers two field seasons, translation, and an independent audit.",
		200,
	],
	[
		"연구 계획서.docx",
		"과제",
		"Research",
		null,
		"3 › 연구 방법",
		"층화 표본 추출로 마을 40곳을 고르고, 가구별로 이동 시간을 기록한다.",
		205,
	],
	[
		"Whiteboard photo.png",
		"Scans",
		"Research",
		null,
		null,
		"Phase 1: survey · Phase 2: interviews · Phase 3: report (OCR text from a whiteboard photo)",
		180,
	],
	[
		"Receipt 2026-02-11.jpg",
		"2026",
		"Receipts",
		null,
		null,
		"Stationery store · Total 23,400 KRW · Card ending 0000",
		37,
	],
	[
		"영수증 2026-05-03.jpg",
		"2026",
		"Receipts",
		null,
		null,
		"문구점 · 합계 12,800원 · 카드 결제",
		118,
	],
	[
		"Tax summary 2025.pdf",
		"Tax",
		"Receipts",
		1,
		null,
		"Deductible expenses for 2025 total 1,240,000 KRW across 37 receipts.",
		25,
	],
	[
		"Insurance claim form.pdf",
		"Insurance",
		"Receipts",
		2,
		null,
		"Attach the original receipt and a copy of the diagnosis; claims are reviewed within 10 business days.",
		95,
	],
	[
		"Reading list.md",
		"Personal",
		"Archive",
		null,
		null,
		"Books on urban planning, transit design, and the history of public budgets.",
		5,
	],
	[
		"Old roadmap 2024.docx",
		"Plans",
		"Archive",
		null,
		"Milestones",
		"This roadmap was replaced in 2025; the budget figures here are out of date.",
		0,
	],
	[
		"Scanned letter.pdf",
		"Letters",
		"Archive",
		1,
		null,
		"Thank you for your letter of March 3. We have forwarded your request to the planning office.",
		60,
	],
	[
		"아이디어 메모.txt",
		"메모",
		"Archive",
		null,
		null,
		"검색 결과마다 출처 페이지를 붙이면 회의 자료를 만들 때 훨씬 빠를 것 같다.",
		300,
	],
	[
		"Conference talk outline.md",
		"Talks",
		"Archive",
		null,
		"Part 2",
		"Show the travel-time map first, then explain why distance alone misleads.",
		210,
	],
	[
		"Release notes draft.md",
		"Drafts",
		"Work",
		null,
		"Fixed",
		"Search now finds text in scanned PDFs, and results show the page they came from.",
		310,
	],
	[
		"Project charter.pdf",
		"Planning",
		"Work",
		1,
		null,
		"Scope: a local-first index of team documents. Out of scope: cloud sync and sharing.",
		3,
	],
	[
		"Risk register.docx",
		"Planning",
		"Work",
		null,
		"Open risks",
		"R4: the budget assumes the pilot finishes on time; a two-month slip adds 9% cost.",
		100,
	],
	[
		"Very long file name for a quarterly operating budget reconciliation spreadsheet export.pdf",
		"Finance/Reconciliation/2026/Quarterly exports",
		"Work",
		112,
		null,
		"Reconciled totals match the ledger except for three transfers booked in the following month.",
		280,
	],
	// Older copies of two files above. The library folds them as "other versions".
	[
		"2026 budget plan.pdf",
		"Planning/Drafts",
		"Work",
		3,
		null,
		"Draft: the 2026 budget allocates 15% more to field research; travel spending is still under review.",
		2,
	],
	[
		"2026 예산안.pdf",
		"기획/초안",
		"Work",
		2,
		null,
		"초안: 2026년 예산은 현장 조사에 15% 더 배정하고, 출장비는 아직 검토 중이다.",
		3,
	],
];

export const DOCUMENTS: Doc[] = ROWS.map(
	([fileName, dir, folderLabel, page, sectionPath, snippet, d], i) => ({
		docId: i + 1,
		fileName,
		relPath: `${dir}/${fileName}`,
		folderLabel,
		page,
		sectionPath,
		snippet,
		modified: day(d),
		// Rust groups same-named files with close vectors; here the older copies match by name.
		versionGroup: ROWS.findIndex((r) => r[0] === fileName) + 1,
		referencedBy: null,
	}),
);

const FILTER = /^(type|ext|folder|after|before):(\S+)$/;

/** Every case-insensitive occurrence of each term, as UTF-16 `[start, end)`. */
function highlights(text: string, terms: string[]): Array<[number, number]> {
	const lower = text.toLowerCase();
	const out: Array<[number, number]> = [];
	for (const term of terms) {
		for (
			let at = lower.indexOf(term);
			at !== -1;
			at = lower.indexOf(term, at + term.length)
		) {
			out.push([at, at + term.length]);
		}
	}
	return out;
}

/** A stand-in for the Rust search: keyword match over the fixtures, operators echoed as chips. */
export function searchFixtures(query: string): SearchResults {
	const tokens = query.trim().split(/\s+/).filter(Boolean);
	const filters = tokens.flatMap((t): QueryFilter[] => {
		const m = FILTER.exec(t);
		return m ? [{ key: m[1], value: m[2] } as QueryFilter] : [];
	});
	const terms = tokens
		.filter((t) => !FILTER.test(t))
		.map((t) => t.toLowerCase());
	const hits = DOCUMENTS.flatMap((doc): SearchHit[] => {
		const marks = highlights(doc.snippet, terms);
		if (
			marks.length === 0 &&
			!terms.some((t) => doc.fileName.toLowerCase().includes(t))
		)
			return [];
		return [
			{
				...doc,
				chunkId: doc.docId * 10,
				highlights: marks,
				score: 0,
				matchKind: marks.length ? "both" : "vector",
				reranked: false,
			},
		];
	}).map((h, i, all) => ({ ...h, score: 1 - i / (all.length + 1) }));
	return {
		hits,
		topScore: hits.length ? 0.82 : 0,
		keywordOnly: false,
		scores: hits.map((h) => h.score),
		filters,
	};
}

/** Nearest last: level 1 shows only the last one. */
const NEAR = [
	"An earlier draft named a different owner for the follow-up work.",
	"It then sets out the terms both parties accepted, and the dates each one takes effect.",
	"The section opens with the background for this decision and the figures from the previous period.",
];
const AFTER = [
	"The next paragraph lists the open questions, who owns each one, and when the team will revisit them.",
	"A table of the costs follows on the next page.",
	"The document closes with the signatures and the date of the final review.",
];

/** A stand-in for `expand_context`: the fixture's snippet with `level` invented paragraphs on
 * either side, the third after a page break. */
export function contextFixture(
	chunkId: number,
	level = 1,
): ExpandedContext | null {
	const doc = DOCUMENTS.find((d) => d.docId * 10 === chunkId);
	if (!doc) return null;
	const head = `${NEAR.slice(-level).join(" ")} `;
	const after = AFTER.slice(0, level);
	const tail = after
		.slice(0, 2)
		.map((p) => ` ${p}`)
		.join("");
	const text = `${head}${doc.snippet}${tail}${after[2] ? `\n${after[2]}` : ""}`;
	const at = head.length + doc.snippet.length + tail.length + 1;
	return {
		text,
		hit: [head.length, head.length + doc.snippet.length],
		startPage: doc.page,
		pageBreaks:
			after[2] && doc.page !== null ? [{ at, page: doc.page + 1 }] : [],
		before: level,
		after: level,
	};
}

const dirOf = (d: Doc) => d.relPath.slice(0, d.relPath.lastIndexOf("/"));
const words = (s: string) => new Set(s.toLowerCase().match(/\p{L}{5,}/gu));

/** A stand-in for `related_docs`: the three documents of the same folder label closest to it, the
 * same directory first, then by date. Shared keywords are the long words both snippets hold. */
export function relatedFixture(docId: number): RelatedDoc[] {
	const doc = DOCUMENTS.find((d) => d.docId === docId);
	if (!doc) return [];
	const mine = words(doc.snippet);
	const gap = (d: Doc) => Math.abs((d.modified ?? 0) - (doc.modified ?? 0));
	return DOCUMENTS.filter(
		(d) => d.docId !== docId && d.folderLabel === doc.folderLabel,
	)
		.sort(
			(a, b) =>
				Number(dirOf(b) === dirOf(doc)) - Number(dirOf(a) === dirOf(doc)) ||
				gap(a) - gap(b),
		)
		.slice(0, 3)
		.map((d, i) => ({
			docId: d.docId,
			chunkId: d.docId * 10,
			fileName: d.fileName,
			modified: d.modified,
			score: 0.8 - i / 10,
			sameFolder: dirOf(d) === dirOf(doc),
			sharedTerms: [...words(d.snippet)].filter((w) => mine.has(w)).slice(0, 3),
			referencedBy: null,
		}));
}

/** As `favorites` lists a document. */
export function favoriteFixture(docId: number): FavoriteDoc[] {
	return DOCUMENTS.filter((d) => d.docId === docId).map((d) => ({
		docId,
		chunkId: docId * 10,
		fileName: d.fileName,
		folderLabel: d.folderLabel,
	}));
}

/** The documents opened last, relative to now; the second changed since. */
export function recentFixture(): RecentDoc[] {
	const now = Math.floor(Date.now() / 1000);
	return DOCUMENTS.slice(0, 5).map((d, i) => ({
		docId: d.docId,
		chunkId: d.docId * 10,
		fileName: d.fileName,
		folderLabel: d.folderLabel,
		openedAt: now - (i * 20 + 1) * 3600,
		changedSince: i === 1,
	}));
}

/** Documents similar to `seedId`, as `suggested_docs` lists them. */
export function suggestedFixture(
	seedId: number,
	seedIsFavorite: boolean,
	docs: [docId: number, sharedTerms: string[]][],
): SuggestedDoc[] {
	const seed = DOCUMENTS.find((d) => d.docId === seedId);
	return docs.flatMap(([docId, sharedTerms], i) =>
		DOCUMENTS.filter((d) => d.docId === docId).map((d) => ({
			docId,
			chunkId: docId * 10,
			fileName: d.fileName,
			modified: d.modified,
			score: 0.8 - i / 10,
			sameFolder: false,
			sharedTerms,
			referencedBy: null,
			seedName: seed?.fileName ?? "",
			seedIsFavorite,
		})),
	);
}

/** The documents opened from a search before. */
export const openedBeforeFixture = () => recentFixture().slice(0, 3);

/** The change history relative to now, so "Past 7 days" always holds the first four. */
export function changeFixtures(): DocChange[] {
	const now = Math.floor(Date.now() / 1000);
	const at = (hours: number) => now - hours * 3600;
	const doc = (i: number) => DOCUMENTS[i] ?? DOCUMENTS[0];
	const live = (kind: DocChange["kind"], i: number, hours: number): DocChange => ({
		kind,
		docId: doc(i)?.docId ?? 1,
		folderId: 1,
		relPath: doc(i)?.relPath ?? null,
		chunkId: (doc(i)?.docId ?? 1) * 100,
		at: at(hours),
	});
	return [
		live("changed", 0, 2),
		live("new", 1, 26),
		{ kind: "deleted", docId: 90, folderId: 1, relPath: null, chunkId: null, at: at(30) },
		live("renamed", 2, 70),
		live("changed", 3, 24 * 12),
	];
}

// Three synthetic contracts that differ in notice period, and one with no termination clause.
// Kept out of DOCUMENTS so the search screens and folder counts stay as they are.
const CONTRACTS: Array<[string, number | null, string | null, string, number]> = [
	[
		"Alpha supply agreement.pdf",
		7,
		null,
		"Termination: either party may end this agreement with 30 days' written notice period.",
		300,
	],
	[
		"Beta service contract.docx",
		null,
		"12. Term and Termination",
		"Either party may terminate on 60 days' written notice; the notice period starts on receipt.",
		280,
	],
	[
		"Gamma license terms.pdf",
		4,
		null,
		"This license ends after a termination notice period of 90 days, sent by registered mail.",
		250,
	],
	[
		"Delta NDA.pdf",
		2,
		null,
		"Confidential information stays protected for five years after disclosure.",
		200,
	],
];

/** A stand-in for `compare`: `docIds`, or the three contracts when null. A contract whose text
 * shares no word with the query is NotFound, as in `rag::compare` without a reranker. */
export function compareFixture(
	query: string,
	docIds: number[] | null,
): CompareResult {
	const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
	let citation = 1;
	const columns = (docIds ?? [101, 102, 103]).map((docId): CompareColumn => {
		const [fileName = "", page = null, sectionPath = null, snippet = "", d = 0] =
			CONTRACTS[docId - 101] ?? [];
		const doc = { docId, fileName, relPath: `Contracts/${fileName}`, modified: day(d) };
		const marks = highlights(snippet, terms);
		if (marks.length === 0)
			return { doc, hits: [], summary: null, evidence: "none" };
		const hit: SearchHit = {
			...doc,
			chunkId: docId * 10,
			folderLabel: "Work",
			page,
			sectionPath,
			snippet,
			highlights: marks,
			score: 1,
			matchKind: "both",
			reranked: false,
			versionGroup: docId,
			referencedBy: null,
		};
		return {
			doc,
			hits: [{ citation: citation++, hit }],
			summary: {
				text: snippet.split(/[;,]/)[0]?.replace(/^Termination: /, "") ?? "",
				citations: [hit.chunkId],
			},
			evidence: "strong",
		};
	});
	const found = columns.filter((c) => c.evidence !== "none");
	return {
		query,
		columns,
		diffNotes:
			found.length >= 2
				? [
						{
							text: `The notice period differs: ${found
								.map((c) => /(\d+) days/.exec(c.hits[0]?.hit.snippet ?? "")?.[1])
								.join(", ")} days.`,
							citations: found.map((c) => c.doc.docId * 10),
						},
					]
				: [],
		conflicts: dayConflicts(found),
		weakSkipped: false,
	};
}

/** As `synthesizer::conflicts_between` on these contracts: each pair of found columns whose
 * "N days" differ, at most 3, unchecked (no answer model in the harness). */
function dayConflicts(found: CompareColumn[]): ConflictFlag[] {
	const side = (c: CompareColumn): ConflictSide | null => {
		const top = c.hits[0];
		const m = top && /\d+ days/.exec(top.hit.snippet);
		return top && m
			? {
					chunkId: top.hit.chunkId,
					docId: c.doc.docId,
					citation: top.citation,
					excerpt: top.hit.snippet,
					value: [m.index, m.index + m[0].length],
				}
			: null;
	};
	const sides = found.map(side).filter((x): x is ConflictSide => x !== null);
	return sides
		.flatMap((a, i) => sides.slice(i + 1).map((b) => [a, b] as const))
		.filter(([a, b]) => a.excerpt.slice(...a.value) !== b.excerpt.slice(...b.value))
		.slice(0, 3)
		.map(([a, b]) => ({ unit: { duration: "day" }, a, b, aiChecked: false }));
}
