// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { progressText } from "../../components/FolderAndSchedulePanel";
import { t } from "../../lib/i18n";
import type { IndexStatus } from "../../ipc/IndexStatus";
import type { ScheduleStatus } from "../../ipc/ScheduleStatus";
import { SCHEDULE_EVENT, scheduleText } from "../../lib/schedule";
import { Button } from "../../ui/Button";
import { Popover } from "../../ui/Popover";
import { LiveRegion, useThrottled } from "../../ui/LiveRegion";
import { ProgressRing } from "../../ui/ProgressRing";

/** The tray's rule: finished is done + failed, of everything known to the queue. Scanned pages
 * show once no file is left. */
export function footerText(
	status: IndexStatus | null,
	noFolders = false,
): {
	label: string;
	fraction: number | undefined;
} {
	if (noFolders) return { label: t("footer.noFolders"), fraction: 0 };
	if (!status?.indexing)
		return { label: t("footer.waiting"), fraction: undefined };
	const p = status.progress;
	const done = p.done + p.failed;
	const total = done + p.queued + p.running;
	if (total === done && p.ocrPages)
		return {
			label: t(p.paused ? "footer.scansPaused" : "footer.scans", { count: p.ocrPages }),
			// A paused ring stands still.
			fraction: p.paused ? 0 : undefined,
		};
	if (total === done && p.ocrFailed)
		return { label: t("footer.scansFailed", { count: p.ocrFailed }), fraction: 0 };
	if (total === done) return { label: t("footer.upToDate"), fraction: 1 };
	const label = t(p.paused ? "footer.paused" : "footer.indexing", {
		done,
		total,
	});
	return { label, fraction: done / total };
}

/** Sidebar footer: progress ring and count. The popover adds the schedule and a way to Settings. */
export function IndexFooter({
	status,
	noFolders,
}: {
	status: IndexStatus | null;
	noFolders?: boolean;
}) {
	const [open, setOpen] = useState(false);
	const [schedule, setSchedule] = useState<ScheduleStatus | null>(null);

	useEffect(() => {
		if (!open) return;
		const load = () =>
			invoke<ScheduleStatus>("get_schedule").then(setSchedule, () => {});
		void load();
		const unlisten = listen(SCHEDULE_EVENT, () => void load());
		return () => {
			void unlisten.then((f) => f());
		};
	}, [open]);

	const { label, fraction } = footerText(status, noFolders);
	// The count changes with every file. VoiceOver hears it every 10 seconds at most.
	const spoken = useThrottled(label, 10_000);
	return (
		<>
			<Popover
				open={open}
				onOpenChange={setOpen}
				side="top"
				align="start"
				aria-label={t("footer.details")}
				trigger={
					<button
						type="button"
						className="index-footer"
						aria-label={`${label}. ${t("footer.details")}`}
					>
						<ProgressRing label={label} value={fraction} />
						<span>{label}</span>
					</button>
				}
			>
				<div className="index-footer-details">
					<p>
						{progressText(status?.indexing ?? false, status?.progress ?? null)}
					</p>
					{!!status?.progress.ocrFailed && (
						<Button size="small" onClick={() => void invoke("retry_scans").catch(() => {})}>
							{t("footer.retryScans")}
						</Button>
					)}
					<p>{scheduleText(schedule?.current ?? null)}</p>
					<Button
						size="small"
						onClick={() => {
							setOpen(false);
							void invoke("open_settings", { pane: "folders" });
						}}
					>
						{t("footer.openSettings")}
					</Button>
				</div>
			</Popover>
			<LiveRegion text={spoken} />
		</>
	);
}
