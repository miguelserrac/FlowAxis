//! Constant-memory estimators.

use crate::special::t_975;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Welford's online mean and variance.
#[derive(Debug, Clone, Copy, Default)]
pub struct Welford {
    pub n: u64,
    pub mean: f64,
    m2: f64,
    pub min: f64,
    pub max: f64,
}

impl Welford {
    pub fn push(&mut self, x: f64) {
        self.n += 1;
        let d = x - self.mean;
        self.mean += d / self.n as f64;
        self.m2 += d * (x - self.mean);
        if self.n == 1 {
            (self.min, self.max) = (x, x);
        } else {
            self.min = self.min.min(x);
            self.max = self.max.max(x);
        }
    }
    pub fn variance(&self) -> f64 {
        if self.n > 1 {
            self.m2 / (self.n - 1) as f64
        } else {
            0.0
        }
    }
    /// Half-width of the 95% Student-t confidence interval of the mean.
    pub fn half_width(&self) -> f64 {
        if self.n > 1 {
            t_975((self.n - 1) as f64) * (self.variance() / self.n as f64).sqrt()
        } else {
            0.0
        }
    }
    pub fn estimate(&self) -> Estimate {
        let hw = self.half_width();
        Estimate {
            mean: self.mean,
            ci_low: self.mean - hw,
            ci_high: self.mean + hw,
            std_dev: self.variance().sqrt(),
            min: self.min,
            max: self.max,
            n: self.n as u32,
        }
    }
}

/// Mean across replications with its 95% confidence interval.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Estimate {
    pub mean: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub std_dev: f64,
    pub min: f64,
    pub max: f64,
    /// Replications that produced a value.
    pub n: u32,
}

const GAMMA_LN: f64 = 0.02; // bins grow 2% => about 1% relative error
const MIN_VALUE: f64 = 1e-3;
const BINS: usize = 1500; // covers 1 ms to about 3e8 years of simulated time

/// Quantile sketch with logarithmic bins: fixed memory, about 1% relative
/// error and order-independent merging.
#[derive(Debug, Clone)]
pub struct Sketch {
    zero: u64,
    bins: Box<[u32]>,
    pub count: u64,
}

impl Default for Sketch {
    fn default() -> Self {
        Self { zero: 0, bins: vec![0; BINS].into(), count: 0 }
    }
}

impl Sketch {
    #[inline]
    pub fn push(&mut self, x: f64) {
        self.count += 1;
        if x < MIN_VALUE {
            self.zero += 1;
        } else {
            let i = (libm::log(x / MIN_VALUE) / GAMMA_LN) as usize;
            self.bins[i.min(BINS - 1)] += 1;
        }
    }
    pub fn clear(&mut self) {
        self.zero = 0;
        self.count = 0;
        self.bins.fill(0);
    }
    pub fn merge(&mut self, o: &Sketch) {
        self.zero += o.zero;
        self.count += o.count;
        for (a, b) in self.bins.iter_mut().zip(o.bins.iter()) {
            *a = a.saturating_add(*b);
        }
    }
    fn edge(i: usize) -> f64 {
        MIN_VALUE * libm::exp(i as f64 * GAMMA_LN)
    }
    pub fn quantile(&self, q: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let rank = q * self.count as f64;
        let mut acc = self.zero as f64;
        if acc >= rank {
            return 0.0;
        }
        for (i, c) in self.bins.iter().enumerate() {
            let c = f64::from(*c);
            if c > 0.0 && acc + c >= rank {
                let f = (rank - acc) / c;
                return Self::edge(i) + f * (Self::edge(i + 1) - Self::edge(i));
            }
            acc += c;
        }
        Self::edge(BINS)
    }
    /// Fraction of observations at or below `x`.
    pub fn cdf(&self, x: f64) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        let mut acc = self.zero as f64;
        for (i, c) in self.bins.iter().enumerate() {
            let (a, b) = (Self::edge(i), Self::edge(i + 1));
            if b <= x {
                acc += f64::from(*c);
            } else {
                if x > a {
                    acc += f64::from(*c) * (x - a) / (b - a);
                }
                break;
            }
        }
        acc / self.count as f64
    }
    /// Re-bins into `n` equal-width bins between zero and the 99.5th percentile.
    pub fn histogram(&self, n: usize) -> Histogram {
        let hi = self.quantile(0.995);
        if self.count == 0 || hi <= 0.0 {
            let empty = self.count == 0;
            return Histogram { bin_width: 0.0, density: vec![if empty { 0.0 } else { 1.0 }], cdf: vec![if empty { 0.0 } else { 1.0 }], count: self.count };
        }
        let width = hi / n as f64;
        let cdf: Vec<f64> = (1..=n).map(|i| self.cdf(i as f64 * width)).collect();
        let mut prev = 0.0;
        let density = cdf
            .iter()
            .map(|c| {
                let d = c - prev;
                prev = *c;
                d
            })
            .collect();
        Histogram { bin_width: width, density, cdf, count: self.count }
    }
}

/// Equal-width histogram starting at zero, as fractions of all observations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Histogram {
    pub bin_width: f64,
    pub density: Vec<f64>,
    pub cdf: Vec<f64>,
    pub count: u64,
}

/// Linear-interpolated percentile of an unsorted slice (sorted in place).
pub fn percentile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    let p = q * (v.len() - 1) as f64;
    let (i, f) = (p.floor() as usize, p.fract());
    if i + 1 < v.len() {
        v[i] + f * (v[i + 1] - v[i])
    } else {
        v[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sketch_error_is_bounded() {
        let mut s = Sketch::default();
        for i in 1..=100_000 {
            s.push(f64::from(i) * 0.37);
        }
        for q in [0.5, 0.9, 0.95, 0.99] {
            let exact = q * 100_000.0 * 0.37;
            assert!((s.quantile(q) / exact - 1.0).abs() < 0.011, "q{q}");
            assert!((s.cdf(exact) - q).abs() < 0.01);
        }
        let h = s.histogram(50);
        assert!((h.density.iter().sum::<f64>() - 0.995).abs() < 0.002);
    }

    #[test]
    fn welford_matches_direct_formula() {
        let xs = [3.0, 7.0, 7.0, 19.0];
        let mut w = Welford::default();
        xs.iter().for_each(|x| w.push(*x));
        assert_eq!(w.mean, 9.0);
        assert!((w.variance() - 48.0).abs() < 1e-12);
        assert_eq!((w.min, w.max), (3.0, 19.0));
    }
}
