// SPDX-License-Identifier: GPL-3.0-or-later
// The machine-checkable rules of docs/design/voice.md.
import { describe, expect, it } from "vitest";
import { catalogs, type MessageKey } from "./i18n";

const JARGON =
	/embedding|chunk|\bIPC\b|vector|rerank|worker|SHA-256|checksum|임베딩|청크|벡터|리랭커|작업자|인덱스|인덱싱/i;
const placeholders = (s: string) =>
	[...new Set([...s.matchAll(/\{(\w+)[,}]/g)].map((m) => m[1]))].sort();

describe("UI strings follow voice.md", () => {
	for (const [lang, messages] of Object.entries(catalogs)) {
		it(`${lang} has no exclamation marks or internal words`, () => {
			const bad = Object.entries(messages).filter(
				([, v]) => v.includes("!") || JARGON.test(v),
			);
			expect(bad).toEqual([]);
		});
	}

	it("en and ko use the same placeholders", () => {
		const keys = Object.keys(catalogs.en) as MessageKey[];
		const bad = keys.filter(
			(k) =>
				placeholders(catalogs.en[k]).join() !==
				placeholders(catalogs.ko[k]).join(),
		);
		expect(bad).toEqual([]);
	});
});
