// SPDX-License-Identifier: GPL-3.0-or-later
// Accessibility and layout checks over every UI harness state (src/dev/scenarios.ts), in WebKit at
// the real window size. Exits non-zero on any finding.
//   axe       axe-core, every rule (color contrast included), light and dark, en and ko.
//   keyboard  light en: Tab (with macOS Keyboard Navigation on) reaches every control with a visible focus ring, and focus stays inside
//             an open dialog but is never trapped anywhere else.
//   clipping  en-XA (accented, 40% longer) at Default and Large text size: no UI text is cut off
//             by an `overflow: hidden` box, an ellipsis, a line clamp, or the window edge.
// A state with a finding is loaded again once, and only findings that come back count: one that
// goes away on a fresh load is timing, not the UI. It is printed as a warning (ADR-035).
// An argument keeps only names that start with it, for example `pnpm ui:axe main/search`.
import { createRequire } from "node:module";
import { listStates, openHarness, pool, settled, theme } from "./harness.mjs";

const only = process.argv[2] ?? "";
const axePath = createRequire(import.meta.url).resolve("axe-core");
const WORKERS = 4;

const harness = await openHarness();
const problems = [];
const findings = { axe: 0, keyboard: 0, clipping: 0 };
const report = (name, kind, lines) => {
	findings[kind] += lines.length;
	console.log(`${name}: ${lines.length} ${kind} finding${lines.length === 1 ? "" : "s"}`);
	for (const l of lines) console.log(`  ${l}`);
};

async function axe(page) {
	await page.addScriptTag({ path: axePath });
	return page.evaluate(async () => {
		// Check the app's own accent. The system accent is the user's macOS choice, which the app
		// follows with a 3:1 floor (appearance.ts: macOS Blue with white is 4.0:1).
		document.documentElement.style.removeProperty("--accent");
		document.documentElement.style.removeProperty("--fg-on-accent");
		// Colors fade even with reduced motion (base.css). Wait for the fades to end, not a fixed
		// time: a busy CI runner can still be mid-fade after any sleep and fail color contrast.
		await Promise.all(
			document
				.getAnimations()
				.filter((a) => a instanceof CSSTransition)
				.map((a) => a.finished.catch(() => {})),
		);
		// A modal layer (sheet, alert, menu, select) hides the page from assistive tech and traps
		// focus, so only what is still exposed is checked. Page-level rules then do not apply.
		// Radix marks what it hides with data-aria-hidden. That is not always #page or #root: the toast
		// region inside them stays exposed.
		const modal = document.querySelector(
			"[data-aria-hidden=true], [aria-modal=true], [role=alertdialog]",
		);
		const exposed = [...document.body.children].filter(
			(el) =>
				el.tagName !== "SCRIPT" &&
				el.getAttribute("aria-hidden") !== "true" &&
				!(el.id === "root" || el.id === "page"),
		);
		const result = await window.axe.run(modal ? { include: exposed } : document, {
			// Radix portals popups to <body>. Each belongs to the trigger that opened it.
			checks: { region: { options: { regionMatcher: "[data-radix-popper-content-wrapper]" } } },
		});
		return result.violations.flatMap((v) =>
			v.nodes.map((n) => `${v.id}: ${n.target.join(" ")} (${v.help})`),
		);
	});
}

