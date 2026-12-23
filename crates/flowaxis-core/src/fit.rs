//! Fits distributions to observed times.
//!
//! Parameters are maximum-likelihood estimates. The Kolmogorov-Smirnov and
//! Anderson-Darling tests take their p-values from a parametric bootstrap,
//! because the published tables assume parameters known in advance and would
//! accept almost anything once they come from the same data.

use crate::dist::{check, Dist};
use crate::model::{Distribution, EmpiricalPoint};
use crate::rng::{Lane, Stream};
use crate::special::{digamma, trigamma};
use crate::stats::percentile;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MIN_SAMPLES: usize = 5;
pub const MAX_SAMPLES: usize = 100_000;
/// With fewer data the tests hardly reject anything.
const FEW: usize = 30;
/// Simulated samples per test, and their largest size.
const RESAMPLES: u32 = 299;
const RESAMPLE_SIZE: usize = 2_000;
/// Values used by the numerical fits and by the charts.
const THINNED: usize = 2_000;
const CURVE: usize = 120;
const QQ: usize = 100;
/// Significance of the tests.
pub const ALPHA: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// No test finds a difference between the data and the distribution.
    Compatible,
    /// At least one test rules the distribution out.
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    pub distribution: Distribution,
    pub log_likelihood: f64,
    /// Akaike criterion: lower is better.
    pub aic: f64,
    /// Kolmogorov-Smirnov: largest distance between both distributions.
    pub ks: f64,
    pub ks_p: f64,
    /// Anderson-Darling: total distance, with more weight in the tails.
    pub ad: f64,
    pub ad_p: f64,
    pub verdict: Verdict,
    /// Density along `FitReport::curve_x`.
    pub density: Vec<f64>,
    /// Theoretical quantiles that match `FitReport::observed`.
    pub quantiles: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Note {
    /// So few data that not being rejected means little.
    FewData,
    /// Many repeated values: the times seem rounded, which tests detect.
    Rounded,
    /// Values equal to zero rule out several distributions.
    Zeros,
    /// Every distribution is rejected: the table of the data is safer.
    NoneFits,
    /// Every value is the same.
    Constant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FitReport {
    pub count: usize,
    pub mean: f64,
    pub std_dev: f64,
    pub min: f64,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
    /// Compatible ones first, each group by the Akaike criterion.
    pub candidates: Vec<Candidate>,
    /// Table with the shape of the data, always valid.
    pub empirical: Distribution,
    pub notes: Vec<Note>,
    /// Density of the data in equal bins from `bin_start`.
    pub bin_start: f64,
    pub bin_width: f64,
    pub bins: Vec<f64>,
    pub curve_x: Vec<f64>,
    /// Quantiles of the data for the Q-Q chart.
    pub observed: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Exponential,
    Lognormal,
    Gamma,
    Weibull,
    Normal,
    Triangular,
    Uniform,
}

const FAMILIES: [Family; 7] =
    [Family::Exponential, Family::Lognormal, Family::Gamma, Family::Weibull, Family::Normal, Family::Triangular, Family::Uniform];

impl Family {
    fn parameters(self) -> f64 {
        match self {
            Family::Exponential => 1.0,
            Family::Triangular => 3.0,
            _ => 2.0,
        }
    }
    fn needs_positive(self) -> bool {
        matches!(self, Family::Lognormal | Family::Gamma | Family::Weibull)
    }
}

/// Minimum of a function of a few variables (Nelder and Mead).
fn minimize<const N: usize>(f: impl Fn([f64; N]) -> f64, start: [f64; N], step: [f64; N]) -> [f64; N] {
    let at = |p: [f64; N]| {
        let v = f(p);
        (if v.is_finite() { v } else { f64::MAX }, p)
    };
    let mut s = vec![at(start)];
    for i in 0..N {
        let mut p = start;
        p[i] += step[i];
        s.push(at(p));
    }
    for _ in 0..200 {
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (best, worst) = (s[0], s[N]);
        if (worst.0 - best.0).abs() <= 1e-10 * (best.0.abs() + 1e-10) {
            break;
        }
        let mid: [f64; N] = std::array::from_fn(|k| s[..N].iter().map(|p| p.1[k]).sum::<f64>() / N as f64);
        let along = |t: f64| at(std::array::from_fn(|k| mid[k] + t * (worst.1[k] - mid[k])));
        let mirror = along(-1.0);
        if mirror.0 < best.0 {
            let far = along(-2.0);
            s[N] = if far.0 < mirror.0 { far } else { mirror };
        } else if mirror.0 < s[N - 1].0 {
            s[N] = mirror;
        } else {
            let inner = along(if mirror.0 < worst.0 { -0.5 } else { 0.5 });
            if inner.0 < worst.0.min(mirror.0) {
                s[N] = inner;
            } else {
                for p in &mut s[1..] {
                    *p = at(std::array::from_fn(|k| 0.5 * (best.1[k] + p.1[k])));
                }
            }
        }
    }
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    s[0].1
}

/// Shape of a gamma from `ln(mean) - mean(ln)`.
fn gamma_shape(s: f64) -> f64 {
    let mut k = (3.0 - s + ((s - 3.0) * (s - 3.0) + 24.0 * s).sqrt()) / (12.0 * s);
    for _ in 0..30 {
        let step = (libm::log(k) - digamma(k) - s) / (1.0 / k - trigamma(k));
        let next = (k - step).max(k * 0.1);
        let done = (next - k).abs() < 1e-10 * k;
        k = next;
        if done {
            break;
        }
    }
    k
}

/// Shape of a Weibull: root of its likelihood equation.
fn weibull_shape(logs: &[f64], mean_log: f64) -> f64 {
    let top = logs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let g = |k: f64| {
        let (mut a, mut b) = (0.0, 0.0);
        for l in logs {
            let w = libm::exp(k * (l - top));
            a += w * l;
            b += w;
        }
        a / b - 1.0 / k - mean_log
    };
    let (mut lo, mut hi) = (1e-3, 1.0);
    while g(hi) < 0.0 && hi < 1e4 {
        lo = hi;
        hi *= 2.0;
    }
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if g(mid) < 0.0 { lo = mid } else { hi = mid }
        if hi - lo < 1e-9 * hi {
            break;
        }
    }
    0.5 * (lo + hi)
}

