// SPDX-License-Identifier: GPL-3.0-or-later
import { t } from "../lib/i18n";
import type { SponsorLink } from "../ipc/SponsorLink";
import "./QrLink.css";

export type Qr = Extract<SponsorLink, { kind: "qr" }>;

/** A link Rust did not open because Air-Gap is on: its QR code, drawn locally, and its address. */
export function QrLink({ qr }: { qr: Qr }) {
	return (
		<figure className="qr-link">
			<img
				src={`data:image/svg+xml;utf8,${encodeURIComponent(qr.svg)}`}
				alt={t("link.qrAlt", { url: qr.url })}
				width={200}
				height={200}
			/>
			<figcaption>
				{t("link.qrHint")}{" "}
				<span className="qr-link-url" data-selectable>
					{qr.url}
				</span>
			</figcaption>
		</figure>
	);
}