async function keyboard(page) {
	const setup = await page.evaluate(() => {
		// Not 1px focus proxies (Radix Toast's), which hand focus straight on.
		const shown = (el) => {
			const r = el.getBoundingClientRect();
			return r.width > 1 && r.height > 1 && getComputedStyle(el).visibility !== "hidden";
		};
		const all = [
			...document.querySelectorAll(
				"a[href], button, input, select, textarea, [tabindex], [contenteditable=true]",
			),
		].filter(
			(el) =>
				el.tabIndex >= 0 &&
				!el.disabled &&
				shown(el) &&
				!el.closest("[inert], [aria-hidden=true]"),
		);
		const dialog = document.querySelector("[role=dialog][aria-modal=true], [role=alertdialog]");
		const tabbable = dialog ? all.filter((el) => dialog.contains(el)) : all;
		tabbable.forEach((el, i) => {
			el.dataset.kb = String(i);
		});
		document.activeElement?.blur?.();
		return { count: tabbable.length, dialog: !!dialog };
	});
	const lines = [];
	const seen = new Set();
	let last = null;
	let repeats = 0;
	// Time fields take a Tab stop per part (hour, minute, AM/PM), so allow a few presses each.
	for (let i = 0; i < setup.count * 2 + 6 && seen.size < setup.count; i++) {
		// WebKit's Tab reaches only text fields, as WKWebView does while macOS Keyboard Navigation is
		// off. Option-Tab reaches every control, as Tab does once a keyboard user turns it on. In a
		// dialog, Radix pulls focus back from past the last control, which reads as a repeat.
		await page.keyboard.press("Alt+Tab");
		const at = await page.evaluate(() => {
			const el = document.activeElement;
			if (!el || el === document.body) return null;
			// The resolved --focus-ring color. A shadow counts only when it draws in this color, so a
			// card's drop shadow is not mistaken for a ring.
			const probe = document.body.appendChild(document.createElement("i"));
			probe.style.color = "var(--focus-ring)";
			const ringColor = getComputedStyle(probe).color;
			probe.remove();
			const ring = (e) => {
				for (const s of [getComputedStyle(e), getComputedStyle(e, "::after")]) {
					if (s.outlineStyle !== "none" && Number.parseFloat(s.outlineWidth) > 0) return true;
					if (s.boxShadow?.includes(ringColor)) return true;
				}
				return false;
			};
			const desc = `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${el.className && typeof el.className === "string" ? `.${el.className.trim().split(/\s+/).join(".")}` : ""}`;
			const within = [];
			for (let e = el.parentElement; e; e = e.parentElement) if (e.dataset.kb) within.push(e.dataset.kb);
			return {
				id: el.dataset.kb ?? null,
				within,
				inDialog: !!el.closest("[role=dialog][aria-modal=true], [role=alertdialog]"),
				desc,
				ring:
					ring(el) ||
					(el.parentElement && ring(el.parentElement)) ||
					// A field that is a window's only control shows focus with its caret.
					!!el.closest("[data-focus-ring=caret]") ||
					// A menu item shows focus with its accent highlight.
					(!!el.closest("[data-focus-ring=highlight]") && el.hasAttribute("data-highlighted")),
			};
		});
		if (!at) continue;
		if (at.id !== null) {
			if (!at.ring && !seen.has(at.id)) lines.push(`no visible focus ring: ${at.desc}`);
			seen.add(at.id);
		} else if (setup.dialog && !at.inDialog) lines.push(`focus left the open dialog: ${at.desc}`);
		// A roving-focus group (radio group, tab list) hands its own tab stop to an item inside it.
		for (const id of at.within) seen.add(id);
		repeats = at.id === last ? repeats + 1 : 0;
		if (repeats === 4 && setup.count > 1 && !setup.dialog) {
			lines.push(`focus is stuck on ${at.desc}`);
			break;
		}
		last = at.id;
	}
	// Radix wraps from the last control to the first on a plain Tab only. Go back the other way.
	for (let i = 0; setup.dialog && i < setup.count + 2 && seen.size < setup.count; i++) {
		await page.keyboard.press("Shift+Alt+Tab");
		const id = await page.evaluate(() => document.activeElement?.dataset?.kb ?? null);
		if (id !== null) seen.add(id);
	}
	if (seen.size < setup.count) {
		const missed = await page.evaluate(
			(ids) =>
				[...document.querySelectorAll("[data-kb]")]
					.filter((el) => !ids.includes(el.dataset.kb))
					.map((el) => el.outerHTML.slice(0, 80)),
			[...seen],
		);
		for (const m of missed) lines.push(`not reachable with Tab: ${m}`);
	}
	return lines;
}