/// Evenly spaced order statistics of a sorted sample.
fn thin(x: &[f64], n: usize) -> Vec<f64> {
    if x.len() <= n {
        return x.to_vec();
    }
    (0..n).map(|i| x[((i as f64 + 0.5) / n as f64 * x.len() as f64) as usize]).collect()
}

/// Estimates the parameters of a family from sorted data.
fn estimate(family: Family, x: &[f64]) -> Option<Distribution> {
    let n = x.len() as f64;
    let mean = x.iter().sum::<f64>() / n;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n;
    let (min, max) = (x[0], x[x.len() - 1]);
    if family.needs_positive() && min <= 0.0 {
        return None;
    }
    let logs = || -> Vec<f64> { x.iter().map(|v| libm::log(*v)).collect() };
    let d = match family {
        Family::Exponential => Distribution::Exponential { mean },
        Family::Lognormal => {
            let l = logs();
            let mu = l.iter().sum::<f64>() / n;
            let s2 = l.iter().map(|v| (v - mu) * (v - mu)).sum::<f64>() / n;
            let m = libm::exp(mu + 0.5 * s2);
            Distribution::Lognormal { mean: m, std_dev: m * libm::expm1(s2).sqrt() }
        }
        Family::Gamma => {
            let s = libm::log(mean) - logs().iter().sum::<f64>() / n;
            let shape = gamma_shape(s.max(1e-9));
            Distribution::Gamma { shape, scale: mean / shape }
        }
        Family::Weibull => {
            let l = logs();
            let shape = weibull_shape(&l, l.iter().sum::<f64>() / n);
            let top = l[l.len() - 1];
            let power = l.iter().map(|v| libm::exp(shape * (v - top))).sum::<f64>() / n;
            Distribution::Weibull { shape, scale: libm::exp(top + libm::log(power) / shape) }
        }
        Family::Normal => {
            // The likelihood only depends on the first two moments.
            let cost = |p: [f64; 2]| {
                let (m, s) = (p[0], libm::exp(p[1]));
                let z = (var + (mean - m) * (mean - m)) / (2.0 * s * s);
                if m < -3.9 * s { f64::MAX } else { p[1] + z + libm::log(crate::special::norm_cdf(m / s)) }
            };
            let sd = var.sqrt().max(1e-9);
            let p = minimize(cost, [mean, libm::log(sd)], [-0.3 * sd, 0.2]);
            Distribution::TruncatedNormal { mean: p[0], std_dev: libm::exp(p[1]) }
        }
        Family::Uniform => {
            // The extremes of a sample fall short of those of its origin.
            let gap = (max - min) / (n - 1.0);
            Distribution::Uniform { min: (min - gap).max(0.0), max: max + gap }
        }
        Family::Triangular => {
            let x = thin(x, THINNED);
            let range = (max - min).max(1e-9);
            let shape = |p: [f64; 3]| {
                let (a, b) = ((min - range * libm::exp(p[0])).max(0.0), max + range * libm::exp(p[1]));
                (a, a + (b - a) / (1.0 + libm::exp(-p[2])), b)
            };
            let cost = |p: [f64; 3]| {
                let (a, c, b) = shape(p);
                let d = Dist::Triangular(a, c, b);
                -x.iter().map(|v| libm::log(d.pdf(*v).max(1e-300))).sum::<f64>()
            };
            let mode = ((3.0 * mean - min - max - min) / range).clamp(0.05, 0.95);
            let p = minimize(cost, [-2.5, -2.5, libm::log(mode / (1.0 - mode))], [0.7, 0.7, 0.5]);
            let (a, c, b) = shape(p);
            Distribution::Triangular { min: a, mode: c, max: b }
        }
    };
    check(&d).ok().map(|()| d)
}

