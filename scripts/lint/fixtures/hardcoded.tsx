// SPDX-License-Identifier: GPL-3.0-or-later
// Each element has one hard-coded UI string the rule must flag (scripts/lint/no-hardcoded-ui-strings.test.ts).
declare const SplitView: (p: { dividerLabel: string }) => null;
export const Bad = ({ n }: { n: number }) => (
	<>
		<p>Save</p>
		<p>{"저장"}</p>
		<p>{`${n} items`}</p>
		<button type="button" aria-label="Close" />
		<input placeholder={"Search"} />
		<SplitView dividerLabel="Resize" />
	</>
);
