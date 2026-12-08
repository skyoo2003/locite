// SPDX-License-Identifier: GPL-3.0-or-later
// The default backend state the harness starts from: a set-up app with three folders, an installed
// model, and Air-Gap on. Scenarios change pieces of it.
import { APP_NAME, SPONSOR_URLS } from "../../brand";
import type { ModelInfo } from "../../ipc/ModelInfo";
import type { Pack } from "../../ipc/Pack";
import type { Fixture } from "../mockIpc";
import {
	DOCUMENTS,
	changeFixtures,
	compareFixture,
	contextFixture,
	relatedFixture,
	searchFixtures,
} from "./documents";

const count = (label: string) =>
	DOCUMENTS.filter((d) => d.folderLabel === label).length;

const file = (
	repo: string,
	name: string,
	size: number,
	installed: boolean,
) => ({
	name,
	url: `https://huggingface.co/${repo}/resolve/0000000/${name}`,
	size,
	sha256: "0".repeat(64),
	installed,
});

export function models(installed: boolean): ModelInfo[] {
	return [
		{
			id: "multilingual-e5-small",
			kind: "embedding",
			license: "MIT",
			redistributable: true,
			size: 487_725_000,
			installed,
			downloading: false,
			active: installed,
			files: [
				file("intfloat/multilingual-e5-small", "config.json", 655, installed),
				file(
					"intfloat/multilingual-e5-small",
					"tokenizer.json",
					17_082_730,
					installed,
				),
				file(
					"intfloat/multilingual-e5-small",
					"model.safetensors",
					470_641_600,
					installed,
				),
			],
		},
		{
			id: "bge-small-en-v1.5",
			kind: "embedding",
			license: "MIT",
			redistributable: true,
			size: 134_178_443,
			installed: false,
			downloading: false,
			active: false,
			files: [
				file("BAAI/bge-small-en-v1.5", "config.json", 743, false),
				file("BAAI/bge-small-en-v1.5", "tokenizer.json", 711_396, false),
				file("BAAI/bge-small-en-v1.5", "model.safetensors", 133_466_304, false),
			],
		},
		{
			id: "mmarco-mMiniLMv2-L12-H384-v1",
			kind: "reranker",
			license: "Apache-2.0",
			redistributable: true,
			size: 487_676_249,
			installed,
			downloading: false,
			active: installed,
			files: [
				file("cross-encoder/mmarco-mMiniLMv2-L12-H384-v1", "config.json", 891, installed),
				file(
					"cross-encoder/mmarco-mMiniLMv2-L12-H384-v1",
					"tokenizer.json",
					17_082_660,
					installed,
				),
				file(
					"cross-encoder/mmarco-mMiniLMv2-L12-H384-v1",
					"model.safetensors",
					470_592_698,
					installed,
				),
			],
		},
		// The answer model is a separate opt-in download, so it starts uninstalled.
		llm(false),
	];
}

/** The answer model, as models/catalog.json lists it. */
export function llm(installed: boolean): ModelInfo {
	const size = 2_491_874_688;
	return {
		id: "Phi-4-mini-instruct",
		kind: "llm",
		license: "MIT",
		redistributable: true,
		size,
		installed,
		downloading: false,
		active: false,
		files: [
			file(
				"bartowski/microsoft_Phi-4-mini-instruct-GGUF",
				"microsoft_Phi-4-mini-instruct-Q4_K_M.gguf",
				size,
				installed,
			),
		],
	};
}

// A fake QR: a few squares, enough to show where the real one goes.
const QR_SVG =
	'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 7 7"><path d="M0 0h3v3H0zM4 0h3v3H4zM0 4h3v3H0zM4 4h1v1H4zM6 6h1v1H6z"/></svg>';

/** The passphrase of the synthetic pack the open panel "picks". */
export const PACK_PASSPHRASE = "correct horse battery";

/** A synthetic pack: three excerpts from two documents. One shows the masked badge, and one
 * keeps an email so Copy shows the PII preview (a real pack masks all or none). */
const PACK: Pack = {
	manifest: {
		version: 1,
		created_at: "2026-11-20T09:30:00Z",
		app_version: "0.1.5",
		title: "Notice periods across supplier contracts",
		note: "For the Thursday review. Excerpts only; ask me for the full contracts.",
		items: 3,
	},
	items: [
		{
			cite_no: 1,
			file_label: "Document A",
			page: 7,
			section: null,
			snippet: "Termination: either party may end this agreement with 30 days' written notice period.",
			masked: false,
			sha256_of_source_chunk: "a".repeat(64),
		},
		{
			cite_no: 2,
			file_label: "Document B",
			page: null,
			section: "12. Term and Termination",
			snippet: "Either party may terminate on 60 days' written notice; send notices to [REDACTED:EMAIL].",
			masked: true,
			sha256_of_source_chunk: null,
		},
		{
			cite_no: 3,
			file_label: "Document A",
			page: 9,
			section: null,
			snippet: "Notices go by registered mail or to legal@alpha-supplies.example.",
			masked: false,
			sha256_of_source_chunk: "c".repeat(64),
		},
	],
};