/// Kolmogorov-Smirnov and Anderson-Darling statistics of sorted data.
fn distances(d: &Dist, x: &[f64]) -> (f64, f64) {
    let n = x.len() as f64;
    let f: Vec<f64> = x.iter().map(|v| d.cdf(*v)).collect();
    let (mut ks, mut ad) = (0.0f64, 0.0);
    for (i, p) in f.iter().enumerate() {
        let i_ = i as f64;
        ks = ks.max((i_ + 1.0) / n - p).max(p - i_ / n);
        let q = 1.0 - f[f.len() - 1 - i];
        ad += (2.0 * i_ + 1.0) * (libm::log(p.max(1e-12)) + libm::log(q.max(1e-12)));
    }
    (ks, -n - ad / n)
}

fn assess(family: Family, x: &[f64], curve: &[f64], probs: &[f64]) -> Option<Candidate> {
    let distribution = estimate(family, x)?;
    let d = Dist::compile(&distribution);
    let (ks, ad) = distances(&d, x);
    // Both statistics, scaled by the size, keep their distribution in large
    // samples: there is no need to simulate more data than these.
    let size = x.len().min(RESAMPLE_SIZE);
    let scaled = |ks: f64, n: usize| ks * (n as f64).sqrt();
    let runs: Vec<(f64, f64)> = (0..RESAMPLES)
        .into_par_iter()
        .filter_map(|k| {
            let mut r = Stream::new(0xF17, k, family as u64 + 1, Lane::Main);
            let mut y: Vec<f64> = (0..size).map(|_| d.sample(&mut r)).collect();
            y.sort_by(f64::total_cmp);
            let e = Dist::compile(&estimate(family, &y)?);
            let (ks, ad) = distances(&e, &y);
            Some((scaled(ks, size), ad))
        })
        .collect();
    let p = |mine: f64, of: fn(&(f64, f64)) -> f64| (1 + runs.iter().filter(|r| of(r) >= mine).count()) as f64 / (runs.len() + 1) as f64;
    let (ks_p, ad_p) = (p(scaled(ks, x.len()), |r| r.0), p(ad, |r| r.1));
    let log_likelihood: f64 = x.iter().map(|v| libm::log(d.pdf(*v).max(1e-300))).sum();
    Some(Candidate {
        log_likelihood,
        aic: 2.0 * family.parameters() - 2.0 * log_likelihood,
        ks,
        ks_p,
        ad,
        ad_p,
        verdict: if ks_p < ALPHA || ad_p < ALPHA { Verdict::Rejected } else { Verdict::Compatible },
        density: curve.iter().map(|v| d.pdf(*v)).collect(),
        quantiles: probs.iter().map(|p| d.quantile(*p)).collect(),
        distribution,
    })
}

