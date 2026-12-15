// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { APP_NAME } from "../../brand";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { Settings } from "../../ipc/Settings";
import { Select } from "../../ui/Select";
import { SettingsGroup, SettingsRow } from "../../ui/SettingsGroup";

const METHODS: OpenMethod[] = ["viewer", "app"];

/** Where Return opens a result. Quick search and the library read it again when they show. */
export function OpenMethodSetting() {
	const [settings, setSettings] = useState<Settings | null>(null);
	useEffect(() => {
		invoke<Settings>("get_settings").then(setSettings, () => {});
	}, []);
	return (
		<SettingsGroup title={t("openMethod.heading")}>
			<SettingsRow label={t("openMethod.label")} note={t("openMethod.note")}>
				<Select
					label={t("openMethod.label")}
					value={settings?.openMethod ?? "viewer"}
					disabled={!settings}
					options={METHODS.map((v) => ({
						value: v,
						label: t(`openMethod.${v}`, { app: APP_NAME }),
					}))}
					onValueChange={(method) =>
						invoke<Settings>("set_open_method", { method }).then(setSettings, () => {})
					}
				/>
			</SettingsRow>
		</SettingsGroup>
	);
}
