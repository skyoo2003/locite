// SPDX-License-Identifier: GPL-3.0-or-later
//! The numbers of one eval run.

/// Nearest-rank percentile of an unsorted sample. None when the sample is empty.
pub fn percentile(v: &mut [f64], p: f64) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let rank = (p * v.len() as f64).ceil() as usize;
    v.get(rank.saturating_sub(1)).copied()
}

/// p50 and p95 of `n` samples: milliseconds, or tokens and tokens per second in the answer eval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Latency {
    pub p50: f64,
    pub p95: f64,
    pub n: usize,
}

impl Latency {
    pub fn of(v: &mut [f64]) -> Option<Self> {
        Some(Self {
            p50: percentile(v, 0.5)?,
            p95: percentile(v, 0.95)?,
            n: v.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percentile_is_the_nearest_rank_and_an_empty_sample_has_none() {
        let mut v: Vec<f64> = (1..=20).rev().map(f64::from).collect();
        assert_eq!(percentile(&mut v, 0.5), Some(10.0));
        assert_eq!(percentile(&mut v, 0.95), Some(19.0));
        assert_eq!(percentile(&mut v, 1.0), Some(20.0));
        assert_eq!(percentile(&mut [7.0], 0.5), Some(7.0));
        assert_eq!(percentile(&mut [], 0.5), None);
        let of_two = Latency {
            p50: 1.0,
            p95: 3.0,
            n: 2,
        };
        assert_eq!(Latency::of(&mut [3.0, 1.0]), Some(of_two));
        assert_eq!(Latency::of(&mut []), None);
    }
}
