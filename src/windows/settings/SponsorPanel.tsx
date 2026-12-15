// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { APP_NAME, SPONSOR_URLS } from "../../brand";
import { type Qr, QrLink } from "../../components/QrLink";
import { t } from "../../lib/i18n";
import type { SponsorLink } from "../../ipc/SponsorLink";
import { SettingsGroup, SettingsRow } from "../../ui/SettingsGroup";
import { Button } from "../../ui/Button";

// Settings > Sponsor. Sponsoring unlocks nothing, so the pane only links out.
export function SponsorPanel({ trayQr }: { trayQr: Qr | null }) {
	const [qr, setQr] = useState<Qr | null>(null);
	const [notice, setNotice] = useState<string | null>(null);

	// The tray sends a QR when a channel is clicked with Air-Gap on; the window keeps it.
	useEffect(() => {
		if (trayQr) setQr(trayQr);
	}, [trayQr]);

	function open(channel: number) {
		setNotice(null);
		// Rust decides: the external browser with Air-Gap off, a local QR code with it on.
		invoke<SponsorLink>("open_sponsor", { channel }).then(
			(link) => {
				setQr(link.kind === "qr" ? link : null);
				if (link.kind === "browser") setNotice(t("sponsor.opened"));
			},
			() => setNotice(t("sponsor.failed")),
		);
	}

	return (
		<SettingsGroup
			title={t("main.sponsor")}
			description={<p>{t("sponsor.body", { app: APP_NAME })}</p>}
		>
			<SettingsRow>
				{SPONSOR_URLS.map((url, i) => (
					<Button key={url} onClick={() => open(i)}>
						{t(`sponsor.channel.${i as 0 | 1}`)}
					</Button>
				))}
			</SettingsRow>
			{qr && <QrLink qr={qr} />}
			{notice && (
				<SettingsRow>
					<span role="status">{notice}</span>
				</SettingsRow>
			)}
		</SettingsGroup>
	);
}
