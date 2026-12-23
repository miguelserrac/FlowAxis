//! Compiled distributions: sampling, density, mean and quantiles.
//!
//! Transcendental functions come from `libm`, so a seed produces the same
//! stream on every platform.

use crate::model::Distribution;
use crate::rng::Stream;
use crate::special::{gamma_p, ln_gamma, norm_cdf, norm_ppf};
use serde::Serialize;

#[derive(Debug, Clone)]
pub enum Dist {
    Const(f64),
    Exp(f64),
    /// mean, sd, P(X <= 0) of the parent normal
    TruncNormal(f64, f64, f64),
    /// mu, sigma of the logarithm
    LogNormal(f64, f64),
    Weibull(f64, f64),
    Gamma(f64, f64),
    Triangular(f64, f64, f64),
    Uniform(f64, f64),
    /// values, cumulative probabilities, interpolate
    Empirical(Box<[f64]>, Box<[f64]>, bool),
}

/// Checks the parameters of a distribution.
pub fn check(d: &Distribution) -> Result<(), String> {
    let pos = |v: f64, n: &str| {
        if v.is_finite() && v > 0.0 {
            Ok(())
        } else {
            Err(format!("`{n}` must be a positive number"))
        }
    };
    let non_neg = |v: f64, n: &str| {
        if v.is_finite() && v >= 0.0 {
            Ok(())
        } else {
            Err(format!("`{n}` must be zero or a positive number"))
        }
    };
    match d {
        Distribution::Deterministic { value } => non_neg(*value, "value"),
        Distribution::Exponential { mean } => pos(*mean, "mean"),
        Distribution::TruncatedNormal { mean, std_dev } => {
            pos(*std_dev, "std_dev")?;
            if !mean.is_finite() || *mean < -4.0 * std_dev {
                return Err("`mean` is too far below zero for a truncated normal".into());
            }
            Ok(())
        }
        Distribution::Lognormal { mean, std_dev } => pos(*mean, "mean").and(pos(*std_dev, "std_dev")),
        Distribution::Weibull { shape, scale } | Distribution::Gamma { shape, scale } => {
            pos(*shape, "shape").and(pos(*scale, "scale"))
        }
        Distribution::Triangular { min, mode, max } => {
            non_neg(*min, "min")?;
            if !(min <= mode && mode <= max && min < max && max.is_finite()) {
                return Err("a triangular distribution needs min <= mode <= max and min < max".into());
            }
            Ok(())
        }
        Distribution::Uniform { min, max } => {
            non_neg(*min, "min")?;
            if !(min < max && max.is_finite()) {
                return Err("a uniform distribution needs min < max".into());
            }
            Ok(())
        }
        Distribution::Empirical { points, interpolate } => {
            if points.len() < if *interpolate { 2 } else { 1 } {
                return Err("an empirical distribution needs more points".into());
            }
            if points.iter().any(|p| !(p.value.is_finite() && p.value >= 0.0 && p.weight.is_finite() && p.weight >= 0.0)) {
                return Err("empirical values and weights must be zero or positive".into());
            }
            // The weight of the last point has no bin when interpolating.
            let mut sorted: Vec<_> = points.iter().collect();
            sorted.sort_by(|a, b| a.value.total_cmp(&b.value));
            let used = if *interpolate { sorted.len() - 1 } else { sorted.len() };
            if sorted[..used].iter().map(|p| p.weight).sum::<f64>() <= 0.0 {
                return Err("at least one empirical weight must be positive".into());
            }
            Ok(())
        }
    }
}

impl Dist {
    pub fn compile(d: &Distribution) -> Dist {
        match d {
            Distribution::Deterministic { value } => Dist::Const(*value),
            Distribution::Exponential { mean } => Dist::Exp(*mean),
            Distribution::TruncatedNormal { mean, std_dev } => {
                Dist::TruncNormal(*mean, *std_dev, norm_cdf(-mean / std_dev))
            }
            Distribution::Lognormal { mean, std_dev } => {
                let s2 = libm::log1p((std_dev / mean) * (std_dev / mean));
                Dist::LogNormal(libm::log(*mean) - 0.5 * s2, s2.sqrt())
            }
            Distribution::Weibull { shape, scale } => Dist::Weibull(*shape, *scale),
            Distribution::Gamma { shape, scale } => Dist::Gamma(*shape, *scale),
            Distribution::Triangular { min, mode, max } => Dist::Triangular(*min, *mode, *max),
            Distribution::Uniform { min, max } => Dist::Uniform(*min, *max),
            Distribution::Empirical { points, interpolate } => {
                let mut pts: Vec<(f64, f64)> = points.iter().map(|p| (p.value, p.weight)).collect();
                pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let used = if *interpolate { pts.len() - 1 } else { pts.len() };
                let total: f64 = pts[..used].iter().map(|p| p.1).sum();
                let mut acc = 0.0;
                let cum: Vec<f64> = pts[..used]
                    .iter()
                    .map(|p| {
                        acc += p.1 / total;
                        acc
                    })
                    .collect();
                Dist::Empirical(pts.iter().map(|p| p.0).collect(), cum.into(), *interpolate)
            }
        }
    }

