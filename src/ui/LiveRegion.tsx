// SPDX-License-Identifier: GPL-3.0-or-later
// Polite announcements for VoiceOver. It reads each new text after what it is reading, and never
// interrupts. Visually hidden; the same words are on screen somewhere else.
import { useEffect, useRef, useState } from "react";
import "./LiveRegion.css";

export function LiveRegion({ text }: { text: string | null }) {
	return (
		<p className="live-region" role="status" aria-live="polite" aria-atomic="true">
			{text}
		</p>
	);
}

/** The end of the last complete sentence in `text`, or 0: a period, question mark, or ellipsis
 * followed by a space or the end, as in both en and ko. */
export function sentenceEnd(text: string): number {
	let end = 0;
	for (const m of text.matchAll(/[.?…。](?=\s|$)/g)) end = m.index + 1;
	return end;
}

/** For a streaming answer: the sentences completed since the last announcement, one batch at a
 * time, so VoiceOver reads each sentence once and never a half sentence. */
export function useSentences(stream: string): string | null {
	const said = useRef(0);
	const [say, setSay] = useState<string | null>(null);
	useEffect(() => {
		// A new answer starts over.
		if (stream.length < said.current) said.current = 0;
		const end = sentenceEnd(stream);
		if (end > said.current) {
			setSay(stream.slice(said.current, end).trim());
			said.current = end;
		}
	}, [stream]);
	return say;
}

/** `value` at most once per `ms`: the first change at once, then the latest one after each wait,
 * so a counter that ticks every second is read every `ms` and its final value is never lost. */
export function useThrottled<T>(value: T, ms: number): T {
	const [shown, setShown] = useState(value);
	const last = useRef(0);
	useEffect(() => {
		// Mounting is not a change, so the first real change is read at once.
		if (Object.is(value, shown)) return;
		const wait = last.current + ms - Date.now();
		if (wait <= 0) {
			last.current = Date.now();
			setShown(value);
			return;
		}
		const timer = setTimeout(() => {
			last.current = Date.now();
			setShown(value);
		}, wait);
		return () => clearTimeout(timer);
	}, [value, ms, shown]);
	return shown;
}