async function clipping(page) {
	return page.evaluate(() => {
		// Pseudo-localized text (src/lib/i18n.ts `pseudo`): accented letters or the ~ padding.
		const PSEUDO = /[áéíóúýçñÅÉÎÖÜÝÇÑ~]/;
		const visuallyHidden = (el) => {
			for (let e = el; e; e = e.parentElement) {
				const s = getComputedStyle(e);
				const r = e.getBoundingClientRect();
				if (
					s.clipPath === "inset(50%)" ||
					(s.clip && s.clip !== "auto") ||
					(r.width <= 1 && r.height <= 1) ||
					s.display === "none" ||
					s.visibility === "hidden"
				)
					return true;
			}
			return false;
		};
		const out = [];
		const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
		for (let node = walker.nextNode(); node; node = walker.nextNode()) {
			const text = node.textContent ?? "";
			const el = node.parentElement;
			if (!el || !PSEUDO.test(text) || visuallyHidden(el)) continue;
			// Check only the pseudo message itself, `[…]`. A file or folder name beside it may truncate.
			const range = document.createRange();
			const open = text.indexOf("[");
			const close = text.lastIndexOf("]");
			if (open >= 0 && close > open) {
				range.setStart(node, open);
				range.setEnd(node, close + 1);
			} else range.selectNodeContents(node);
			const rects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0);
			if (rects.length === 0) continue;
			const cut = (why, box) =>
				out.push(`${why}: "${text.trim().slice(0, 48)}" in ${box.tagName.toLowerCase()}.${[...box.classList].join(".")}`);
			const left = Math.min(...rects.map((r) => r.left));
			const right = Math.max(...rects.map((r) => r.right));
			const top = Math.min(...rects.map((r) => r.top));
			const bottom = Math.max(...rects.map((r) => r.bottom));
			if (right > innerWidth + 1 || left < -1) {
				cut("past the window edge", el);
				continue;
			}
			// Text wider or taller than the box that lays it out runs into its neighbors.
			let own = el;
			while (own.parentElement && /^(inline|contents)$/.test(getComputedStyle(own).display))
				own = own.parentElement;
			const o = own.getBoundingClientRect();
			if (left < o.left - 1 || right > o.right + 1 || top < o.top - 1 || bottom > o.bottom + 1) {
				cut("spills out of its box", own);
				continue;
			}
			for (let box = el; box && box !== document.body; box = box.parentElement) {
				const s = getComputedStyle(box);
				const b = box.getBoundingClientRect();
				// A scroll container shows the rest on scroll, and what clips it is not this text's box.
				if (/auto|scroll/.test(s.overflowX + s.overflowY)) break;
				const hides = (o) => o === "hidden" || o === "clip";
				if (hides(s.overflowX) && (left < b.left + box.clientLeft - 1 || right > b.left + box.clientLeft + box.clientWidth + 1)) {
					cut("cut off at the side", box);
					break;
				}
				if (hides(s.overflowY) && (top < b.top + box.clientTop - 1 || bottom > b.top + box.clientTop + box.clientHeight + 1)) {
					cut("cut off at the bottom", box);
					break;
				}
			}
		}
		return [...new Set(out)];
	});
}

try {
	const scenarios = (await listStates(harness.browser, harness.base, "scenario")).filter((s) =>
		s.name.startsWith(only),
	);
	const pseudo = (await listStates(harness.browser, harness.base, "pseudo")).filter((s) =>
		s.name.startsWith(only),
	);
	if (scenarios.length + pseudo.length === 0) throw new Error(`no harness state starts with "${only}"`);
	const contexts = await Promise.all(
		Array.from({ length: WORKERS }, () => harness.browser.newContext({ reducedMotion: "reduce" })),
	);
	const pages = await Promise.all(contexts.map((c) => c.newPage()));
	const jobs = [
		...scenarios.map((s) => ({ ...s, kind: "scenario" })),
		...pseudo.map((s) => ({ ...s, kind: "pseudo" })),
	];
	const check = async (page, s) => {
		await page.setViewportSize({ width: s.width, height: s.height });
		await page.emulateMedia({ colorScheme: theme(s.name) });
		await page.goto(harness.base + s.app);
		const status = await settled(page.locator("html[data-harness]"));
		if (status !== "ready") return { status, results: [] };
		if (s.kind === "pseudo") return { status, results: [["clipping", await clipping(page)]] };
		const results = [];
		// Keyboard first, because axe changes the accent and injects a script.
		if (s.name.endsWith("-light-en")) results.push(["keyboard", await keyboard(page)]);
		results.push(["axe", await axe(page)]);
		return { status, results };
	};
	const clean = (r) => r.status === "ready" && r.results.every(([, lines]) => lines.length === 0);
	const again = [];
	await pool(jobs, WORKERS, async (s, w) => {
		const first = await check(pages[w], s);
		if (!clean(first)) again.push({ s, first });
		else for (const [kind, lines] of first.results) report(s.name, kind, lines);
	});
	const flaky = [];
	await pool(again, WORKERS, async ({ s, first }, w) => {
		const second = await check(pages[w], s);
		if (second.status !== "ready") problems.push(`${s.name}: ${second.status}`);
		else if (clean(second)) flaky.push({ name: s.name, first });
		for (const [kind, lines] of second.results) report(s.name, kind, lines);
	});
	for (const { name, first } of flaky) {
		const lines = first.status === "ready" ? first.results.flatMap(([kind, l]) => l.map((x) => `${kind}: ${x}`)) : [first.status];
		const prefix = process.env.GITHUB_ACTIONS ? "::warning::" : "warning: ";
		console.log(`${prefix}ui-axe: ${name} passed on the second load only (${lines.join("; ")})`);
	}
	const total = findings.axe + findings.keyboard + findings.clipping;
	console.log(
		`ui-axe: ${jobs.length - problems.length}/${jobs.length} states checked, ${findings.axe} axe, ${findings.keyboard} keyboard, ${findings.clipping} clipping findings`,
	);
	if (total) process.exitCode = 1;
} finally {
	await harness.close();
}
if (problems.length) {
	console.error(problems.join("\n"));
	process.exitCode = 1;
}
