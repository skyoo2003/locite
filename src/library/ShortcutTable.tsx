// SPDX-License-Identifier: GPL-3.0-or-later
// The app's keyboard shortcuts, shown in Help › Keyboard Shortcuts (⌘/) and Settings › Shortcuts.
// The rows come from src/ui/shortcuts.ts, which the menu bar also uses (src-tauri/src/shortcuts.rs).
import { type MessageKey, t } from "../lib/i18n";
import { accelKeys, KeyboardShortcut } from "../ui/KeyboardShortcut";
import { SHORTCUTS } from "../ui/shortcuts";

const ROWS = Object.entries(SHORTCUTS).filter(([, s]) => s.sheet);

/** `quickSearch` is the global shortcut as the user set it, already formatted. */
export function ShortcutTable({ quickSearch }: { quickSearch: string | null }) {
	return (
		<dl className="shortcut-table">
			{quickSearch && (
				<div className="shortcut-table-row">
					<dt>
						{t("shortcuts.quickSearch")}{" "}
						<span className="shortcut-table-note">{t("shortcuts.global")}</span>
					</dt>
					<dd>
						<kbd className="kbd">{quickSearch}</kbd>
					</dd>
				</div>
			)}
			{ROWS.map(([id, s]) => (
				<div key={id} className="shortcut-table-row">
					<dt>{t(`shortcuts.${id}` as MessageKey)}</dt>
					<dd>
						<KeyboardShortcut keys={accelKeys(s.accel)} />
					</dd>
				</div>
			))}
		</dl>
	);
}
