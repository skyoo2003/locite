// SPDX-License-Identifier: GPL-3.0-or-later
import { expect, it } from "vitest";
import { passphraseStrength } from "./passphrase";

it("refuses fewer than 12 characters, counting each emoji or syllable once", () => {
	expect(passphraseStrength("")).toBe("too_short");
	expect(passphraseStrength("abcdefghijk")).toBe("too_short");
	expect(passphraseStrength("🔒🔒🔒🔒🔒🔒🔒🔒🔒🔒🔒")).toBe("too_short");
	expect(passphraseStrength("가나다라마바사아자차카타")).toBe("fair");
});

it("rates longer and more varied passphrases higher", () => {
	expect(passphraseStrength("abcdefghijkl")).toBe("fair");
	expect(passphraseStrength("abcdefghijklmnop")).toBe("good");
	expect(passphraseStrength("Abcdefghijk1")).toBe("good");
	expect(passphraseStrength("Abcdefghijklmno1")).toBe("strong");
	expect(passphraseStrength("correct horse battery staple")).toBe("strong");
});
