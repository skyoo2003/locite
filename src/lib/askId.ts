// SPDX-License-Identifier: GPL-3.0-or-later
let last = 0;

/**
 * This window's number for its next question or compare. Both count together, because Rust runs
 * one at a time and stops the one with the lower number (`commands::Asks`).
 */
export const nextAskId = () => ++last;
