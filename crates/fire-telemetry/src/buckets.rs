// SPDX-License-Identifier: Apache-2.0
//! Fixed buckets and the quantiles read from them (spec F18, D-F18-3).
//!
//! A quantile read from buckets is the upper bound of the bucket it falls in, and says so
//! (`"from": "buckets"`). One that falls in the last bucket — everything above the last bound —
//! is given as the last bound: "at least this".

use fire_types::telemetry::{Buckets, QuantileSource, Quantiles};

/// Empty buckets for `bounds`: one count per bound and one for everything above.
pub fn empty(bounds: &[u64]) -> Buckets {
    Buckets(vec![0; bounds.len() + 1])
}

/// The index of the bucket `value` is counted in.
#[allow(clippy::cast_precision_loss)]
pub fn index(bounds: &[u64], value: f64) -> usize {
    bounds
        .iter()
        .position(|bound| value <= *bound as f64)
        .unwrap_or(bounds.len())
}

/// Counts `value` into `buckets`, which are of `bounds`.
pub fn count(buckets: &mut Buckets, bounds: &[u64], value: f64) {
    if buckets.0.len() != bounds.len() + 1 {
        *buckets = empty(bounds);
    }
    if let Some(slot) = buckets.0.get_mut(index(bounds, value)) {
        *slot += 1;
    }
}

/// Adds `more` into `into`. Buckets of another length are refused, never mixed.
pub fn add(into: &mut Buckets, more: &Buckets) {
    if into.0.is_empty() {
        into.0.clone_from(&more.0);
        return;
    }
    if into.0.len() != more.0.len() {
        return;
    }
    for (slot, extra) in into.0.iter_mut().zip(&more.0) {
        *slot += extra;
    }
}

/// How many values the buckets hold.
pub fn total(buckets: &Buckets) -> u64 {
    buckets.0.iter().sum()
}

/// The `q` quantile (0 < q ≤ 1), as the bound of the bucket it falls in. `None`: no value.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn quantile(bounds: &[u64], buckets: &Buckets, q: f64) -> Option<f64> {
    let all = total(buckets);
    if all == 0 || bounds.is_empty() {
        return None;
    }
    let rank = ((q * all as f64).ceil() as u64).clamp(1, all);
    let mut seen = 0;
    for (slot, counted) in buckets.0.iter().enumerate() {
        seen += counted;
        if seen >= rank {
            let bound = bounds.get(slot).or_else(|| bounds.last())?;
            return Some(*bound as f64);
        }
    }
    bounds.last().map(|bound| *bound as f64)
}

/// The median and, when `with_p95`, the 95th percentile. `None`: no value.
pub fn quantiles(bounds: &[u64], buckets: &Buckets, with_p95: bool) -> Option<Quantiles> {
    Some(Quantiles {
        p50: quantile(bounds, buckets, 0.5)?,
        p95: with_p95.then(|| quantile(bounds, buckets, 0.95)).flatten(),
        from: QuantileSource::Buckets,
    })
}

#[cfg(test)]
mod tests {
    use fire_types::telemetry::TIME_BUCKETS_MS;

    use super::*;

    #[test]
    fn values_fall_in_the_bucket_of_the_first_bound_they_do_not_exceed() {
        let bounds = &TIME_BUCKETS_MS;
        assert_eq!(index(bounds, 0.0), 0);
        assert_eq!(index(bounds, 25.0), 0);
        assert_eq!(index(bounds, 25.5), 1);
        assert_eq!(index(bounds, 30_000.0), 9);
        assert_eq!(
            index(bounds, 30_001.0),
            10,
            "everything above is the last bucket"
        );
    }

    #[test]
    fn a_quantile_is_the_bound_of_its_bucket() {
        let bounds = &TIME_BUCKETS_MS;
        let mut buckets = empty(bounds);
        for value in [10.0, 40.0, 40.0, 90.0, 2_000.0] {
            count(&mut buckets, bounds, value);
        }
        assert_eq!(quantile(bounds, &buckets, 0.5), Some(50.0));
        assert_eq!(quantile(bounds, &buckets, 0.95), Some(2_500.0));
        assert_eq!(quantile(bounds, &empty(bounds), 0.5), None);
        let mut above = empty(bounds);
        count(&mut above, bounds, 99_999.0);
        assert_eq!(quantile(bounds, &above, 0.5), Some(30_000.0));
    }
}
