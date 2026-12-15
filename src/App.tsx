// SPDX-License-Identifier: GPL-3.0-or-later
import { getCurrentWindow } from "@tauri-apps/api/window";
import { QuickSearchModal } from "./windows/quick-search/QuickSearchModal";
import { MainWindow } from "./windows/library/MainWindow";
import { OnboardingWindow } from "./windows/onboarding/OnboardingWindow";
import { SettingsWindow } from "./windows/settings/SettingsWindow";

// Every window loads index.html, and the window label picks the UI.
const label = getCurrentWindow().label;

export function App() {
	if (label === "quick-search") return <QuickSearchModal />;
	if (label === "settings") return <SettingsWindow />;
	if (label === "onboarding") return <OnboardingWindow />;
	return <MainWindow />;
}