export function baseFixture(): Fixture {
	return {
		settings: {
			airGap: true,
			shortcut: "alt+Space",
			shortcutRegistered: true,
			excludePatterns: "drafts/\n*.bak",
			theme: "system",
			accent: "system",
			textSize: "default",
			sponsorBanner: false,
			onboarding: "done",
			piiWarning: true,
			openMethod: "viewer",
		},
		// The macOS default (Blue / Multicolor).
		systemAccent: "#007aff",
		folders: [
			{
				id: 1,
				path: "/Users/demo/Documents/Work",
				label: "Work",
				status: "active",
				enabled: true,
				documents: count("Work"),
				failed: 2,
				skipped: 1406,
				indexDatasets: false,
			},
			{
				id: 2,
				path: "/Users/demo/Documents/Research",
				label: "Research",
				status: "active",
				enabled: true,
				documents: count("Research"),
				failed: 0,
				skipped: 0,
				indexDatasets: false,
			},
			{
				id: 3,
				path: "/Users/demo/Documents/Receipts",
				label: "Receipts",
				status: "active",
				enabled: false,
				documents: count("Receipts"),
				failed: 0,
				skipped: 0,
				indexDatasets: false,
			},
			{
				id: 4,
				path: "/Volumes/Backup/Archive",
				label: "Archive",
				status: "unavailable",
				enabled: true,
				documents: count("Archive"),
				failed: 0,
				skipped: 3,
				indexDatasets: false,
			},
		],
		skips: {
			1: {
				machine_named_set: Array.from(
					{ length: 1200 },
					(_, i) => `Exports/frames/frame_${String(i).padStart(5, "0")}.png`,
				),
				cloud_only: [
					"Contracts/2023 lease.pdf",
					"Contracts/2024 renewal.pdf",
					"Minutes/Board 2022-11.docx",
				],
				unsupported: Array.from({ length: 180 }, (_, i) => `Design/asset ${i + 1}.sketch`),
				excluded: Array.from({ length: 22 }, (_, i) => `Drafts/~$note ${i + 1}.docx`),
				too_large: ["Video/All-hands recording.pdf"],
			},
			4: {
				unsupported: ["old.wpd", "notes.pages", "budget.numbers"],
			},
		},
		failed: {
			1: [
				{
					docId: 901,
					relPath: "Legal/Signed NDA (locked).pdf",
					reason: "encrypted",
				},
				{
					docId: 902,
					relPath: "Drafts/broken export.docx",
					reason: "corrupted",
				},
			],
		},
		index: {
			indexing: true,
			progress: {
				queued: 0,
				running: 0,
				done: DOCUMENTS.length,
				failed: 2,
				paused: false,
				phase: null,
			},
		},
		schedule: {
			settings: { mode: "auto", allowedHours: null, lowPower: "pause" },
			current: {
				state: "idle",
				reason: "user_idle",
				plan: { parseWorkers: 2, embedding: true },
			},
		},
		models: models(true),
		about: {
			name: APP_NAME,
			version: "0.1.0",
			copyright: `Copyright © 2026 ${APP_NAME} contributors`,
			license: "GPL-3.0-or-later",
			licenseUrl: "https://www.gnu.org/licenses/gpl-3.0.html",
			sourceUrl: "https://example.invalid/source/tree/0000000",
		},
		legal:
			"GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n\n(License text placeholder for the UI harness.)\n",
		search: searchFixtures,
		compare: compareFixture,
		changes: changeFixtures(),
		snapshots: [
			{ id: 1, name: "Before review", createdAt: Math.floor(Date.now() / 1000) - 2 * 86_400 },
		],
		context: contextFixture,
		related: relatedFixture,
		sponsorQr: { kind: "qr", url: SPONSOR_URLS[0], svg: QR_SVG },
		update: { version: "0.2.0" },
		addResult: null,
		saveResult: true,
		pack: { pack: PACK, passphrase: PACK_PASSPHRASE },
		sources: {},
		fail: {},
		hang: [],
		events: [],
	};
}
