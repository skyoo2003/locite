// SPDX-License-Identifier: GPL-3.0-or-later
import { getCurrentWindow } from "@tauri-apps/api/window";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { APP_NAME } from "./brand";
import "./ui/tokens.css";
import "./ui/base.css";
import { startAppearance } from "./ui/appearance";
import { trackWindowFocus } from "./ui/window";

document.title = APP_NAME;
// Main (sidebar) and quick search (HUD) have native vibrancy (tauri.conf.json); the harness has none.
const label = getCurrentWindow().label;
const vibrant = (label === "main" || label === "quick-search") && !import.meta.env.VITE_MOCK_IPC;
// On failure the window keeps the CSS defaults: system theme, the app's own accent, no vibrancy.
startAppearance(vibrant).catch(() => {});
trackWindowFocus();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
