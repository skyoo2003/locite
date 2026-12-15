// SPDX-License-Identifier: GPL-3.0-or-later
//! The Ask tab's conversations, in memory only (ADR-075). A session is the turns one window asked
//! under one id; follow-ups read the last few to rewrite themselves into a standalone search.
//! Nothing here is written to disk or the DB, or logged.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::error::RagError;

/// Questions one session takes; the next one starts a new chat.
pub const MAX_TURNS: u32 = 10;
/// A session nobody asked in for this long is gone.
pub const IDLE: Duration = Duration::from_secs(30 * 60);
/// Turns a follow-up's rewrite reads.
const CONTEXT_TURNS: usize = 3;

/// One answered question. No Debug or Display, so it never reaches a log.
#[derive(Clone)]
pub struct Turn {
    pub question: String,
    /// The answer's sentences joined, without citations; empty when nothing was found.
    pub answer: String,
}

struct Session {
    turns: Vec<Turn>,
    last: Instant,
}

type Key = (String, String);

/// Sessions by (window label, session id).
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<Key, Session>>);

fn key(window: &str, id: &str) -> Key {
    (window.to_owned(), id.to_owned())
}

impl Sessions {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Session>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The turns question `turn` follows, at most the last 3. Turn 0 starts the session afresh.
    /// A later turn needs a live session that holds exactly `turn` turns.
    pub fn history(
        &self,
        window: &str,
        id: &str,
        turn: u32,
        now: Instant,
    ) -> Result<Vec<Turn>, RagError> {
        if turn >= MAX_TURNS {
            return Err(RagError::SessionEnded);
        }
        let mut all = self.lock();
        if turn == 0 {
            all.insert(
                key(window, id),
                Session {
                    turns: Vec::new(),
                    last: now,
                },
            );
            return Ok(Vec::new());
        }
        let k = key(window, id);
        let live = all
            .get(&k)
            .is_some_and(|s| now.saturating_duration_since(s.last) < IDLE);
        if !live {
            all.remove(&k);
            return Err(RagError::SessionEnded);
        }
        let s = all.get_mut(&k).ok_or(RagError::SessionEnded)?;
        if s.turns.len() != turn as usize {
            return Err(RagError::SessionEnded);
        }
        s.last = now;
        let from = s.turns.len().saturating_sub(CONTEXT_TURNS);
        Ok(s.turns[from..].to_vec())
    }

    /// Adds turn `turn`'s answer. Ignored when the session ended or moved on meanwhile.
    pub fn record(&self, window: &str, id: &str, turn: u32, t: Turn, now: Instant) {
        if let Some(s) = self.lock().get_mut(&key(window, id)) {
            if s.turns.len() == turn as usize {
                s.turns.push(t);
                s.last = now;
            }
        }
    }

    pub fn end(&self, window: &str, id: &str) {
        self.lock().remove(&key(window, id));
    }

    pub fn end_window(&self, window: &str) {
        self.lock().retain(|(w, _), _| w != window);
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn purge_expired(&self, now: Instant) {
        self.lock()
            .retain(|_, s| now.saturating_duration_since(s.last) < IDLE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(n: usize) -> Turn {
        Turn {
            question: format!("q{n}"),
            answer: format!("a{n}"),
        }
    }

    fn ended(r: Result<Vec<Turn>, RagError>) -> bool {
        matches!(r, Err(RagError::SessionEnded))
    }

    /// A session with `n` recorded turns in window "main", id "s".
    fn with_turns(n: u32, now: Instant) -> Sessions {
        let s = Sessions::default();
        for i in 0..n {
            s.history("main", "s", i, now).unwrap();
            s.record("main", "s", i, turn(i as usize), now);
        }
        s
    }

    #[test]
    fn a_follow_up_reads_the_last_three_turns() {
        let now = Instant::now();
        let s = with_turns(5, now);
        let h = s.history("main", "s", 5, now).unwrap();
        let qs: Vec<_> = h.iter().map(|t| t.question.as_str()).collect();
        assert_eq!(qs, ["q2", "q3", "q4"]);
        assert!(s.history("main", "s", 0, now).unwrap().is_empty());
        assert!(
            ended(s.history("main", "s", 1, now)),
            "turn 0 starts afresh"
        );
    }

    #[test]
    fn a_turn_number_that_does_not_match_ends_the_session() {
        let now = Instant::now();
        let s = with_turns(2, now);
        assert!(ended(s.history("main", "s", 1, now)));
        assert!(ended(s.history("main", "s", 3, now)));
        assert!(ended(s.history("main", "other", 1, now)));
        assert!(ended(s.history("quick-search", "s", 2, now)));
        assert_eq!(s.history("main", "s", 2, now).unwrap().len(), 2);
        // A record for a turn the session is not at changes nothing.
        s.record("main", "s", 5, turn(5), now);
        assert_eq!(s.history("main", "s", 2, now).unwrap().len(), 2);
    }

    #[test]
    fn a_session_takes_ten_turns() {
        let now = Instant::now();
        let s = with_turns(MAX_TURNS, now);
        assert!(ended(s.history("main", "s", MAX_TURNS, now)));
        assert!(ended(s.history("main", "s", MAX_TURNS - 1, now)));
    }

    #[test]
    fn an_idle_session_expires() {
        let now = Instant::now();
        let s = with_turns(1, now);
        let later = now + IDLE - Duration::from_secs(1);
        assert_eq!(s.history("main", "s", 1, later).unwrap().len(), 1);
        // Asking moved the clock: idle counts from the last question.
        s.record("main", "s", 1, turn(1), later);
        assert!(ended(s.history("main", "s", 2, later + IDLE)));

        let s = with_turns(1, now);
        s.purge_expired(now + IDLE);
        assert!(s.lock().is_empty());
    }

    #[test]
    fn ending_a_window_or_clearing_drops_its_sessions() {
        let now = Instant::now();
        let s = with_turns(1, now);
        s.history("quick-search", "s", 0, now).unwrap();
        s.record("quick-search", "s", 0, turn(0), now);
        s.end_window("main");
        assert!(ended(s.history("main", "s", 1, now)));
        assert_eq!(s.history("quick-search", "s", 1, now).unwrap().len(), 1);
        s.clear();
        assert!(ended(s.history("quick-search", "s", 1, now)));

        let s = with_turns(1, now);
        s.end("main", "s");
        // A late answer for an ended session does not bring it back.
        s.record("main", "s", 0, turn(0), now);
        assert!(ended(s.history("main", "s", 1, now)));
    }
}
