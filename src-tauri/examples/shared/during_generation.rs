// SPDX-License-Identifier: GPL-3.0-or-later
//! Time a typed search between two callbacks from the on-device answer model.

use std::error::Error;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use locite_lib::rag::synthesizer::Llm;
use tokio_util::sync::CancellationToken;

/// Exclude model load, prefill and teardown from the search timer. A short reply or a
/// failed generation cannot silently turn this into another idle measurement.
pub fn measure<T>(
    llm: &dyn Llm,
    search: impl FnOnce() -> T,
) -> Result<(T, f64, usize), Box<dyn Error>> {
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (ready, start) = mpsc::sync_channel(0);
        let finished = &done;
        let worker = scope.spawn(move || {
            let mut first = true;
            let mut overlapped = false;
            let mut text = String::new();
            llm.generate(
                "Continue the sequence until instructed to stop.",
                "List the numbers from 1 through 500, spelling each one in English.",
                &CancellationToken::new(),
                &mut |piece| {
                    if first {
                        first = false;
                        let _ = ready.send(());
                    } else if finished.load(Ordering::Acquire) {
                        overlapped = true;
                        return ControlFlow::Break(());
                    } else {
                        text.push_str(piece);
                    }
                    ControlFlow::Continue(())
                },
            )?;
            Ok::<_, locite_lib::rag::error::RagError>((overlapped, text))
        });
        start
            .recv()
            .map_err(|_| "generation failed before the first token")?;
        let t = Instant::now();
        let result = search();
        let ms = t.elapsed().as_secs_f64() * 1000.;
        done.store(true, Ordering::Release);
        let (overlapped, text) = worker.join().map_err(|_| "generation worker panicked")??;
        if !overlapped {
            return Err("generation ended before search completed".into());
        }
        Ok((result, ms, llm.count_tokens(&text)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use locite_lib::rag::error::RagError;

    struct Stream(bool);

    impl Llm for Stream {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Ok(text.len())
        }

        fn generate(
            &self,
            _: &str,
            _: &str,
            _: &CancellationToken,
            on_text: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            let _ = on_text("first");
            if self.0 {
                while on_text("x").is_continue() {
                    std::thread::yield_now();
                }
            }
            Ok(())
        }
    }

    #[test]
    fn only_accept_search_bracketed_by_generation_callbacks() {
        assert_eq!(measure(&Stream(true), || 42).unwrap().0, 42);
        assert!(measure(&Stream(false), || 42).is_err());
    }
}
