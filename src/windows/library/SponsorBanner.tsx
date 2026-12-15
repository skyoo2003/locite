// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { APP_NAME } from "../../brand";
import { t } from "../../lib/i18n";
import type { Settings } from "../../ipc/Settings";
import { Banner } from "../../ui/Banner";
import { Button } from "../../ui/Button";

// One-time milestone note in the main window's content. Rust decides when it is due. Rust
// dismisses it as soon as it shows, so it appears in one session only; × hides it now.
export function SponsorBanner() {
	const [show, setShow] = useState(false);

	useEffect(() => {
		invoke<Settings>("get_settings").then(
			(s) => {
				if (!s.sponsorBanner) return;
				setShow(true);
				invoke("dismiss_sponsor_banner").catch(() => {});
			},
			() => {},
		);
	}, []);

	if (!show) return null;
	return (
		<Banner
			tone="neutral"
			aria-label={t("main.sponsor")}
			onDismiss={() => setShow(false)}
			dismissLabel={t("banner.dismiss")}
			action={
				<Button
					size="small"
					variant="plain"
					onClick={() => void invoke("open_settings", { pane: "sponsor" })}
				>
					{t("banner.open")}
				</Button>
			}
		>
			{t("banner.text", { app: APP_NAME })}
		</Banner>
	);
}