/// Table whose bins hold the same share of the data, and less in the tails,
/// where the values are far apart.
pub fn empirical(sorted: &[f64]) -> Distribution {
    let n = sorted.len();
    let bins = (n as f64).sqrt().ceil().clamp(4.0, 30.0) as usize;
    let mut at: Vec<usize> = (0..=bins).map(|i| (i * (n - 1)) / bins).collect();
    let mut tail = n / bins / 2;
    while tail >= 2 {
        at.extend([tail, n - 1 - tail]);
        tail /= 2;
    }
    at.sort_unstable();
    let mut cuts: Vec<f64> = at.iter().map(|i| sorted[*i]).collect();
    cuts.dedup();
    if cuts.len() < 2 {
        return Distribution::Empirical { points: vec![EmpiricalPoint { value: sorted[0], weight: 1.0 }], interpolate: false };
    }
    let below = |v: f64| sorted.partition_point(|x| *x < v);
    let points = cuts
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let end = cuts.get(i + 1).map_or(n, |next| if i + 2 == cuts.len() { n } else { below(*next) });
            let weight = if i + 1 == cuts.len() { 0.0 } else { (end - below(*v)) as f64 };
            EmpiricalPoint { value: *v, weight }
        })
        .collect();
    Distribution::Empirical { points, interpolate: true }
}

/// Fits every distribution to a list of times and tests each of them.
pub fn fit(samples: &[f64]) -> Result<FitReport, String> {
    if samples.len() < MIN_SAMPLES {
        return Err(format!("at least {MIN_SAMPLES} values are needed"));
    }
    if samples.len() > MAX_SAMPLES {
        return Err(format!("at most {MAX_SAMPLES} values are accepted"));
    }
    if let Some(i) = samples.iter().position(|v| !(v.is_finite() && *v >= 0.0)) {
        return Err(format!("value {} is not a time: it must be zero or a positive number", i + 1));
    }
    let mut x = samples.to_vec();
    x.sort_by(f64::total_cmp);
    let n = x.len();
    let (min, max) = (x[0], x[n - 1]);
    let mean = x.iter().sum::<f64>() / n as f64;
    let std_dev = (x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1) as f64).sqrt();
    let quantile = |p: f64| percentile(&mut x.clone(), p);
    let mut report = FitReport {
        count: n,
        mean,
        std_dev,
        min,
        p50: quantile(0.5),
        p95: quantile(0.95),
        max,
        candidates: Vec::new(),
        empirical: empirical(&x),
        notes: Vec::new(),
        bin_start: min,
        bin_width: 0.0,
        bins: Vec::new(),
        curve_x: Vec::new(),
        observed: Vec::new(),
    };
    if max - min <= 1e-9 * max.max(1.0) {
        report.notes.push(Note::Constant);
        return Ok(report);
    }
    // Freedman-Diaconis bins. Only values far beyond the rest are left out of the picture.
    let bulk = quantile(0.995).max(min + 1e-9);
    let (lo, hi) = (if min < 0.25 * max { 0.0 } else { min }, if max <= 2.0 * bulk { max } else { bulk });
    let ideal = 2.0 * (quantile(0.75) - quantile(0.25)) / (n as f64).cbrt();
    let count = if ideal > 0.0 { ((hi - lo) / ideal).ceil().clamp(8.0, 60.0) } else { 30.0 };
    report.bin_start = lo;
    report.bin_width = (hi - lo) / count;
    let mut bins = vec![0.0; count as usize];
    for v in x.iter().filter(|v| **v <= hi) {
        bins[(((v - lo) / report.bin_width) as usize).min(count as usize - 1)] += 1.0 / (n as f64 * report.bin_width);
    }
    report.bins = bins;
    report.curve_x = (0..=CURVE).map(|i| lo + (hi - lo) * (i as f64 + 0.25) / (CURVE as f64 + 0.25)).collect();
    let q = n.min(QQ);
    let probs: Vec<f64> = (0..q).map(|i| (i as f64 + 0.5) / q as f64).collect();
    report.observed = probs.iter().map(|p| x[((p * n as f64) as usize).min(n - 1)]).collect();

    let mut found: Vec<Candidate> = FAMILIES.iter().filter_map(|f| assess(*f, &x, &report.curve_x, &probs)).collect();
    found.sort_by_key(|c| (c.verdict == Verdict::Rejected, ordered_float::OrderedFloat(c.aic)));
    let mut distinct = x.clone();
    distinct.dedup();
    if n < FEW {
        report.notes.push(Note::FewData);
    }
    if distinct.len() * 2 < n {
        report.notes.push(Note::Rounded);
    }
    if min <= 0.0 {
        report.notes.push(Note::Zeros);
    }
    if found.iter().all(|c| c.verdict == Verdict::Rejected) {
        report.notes.push(Note::NoneFits);
    }
    report.candidates = found;
    Ok(report)
}
