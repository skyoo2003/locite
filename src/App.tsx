// SPDX-License-Identifier: GPL-3.0-or-later
import { getCurrentWindow } from "@tauri-apps/api/window";
import { QuickSearchModal } from "./quick-search/QuickSearchModal";
import { MainWindow } from "./library/MainWindow";
import { OnboardingWindow } from "./onboarding/OnboardingWindow";
import { SettingsWindow } from "./settings/SettingsWindow";

// Every window loads index.html, and the window label picks the UI.
const label = getCurrentWindow().label;

export function App() {
	if (label === "quick-search") return <QuickSearchModal />;
	if (label === "settings") return <SettingsWindow />;
	if (label === "onboarding") return <OnboardingWindow />;
	return <MainWindow />;
}