    #[inline]
    pub fn sample(&self, r: &mut Stream) -> f64 {
        match self {
            Dist::Const(v) => *v,
            Dist::Exp(m) => r.exp(*m),
            Dist::Gamma(k, th) => th * sample_gamma(*k, r),
            _ => self.quantile(r.u01()),
        }
    }

    /// Inverse of the cumulative distribution function.
    pub fn quantile(&self, p: f64) -> f64 {
        let p = p.clamp(1e-15, 1.0 - 1e-15);
        match self {
            Dist::Const(v) => *v,
            Dist::Exp(m) => -m * libm::log1p(-p),
            Dist::TruncNormal(m, s, p0) => (m + s * norm_ppf(p0 + p * (1.0 - p0))).max(0.0),
            Dist::LogNormal(mu, s) => libm::exp(mu + s * norm_ppf(p)),
            Dist::Weibull(k, l) => l * libm::pow(-libm::log1p(-p), 1.0 / k),
            Dist::Gamma(k, th) => {
                // Bracket and bisect the regularised incomplete gamma function.
                let (mut lo, mut hi) = (0.0, k + 10.0 * k.sqrt() + 10.0);
                while gamma_p(*k, hi) < p {
                    hi *= 2.0;
                }
                for _ in 0..80 {
                    let mid = 0.5 * (lo + hi);
                    if gamma_p(*k, mid) < p {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                th * 0.5 * (lo + hi)
            }
            Dist::Triangular(a, c, b) => {
                let f = (c - a) / (b - a);
                if p < f {
                    a + (p * (b - a) * (c - a)).sqrt()
                } else {
                    b - ((1.0 - p) * (b - a) * (b - c)).sqrt()
                }
            }
            Dist::Uniform(a, b) => a + p * (b - a),
            Dist::Empirical(v, cum, interp) => {
                let i = cum.partition_point(|c| *c < p).min(cum.len() - 1);
                if *interp {
                    let prev = if i == 0 { 0.0 } else { cum[i - 1] };
                    let w = cum[i] - prev;
                    let f = if w > 0.0 { ((p - prev) / w).clamp(0.0, 1.0) } else { 0.0 };
                    v[i] + f * (v[i + 1] - v[i])
                } else {
                    v[i]
                }
            }
        }
    }

    pub fn mean(&self) -> f64 {
        match self {
            Dist::Const(v) => *v,
            Dist::Exp(m) => *m,
            Dist::TruncNormal(m, s, p0) => {
                let a = -m / s;
                m + s * libm::exp(-0.5 * a * a) / (2.0 * std::f64::consts::PI).sqrt() / (1.0 - p0)
            }
            Dist::LogNormal(mu, s) => libm::exp(mu + 0.5 * s * s),
            Dist::Weibull(k, l) => l * libm::exp(ln_gamma(1.0 + 1.0 / k)),
            Dist::Gamma(k, th) => k * th,
            Dist::Triangular(a, c, b) => (a + b + c) / 3.0,
            Dist::Uniform(a, b) => 0.5 * (a + b),
            Dist::Empirical(v, cum, interp) => {
                let mut prev = 0.0;
                let mut m = 0.0;
                for (i, c) in cum.iter().enumerate() {
                    let x = if *interp { 0.5 * (v[i] + v[i + 1]) } else { v[i] };
                    m += (c - prev) * x;
                    prev = *c;
                }
                m
            }
        }
    }

    pub fn std_dev(&self) -> f64 {
        let m = self.mean();
        let var = match self {
            Dist::Const(_) => 0.0,
            Dist::Exp(m) => m * m,
            Dist::TruncNormal(m, s, p0) => {
                let a = -m / s;
                let h = libm::exp(-0.5 * a * a) / (2.0 * std::f64::consts::PI).sqrt() / (1.0 - p0);
                s * s * (1.0 + a * h - h * h)
            }
            Dist::LogNormal(_, s) => m * m * libm::expm1(s * s),
            Dist::Weibull(k, l) => l * l * libm::exp(ln_gamma(1.0 + 2.0 / k)) - m * m,
            Dist::Gamma(k, th) => k * th * th,
            Dist::Triangular(a, c, b) => (a * a + b * b + c * c - a * b - a * c - b * c) / 18.0,
            Dist::Uniform(a, b) => (b - a) * (b - a) / 12.0,
            Dist::Empirical(v, cum, interp) => {
                let mut prev = 0.0;
                let mut second = 0.0;
                for (i, c) in cum.iter().enumerate() {
                    let square = if *interp { (v[i] * v[i] + v[i] * v[i + 1] + v[i + 1] * v[i + 1]) / 3.0 } else { v[i] * v[i] };
                    second += (c - prev) * square;
                    prev = *c;
                }
                second - m * m
            }
        };
        var.max(0.0).sqrt()
    }

    /// Cumulative distribution function.
    pub fn cdf(&self, x: f64) -> f64 {
        if x < 0.0 {
            return 0.0;
        }
        match self {
            Dist::Const(v) => f64::from(u8::from(x >= *v)),
            Dist::Exp(m) => -libm::expm1(-x / m),
            Dist::TruncNormal(m, s, p0) => ((norm_cdf((x - m) / s) - p0) / (1.0 - p0)).max(0.0),
            Dist::LogNormal(mu, s) => if x > 0.0 { norm_cdf((libm::log(x) - mu) / s) } else { 0.0 },
            Dist::Weibull(k, l) => -libm::expm1(-libm::pow(x / l, *k)),
            Dist::Gamma(k, th) => gamma_p(*k, x / th),
            Dist::Triangular(a, c, b) => {
                if x <= *a {
                    0.0
                } else if x < *c {
                    (x - a) * (x - a) / ((b - a) * (c - a))
                } else if x < *b {
                    1.0 - (b - x) * (b - x) / ((b - a) * (b - c))
                } else {
                    1.0
                }
            }
            Dist::Uniform(a, b) => ((x - a) / (b - a)).clamp(0.0, 1.0),
            Dist::Empirical(v, cum, interp) => {
                let i = v.partition_point(|a| *a <= x);
                if i == 0 {
                    return 0.0;
                }
                if !interp || i > cum.len() {
                    return cum[(i - 1).min(cum.len() - 1)];
                }
                let prev = if i == 1 { 0.0 } else { cum[i - 2] };
                prev + (cum[i - 1] - prev) * (x - v[i - 1]) / (v[i] - v[i - 1]).max(1e-12)
            }
        }
    }

    /// Probability density at `x` (probability mass for discrete tables).
    pub fn pdf(&self, x: f64) -> f64 {
        if x < 0.0 {
            return 0.0;
        }
        let phi = |z: f64| libm::exp(-0.5 * z * z) / (2.0 * std::f64::consts::PI).sqrt();
        match self {
            Dist::Const(_) => 0.0,
            Dist::Exp(m) => libm::exp(-x / m) / m,
            Dist::TruncNormal(m, s, p0) => phi((x - m) / s) / s / (1.0 - p0),
            Dist::LogNormal(mu, s) if x > 0.0 => phi((libm::log(x) - mu) / s) / (x * s),
            Dist::Weibull(k, l) if x > 0.0 => {
                let t = x / l;
                k / l * libm::pow(t, k - 1.0) * libm::exp(-libm::pow(t, *k))
            }
            Dist::Gamma(k, th) if x > 0.0 => {
                libm::exp((k - 1.0) * libm::log(x / th) - x / th - ln_gamma(*k)) / th
            }
            Dist::Triangular(a, c, b) => {
                if x < *a || x > *b {
                    0.0
                } else if x < *c {
                    2.0 * (x - a) / ((b - a) * (c - a))
                } else if c == b {
                    2.0 / (b - a)
                } else {
                    2.0 * (b - x) / ((b - a) * (b - c))
                }
            }
            Dist::Uniform(a, b) => {
                if x >= *a && x <= *b {
                    1.0 / (b - a)
                } else {
                    0.0
                }
            }
            Dist::Empirical(v, cum, true) => {
                let i = v.partition_point(|a| *a <= x);
                if i == 0 || i > cum.len() {
                    return 0.0;
                }
                let prev = if i == 1 { 0.0 } else { cum[i - 2] };
                (cum[i - 1] - prev) / (v[i] - v[i - 1]).max(1e-12)
            }
            _ => 0.0,
        }
    }
}

/// Marsaglia-Tsang squeeze method for a unit-scale gamma variate.
fn sample_gamma(k: f64, r: &mut Stream) -> f64 {
    if k < 1.0 {
        let u = r.u01();
        return sample_gamma(k + 1.0, r) * libm::pow(u, 1.0 / k);
    }
    let d = k - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    loop {
        let x = norm_ppf(r.u01());
        let v = 1.0 + c * x;
        if v <= 0.0 {
            continue;
        }
        let v = v * v * v;
        if libm::log(r.u01()) < 0.5 * x * x + d - d * v + d * libm::log(v) {
            return d * v;
        }
    }
}

/// Data for the density preview of a distribution.
#[derive(Debug, Clone, Serialize)]
pub struct DensityPreview {
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    /// `true` when `points` are probability masses instead of a curve.
    pub discrete: bool,
    pub points: Vec<(f64, f64)>,
}

pub fn density_preview(d: &Distribution, samples: usize) -> Result<DensityPreview, String> {
    check(d)?;
    let c = Dist::compile(d);
    let (discrete, points) = match &c {
        Dist::Const(v) => (true, vec![(*v, 1.0)]),
        Dist::Empirical(v, cum, false) => {
            let mut prev = 0.0;
            let pts = v
                .iter()
                .zip(cum.iter())
                .map(|(x, q)| {
                    let m = q - prev;
                    prev = *q;
                    (*x, m)
                })
                .collect();
            (true, pts)
        }
        _ => {
            let hi = match &c {
                Dist::Triangular(_, _, b) | Dist::Uniform(_, b) => *b * 1.05,
                Dist::Empirical(v, _, _) => v[v.len() - 1] * 1.05,
                _ => c.quantile(0.995),
            };
            let n = samples.clamp(16, 400);
            // Shapes below one diverge at zero: start slightly to the right.
            (false, (0..=n).map(|i| (i as f64 + 0.25) * hi / (n as f64 + 0.25)).map(|x| (x, c.pdf(x))).collect())
        }
    };
    Ok(DensityPreview { mean: c.mean(), p50: c.quantile(0.5), p95: c.quantile(0.95), discrete, points })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EmpiricalPoint;

    #[test]
    fn cumulative_quantile_and_moments_agree() {
        let point = |value, weight| EmpiricalPoint { value, weight };
        for d in [
            Distribution::Exponential { mean: 40.0 },
            Distribution::TruncatedNormal { mean: 20.0, std_dev: 15.0 },
            Distribution::Lognormal { mean: 30.0, std_dev: 12.0 },
            Distribution::Weibull { shape: 1.7, scale: 25.0 },
            Distribution::Gamma { shape: 2.4, scale: 9.0 },
            Distribution::Triangular { min: 5.0, mode: 9.0, max: 30.0 },
            Distribution::Uniform { min: 3.0, max: 11.0 },
            Distribution::Empirical { points: vec![point(1.0, 2.0), point(4.0, 1.0), point(9.0, 0.0)], interpolate: true },
        ] {
            let c = Dist::compile(&d);
            for p in [0.01, 0.2, 0.5, 0.8, 0.99] {
                assert!((c.cdf(c.quantile(p)) - p).abs() < 1e-6, "{d:?} at {p}");
            }
            // The mean of many quantiles is an integral over the distribution.
            let n = 200_000;
            let xs = (0..n).map(|i| c.quantile((f64::from(i) + 0.5) / f64::from(n)));
            let (s, s2) = xs.fold((0.0, 0.0), |a, x| (a.0 + x, a.1 + x * x));
            let (m, s2) = (s / f64::from(n), s2 / f64::from(n));
            assert!((c.mean() - m).abs() < 1e-3 * m, "{d:?} mean");
            assert!((c.std_dev() - (s2 - m * m).sqrt()).abs() < 3e-3 * m, "{d:?} deviation");
        }
    }
}
