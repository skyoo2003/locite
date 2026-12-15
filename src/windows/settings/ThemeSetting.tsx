// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { APP_NAME } from "../../brand";
import { t } from "../../lib/i18n";
import { SettingsGroup, SettingsRow } from "../../ui/SettingsGroup";
import { Select } from "../../ui/Select";
import type { Accent } from "../../ipc/Accent";
import type { Settings } from "../../ipc/Settings";
import type { TextSize } from "../../ipc/TextSize";
import type { Theme } from "../../ipc/Theme";

const THEMES: Theme[] = ["system", "light", "dark", "oled_dark", "terminal"];
const ACCENTS: Accent[] = ["system", "brand"];
const TEXT_SIZES: TextSize[] = ["small", "default", "large"];

// Every theme is open to everyone (absolute rule 8). Rust saves the choice and emits
// `ui://appearance`, which src/ui/appearance.ts applies in every window.
export function ThemeSetting() {
	const [settings, setSettings] = useState<Settings | null>(null);

	useEffect(() => {
		invoke<Settings>("get_settings").then(setSettings, () => {});
	}, []);

	return (
		<SettingsGroup title={t("theme.heading")}>
			<SettingsRow label={t("theme.label")}>
				<Select
					label={t("theme.label")}
					value={settings?.theme ?? "system"}
					disabled={!settings}
					options={THEMES.map((v) => ({ value: v, label: t(`theme.${v}`) }))}
					onValueChange={(theme) =>
						invoke<Settings>("set_theme", { theme }).then(setSettings)
					}
				/>
			</SettingsRow>
			<SettingsRow label={t("accent.label")}>
				<Select
					label={t("accent.label")}
					value={settings?.accent ?? "system"}
					disabled={!settings}
					options={ACCENTS.map((v) => ({
						value: v,
						label: t(`accent.${v}`, { app: APP_NAME }),
					}))}
					onValueChange={(accent) =>
						invoke<Settings>("set_accent", { accent }).then(setSettings)
					}
				/>
			</SettingsRow>
			<SettingsRow label={t("textSize.label")}>
				<Select
					label={t("textSize.label")}
					value={settings?.textSize ?? "default"}
					disabled={!settings}
					options={TEXT_SIZES.map((v) => ({ value: v, label: t(`textSize.${v}`) }))}
					onValueChange={(size) =>
						invoke<Settings>("set_text_size", { size }).then(setSettings)
					}
				/>
			</SettingsRow>
		</SettingsGroup>
	);
}
