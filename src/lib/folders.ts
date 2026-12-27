// SPDX-License-Identifier: GPL-3.0-or-later
import { APP_NAME } from "../brand";
import { t } from "./i18n";
import type { AppError } from "../ipc/AppError";

// Must match `commands::FOLDERS_EVENT`: a folder added, removed, or turned on or off anywhere.
export const FOLDERS_EVENT = "folders://changed";

/** What to say when adding a folder fails, by picker or by drop. */
export function addError(e: unknown): string {
	switch ((e as Partial<AppError>)?.code) {
		case "folder_overlap":
			return t("folders.error.overlap");
		case "folder_unreadable":
			return t("folders.error.unreadable", { app: APP_NAME });
		case "model_missing":
			return t("folders.error.modelMissing");
		default:
			return t("error.generic");
	}
}
