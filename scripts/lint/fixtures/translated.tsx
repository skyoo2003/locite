// SPDX-License-Identifier: GPL-3.0-or-later
// Nothing here may be flagged (scripts/lint/no-hardcoded-ui-strings.test.ts).
declare const t: (key: string) => string;
export const Good = ({ b }: { b: string }) => (
	<p className="x" title={t("a")} aria-label={`${t("a")}. ${b}`}>
		{t("b")} → {" "}·
	</p>
);
