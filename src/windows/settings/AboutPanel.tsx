// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { t } from "../../lib/i18n";
import { SettingsGroup, SettingsRow } from "../../ui/SettingsGroup";
import type { About } from "../../ipc/About";
import type { LegalText } from "../../ipc/LegalText";

// GPL-3.0 section 5(d) notices: copyright, no warranty, the license and its full text, and the
// source of this exact build. URLs are text, not links, because the webview never requests a URL (rule 2).
function LegalDetails({ which, label }: { which: LegalText; label: string }) {
	const [text, setText] = useState<string | null>(null);
	return (
		<details
			onToggle={(e) => {
				if (e.currentTarget.open && text === null) {
					invoke<string>("read_legal_text", { which }).then(setText, () =>
						setText(t("about.readFailed")),
					);
				}
			}}
		>
			<summary>{label}</summary>
			<pre className="form-legal" data-selectable>{text}</pre>
		</details>
	);
}

export function AboutPanel() {
	const [about, setAbout] = useState<About | null>(null);

	useEffect(() => {
		invoke<About>("get_about").then(setAbout, () => {});
	}, []);

	if (!about) return null;
	return (
		<SettingsGroup title={t("about.heading", { app: about.name })}>
			<SettingsRow
				label={
					<>
						<strong>{about.name}</strong>
						<div className="form-row-note">
							{t("about.version", { version: about.version })}
						</div>
					</>
				}
			/>
			<SettingsRow note={<p>{t("about.warranty")}</p>}>{about.copyright}</SettingsRow>
			<SettingsRow
				label={t("about.license", { license: about.license })}
				note={<span className="form-mono" data-selectable>{about.licenseUrl}</span>}
			/>
			<SettingsRow
				label={t("about.source")}
				note={<span className="form-mono" data-selectable>{about.sourceUrl}</span>}
			/>
			<SettingsRow>
				<LegalDetails which="license" label={t("about.showLicense")} />
			</SettingsRow>
			<SettingsRow>
				<LegalDetails which="third_party_notices" label={t("about.showNotices")} />
			</SettingsRow>
		</SettingsGroup>
	);
}
