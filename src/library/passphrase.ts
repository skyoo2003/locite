// SPDX-License-Identifier: GPL-3.0-or-later
// The export sheet's passphrase meter: length and character variety, nothing more.

/** As `rag::locitepack::MIN_PASSPHRASE_CHARS`; Rust counts chars, so this counts code points. */
export const MIN_PASSPHRASE_CHARS = 12;

export type Strength = "too_short" | "fair" | "good" | "strong";

/** Each longer length and a third kind of character (lower, upper, digit, other) add a step. */
export function passphraseStrength(p: string): Strength {
	const length = [...p].length;
	if (length < MIN_PASSPHRASE_CHARS) return "too_short";
	const kinds = [/\p{Ll}/u, /\p{Lu}/u, /\p{N}/u, /[^\p{Ll}\p{Lu}\p{N}]/u].filter(
		(k) => k.test(p),
	).length;
	const steps = Number(length >= 16) + Number(length >= 24) + Number(kinds >= 3);
	return steps === 0 ? "fair" : steps === 1 ? "good" : "strong";
}
