use std::f64::consts::{LN_10, PI};

use super::error::MathError;

const MAX_EXACT_LOG10: f64 = 300.0;
const MIN_EXACT_LOG10: f64 = -300.0;
const SCI_ADD_PRECISION_CUTOFF: f64 = -16.0;
const MAX_EXACT_FACTORIAL: f64 = 170.0;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AngleUnit {
    #[default]
    Rad,
    Deg,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Number {
    Exact(f64),
    Sci { sign: i8, log10: f64 },
}

impl Number {
    pub fn zero() -> Self {
        Number::Exact(0.0)
    }

    pub fn from_f64(v: f64) -> Result<Self, MathError> {
        if v.is_nan() {
            return Err(MathError::DomainError(
                "result is undefined (NaN)".to_string(),
            ));
        }
        if !v.is_finite() {
            return Err(MathError::Overflow);
        }
        if v == 0.0 {
            Ok(Number::Exact(0.0))
        } else {
            Ok(Number::Exact(v))
        }
    }

    pub fn from_sci(sign: i8, log10: f64) -> Result<Self, MathError> {
        if sign == 0 {
            return Ok(Number::zero());
        }
        if log10.is_nan() {
            return Err(MathError::DomainError(
                "result is undefined (NaN)".to_string(),
            ));
        }
        if !log10.is_finite() {
            return if log10.is_sign_negative() {
                Ok(Number::zero())
            } else {
                Err(MathError::Overflow)
            };
        }
        let norm_sign = if sign < 0 { -1 } else { 1 };
        if (MIN_EXACT_LOG10..=MAX_EXACT_LOG10).contains(&log10) {
            let v = (norm_sign as f64) * 10_f64.powf(log10);
            if v.is_finite() && v != 0.0 {
                return Ok(Number::Exact(v));
            }
        }
        Ok(Number::Sci {
            sign: norm_sign,
            log10,
        })
    }

    pub fn to_f64(&self) -> Option<f64> {
        match *self {
            Number::Exact(v) => Some(v),
            Number::Sci { sign, log10 } => {
                if log10 > 308.0 {
                    None
                } else if log10 < -324.0 {
                    Some(0.0)
                } else {
                    let v = (sign as f64) * 10_f64.powf(log10);
                    if v.is_finite() {
                        Some(v)
                    } else {
                        None
                    }
                }
            }
        }
    }

    pub fn is_zero(&self) -> bool {
        match *self {
            Number::Exact(v) => v == 0.0,
            Number::Sci { sign, .. } => sign == 0,
        }
    }

    fn as_sci_parts(&self) -> Option<(i8, f64)> {
        match *self {
            Number::Exact(v) => {
                if v == 0.0 {
                    None
                } else {
                    let sign = if v < 0.0 { -1 } else { 1 };
                    Some((sign, v.abs().log10()))
                }
            }
            Number::Sci { sign, log10 } => {
                if sign == 0 {
                    None
                } else {
                    Some((if sign < 0 { -1 } else { 1 }, log10))
                }
            }
        }
    }

    fn require_f64(&self, context: &str) -> Result<f64, MathError> {
        self.to_f64()
            .ok_or_else(|| MathError::DomainError(format!("value out of range for {context}")))
    }

    pub fn neg(&self) -> Self {
        match *self {
            Number::Exact(v) => Number::Exact(if v == 0.0 { 0.0 } else { -v }),
            Number::Sci { sign, log10 } => Number::Sci { sign: -sign, log10 },
        }
    }

    pub fn abs(&self) -> Self {
        match *self {
            Number::Exact(v) => Number::Exact(v.abs()),
            Number::Sci { log10, .. } => Number::Sci { sign: 1, log10 },
        }
    }

    pub fn add(&self, rhs: &Self) -> Result<Self, MathError> {
        if self.is_zero() {
            return Ok(*rhs);
        }
        if rhs.is_zero() {
            return Ok(*self);
        }
        if let (Number::Exact(a), Number::Exact(b)) = (*self, *rhs) {
            let sum = a + b;
            if sum.is_finite() {
                return Self::from_f64(sum);
            }
        }

        let Some((s1, l1)) = self.as_sci_parts() else {
            return Ok(*rhs);
        };
        let Some((s2, l2)) = rhs.as_sci_parts() else {
            return Ok(*self);
        };
        let ((big_s, big_l), (small_s, small_l)) = if l1 >= l2 {
            ((s1, l1), (s2, l2))
        } else {
            ((s2, l2), (s1, l1))
        };

        let diff = small_l - big_l;
        if diff < SCI_ADD_PRECISION_CUTOFF {
            return Self::from_sci(big_s, big_l);
        }

        if big_s == small_s {
            let new_log10 = big_l + (1.0 + 10_f64.powf(diff)).log10();
            Self::from_sci(big_s, new_log10)
        } else {
            let factor = 1.0 - 10_f64.powf(diff);
            if factor <= 0.0 || factor < 1e-15 {
                Ok(Number::zero())
            } else {
                Self::from_sci(big_s, big_l + factor.log10())
            }
        }
    }

    pub fn sub(&self, rhs: &Self) -> Result<Self, MathError> {
        self.add(&rhs.neg())
    }

    pub fn mul(&self, rhs: &Self) -> Result<Self, MathError> {
        if self.is_zero() || rhs.is_zero() {
            return Ok(Number::zero());
        }
        if let (Number::Exact(a), Number::Exact(b)) = (*self, *rhs) {
            let prod = a * b;
            if prod.is_finite() && prod != 0.0 {
                return Ok(Number::Exact(prod));
            }
        }
        let Some((s1, l1)) = self.as_sci_parts() else {
            return Ok(Number::zero());
        };
        let Some((s2, l2)) = rhs.as_sci_parts() else {
            return Ok(Number::zero());
        };
        Self::from_sci(s1 * s2, l1 + l2)
    }

    pub fn div(&self, rhs: &Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivisionByZero);
        }
        if self.is_zero() {
            return Ok(Number::zero());
        }
        if let (Number::Exact(a), Number::Exact(b)) = (*self, *rhs) {
            let quot = a / b;
            if quot.is_finite() && quot != 0.0 {
                return Ok(Number::Exact(quot));
            }
        }
        let Some((s1, l1)) = self.as_sci_parts() else {
            return Ok(Number::zero());
        };
        let Some((s2, l2)) = rhs.as_sci_parts() else {
            return Err(MathError::DivisionByZero);
        };
        Self::from_sci(s1 * s2, l1 - l2)
    }

    pub fn rem(&self, rhs: &Self) -> Result<Self, MathError> {
        if rhs.is_zero() {
            return Err(MathError::DivisionByZero);
        }
        let a = self.require_f64("modulo")?;
        let b = rhs.require_f64("modulo")?;
        Self::from_f64(a % b)
    }

    pub fn pow(&self, exp: &Self) -> Result<Self, MathError> {
        if exp.is_zero() {
            return Ok(Number::Exact(1.0));
        }
        if self.is_zero() {
            let neg = match *exp {
                Number::Exact(e) => e < 0.0,
                Number::Sci { sign, .. } => sign < 0,
            };
            return if neg {
                Err(MathError::DivisionByZero)
            } else {
                Ok(Number::zero())
            };
        }

        match (*self, *exp) {
            (Number::Exact(b), Number::Exact(e)) => {
                let r = b.powf(e);
                if r.is_finite() {
                    return Self::from_f64(r);
                }
                if b < 0.0 {
                    if !is_integer_like(e) {
                        return Err(MathError::DomainError(
                            "negative base with non-integer exponent".to_string(),
                        ));
                    }
                    let sign = if is_odd_integer(e) { -1 } else { 1 };
                    Self::from_sci(sign, e * b.abs().log10())
                } else {
                    Self::from_sci(1, e * b.log10())
                }
            }
            (Number::Sci { sign, log10 }, exp_num) => {
                let e = exp_num.require_f64("exponent")?;
                let out_sign = if sign < 0 {
                    if !is_integer_like(e) {
                        return Err(MathError::DomainError(
                            "negative base with non-integer exponent".to_string(),
                        ));
                    }
                    if is_odd_integer(e) {
                        -1
                    } else {
                        1
                    }
                } else {
                    1
                };
                Self::from_sci(out_sign, e * log10)
            }
            (
                Number::Exact(b),
                Number::Sci {
                    sign: exp_sign,
                    log10,
                },
            ) => {
                if (b - 1.0).abs() == 0.0 {
                    return Ok(Number::Exact(1.0));
                }
                if b == 0.0 {
                    return if exp_sign > 0 {
                        Ok(Number::zero())
                    } else {
                        Err(MathError::DivisionByZero)
                    };
                }
                if log10 < -16.0 {
                    return if b > 0.0 {
                        Ok(Number::Exact(1.0))
                    } else {
                        Err(MathError::DomainError(
                            "negative base with non-integer exponent".to_string(),
                        ))
                    };
                }
                let abs_b = b.abs();
                if (abs_b - 1.0).abs() == 0.0 {
                    // b == -1.0 with large |exp|: exact parity is unrepresentable in log10 space
                    return Err(MathError::DomainError(
                        "exponent too large for negative unit base".to_string(),
                    ));
                }
                if exp_sign > 0 {
                    if abs_b > 1.0 {
                        Err(MathError::Overflow)
                    } else {
                        Ok(Number::zero())
                    }
                } else if abs_b > 1.0 {
                    Ok(Number::zero())
                } else {
                    Err(MathError::Overflow)
                }
            }
        }
    }

    pub fn factorial(&self) -> Result<Self, MathError> {
        match *self {
            Number::Sci { sign, .. } => {
                if sign < 0 {
                    Err(MathError::DomainError(
                        "factorial is undefined for negative numbers".to_string(),
                    ))
                } else {
                    Err(MathError::Overflow)
                }
            }
            Number::Exact(v) => {
                if !v.is_finite() {
                    return Err(MathError::Overflow);
                }
                if v < 0.0 {
                    return Err(MathError::DomainError(
                        "factorial is undefined for negative numbers".to_string(),
                    ));
                }
                if (v - v.round()).abs() > 1e-9 {
                    return Err(MathError::DomainError(
                        "factorial requires a non-negative integer".to_string(),
                    ));
                }
                let n = v.round();
                if n <= 1.0 {
                    return Ok(Number::Exact(1.0));
                }
                if n <= MAX_EXACT_FACTORIAL {
                    let mut acc = 1.0_f64;
                    let limit = n as u64;
                    for i in 2..=limit {
                        acc *= i as f64;
                    }
                    Self::from_f64(acc)
                } else {
                    // Stirling's approximation in log10 space: O(1) time and memory
                    let log10 = n * (n.ln() - 1.0) / LN_10
                        + 0.5 * (2.0 * PI * n).log10()
                        + (1.0 + 1.0 / (12.0 * n)).log10();
                    Self::from_sci(1, log10)
                }
            }
        }
    }

    pub fn sqrt(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => {
                if v < 0.0 {
                    Err(MathError::DomainError(
                        "square root of negative number".to_string(),
                    ))
                } else {
                    Self::from_f64(v.sqrt())
                }
            }
            Number::Sci { sign, log10 } => {
                if sign < 0 {
                    Err(MathError::DomainError(
                        "square root of negative number".to_string(),
                    ))
                } else {
                    Self::from_sci(1, log10 * 0.5)
                }
            }
        }
    }

    pub fn cbrt(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => Self::from_f64(v.cbrt()),
            Number::Sci { sign, log10 } => Self::from_sci(sign, log10 / 3.0),
        }
    }

    pub fn floor(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => Self::from_f64(v.floor()),
            sci @ Number::Sci { .. } => Ok(sci),
        }
    }

    pub fn ceil(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => Self::from_f64(v.ceil()),
            sci @ Number::Sci { .. } => Ok(sci),
        }
    }

    pub fn round(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => Self::from_f64(v.round()),
            sci @ Number::Sci { .. } => Ok(sci),
        }
    }

    pub fn ln(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => {
                if v <= 0.0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(v.ln())
                }
            }
            Number::Sci { sign, log10 } => {
                if sign <= 0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(log10 * LN_10)
                }
            }
        }
    }

    pub fn log10(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => {
                if v <= 0.0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(v.log10())
                }
            }
            Number::Sci { sign, log10 } => {
                if sign <= 0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(log10)
                }
            }
        }
    }

    pub fn log2(&self) -> Result<Self, MathError> {
        match *self {
            Number::Exact(v) => {
                if v <= 0.0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(v.log2())
                }
            }
            Number::Sci { sign, log10 } => {
                if sign <= 0 {
                    Err(MathError::DomainError(
                        "logarithm requires a positive number".to_string(),
                    ))
                } else {
                    Self::from_f64(log10 * std::f64::consts::LOG2_10)
                }
            }
        }
    }

    pub fn exp(&self) -> Result<Self, MathError> {
        let v = self.require_f64("exp")?;
        let r = v.exp();
        if r.is_finite() {
            Self::from_f64(r)
        } else {
            Self::from_sci(1, v / LN_10)
        }
    }

    pub fn sin(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("sin")?;
        match unit {
            AngleUnit::Rad => Self::from_f64(v.sin()),
            AngleUnit::Deg => {
                let rem = v.rem_euclid(360.0);
                if approx_eq(rem, 0.0) || approx_eq(rem, 180.0) || approx_eq(rem, 360.0) {
                    return Ok(Number::zero());
                }
                if approx_eq(rem, 90.0) {
                    return Ok(Number::Exact(1.0));
                }
                if approx_eq(rem, 270.0) {
                    return Ok(Number::Exact(-1.0));
                }
                Self::from_f64(v.to_radians().sin())
            }
        }
    }

    pub fn cos(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("cos")?;
        match unit {
            AngleUnit::Rad => Self::from_f64(v.cos()),
            AngleUnit::Deg => {
                let rem = v.rem_euclid(360.0);
                if approx_eq(rem, 90.0) || approx_eq(rem, 270.0) {
                    return Ok(Number::zero());
                }
                if approx_eq(rem, 0.0) || approx_eq(rem, 360.0) {
                    return Ok(Number::Exact(1.0));
                }
                if approx_eq(rem, 180.0) {
                    return Ok(Number::Exact(-1.0));
                }
                Self::from_f64(v.to_radians().cos())
            }
        }
    }

    pub fn tan(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("tan")?;
        match unit {
            AngleUnit::Rad => {
                let c = v.cos();
                if c.abs() < 1e-15 {
                    return Err(MathError::DomainError(
                        "tangent is undefined at this angle".to_string(),
                    ));
                }
                Self::from_f64(v.tan())
            }
            AngleUnit::Deg => {
                let rem = v.rem_euclid(360.0);
                if approx_eq(rem, 90.0) || approx_eq(rem, 270.0) {
                    return Err(MathError::DomainError(
                        "tangent is undefined at 90° / 270°".to_string(),
                    ));
                }
                if approx_eq(rem, 0.0) || approx_eq(rem, 180.0) || approx_eq(rem, 360.0) {
                    return Ok(Number::zero());
                }
                Self::from_f64(v.to_radians().tan())
            }
        }
    }

    pub fn asin(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("asin")?;
        if !(-1.0..=1.0).contains(&v) {
            return Err(MathError::DomainError(
                "asin requires input in [-1, 1]".to_string(),
            ));
        }
        let rad = v.asin();
        Self::from_f64(match unit {
            AngleUnit::Rad => rad,
            AngleUnit::Deg => rad.to_degrees(),
        })
    }

    pub fn acos(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("acos")?;
        if !(-1.0..=1.0).contains(&v) {
            return Err(MathError::DomainError(
                "acos requires input in [-1, 1]".to_string(),
            ));
        }
        let rad = v.acos();
        Self::from_f64(match unit {
            AngleUnit::Rad => rad,
            AngleUnit::Deg => rad.to_degrees(),
        })
    }

    pub fn atan(&self, unit: AngleUnit) -> Result<Self, MathError> {
        let v = self.require_f64("atan")?;
        let rad = v.atan();
        Self::from_f64(match unit {
            AngleUnit::Rad => rad,
            AngleUnit::Deg => rad.to_degrees(),
        })
    }

    pub fn sinh(&self) -> Result<Self, MathError> {
        let v = self.require_f64("sinh")?;
        Self::from_f64(v.sinh())
    }

    pub fn cosh(&self) -> Result<Self, MathError> {
        let v = self.require_f64("cosh")?;
        Self::from_f64(v.cosh())
    }

    pub fn tanh(&self) -> Result<Self, MathError> {
        let v = self.require_f64("tanh")?;
        Self::from_f64(v.tanh())
    }

    pub fn format_human(&self) -> String {
        match *self {
            Number::Exact(raw) => {
                let v = if raw == 0.0 { 0.0 } else { raw };
                if v == 0.0 {
                    return "0".to_string();
                }
                let abs = v.abs();
                if (0.5..1e15).contains(&abs) && (v - v.round()).abs() <= 1e-9 {
                    let rounded = v.round() as i64;
                    return if rounded == 0 {
                        "0".to_string()
                    } else {
                        rounded.to_string()
                    };
                }
                if (1e-6..1e12).contains(&abs) {
                    return trim_decimal(format!("{v:.6}"));
                }
                let sign = if v < 0.0 { "-" } else { "" };
                format_from_log10(sign, abs.log10())
            }
            Number::Sci { sign, log10 } => {
                if sign == 0 {
                    return "0".to_string();
                }
                let prefix = if sign < 0 { "≈ -" } else { "≈ " };
                format_from_log10(prefix, log10)
            }
        }
    }
}

fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

fn is_integer_like(v: f64) -> bool {
    v.is_finite() && (v - v.round()).abs() <= 1e-12
}

fn is_odd_integer(v: f64) -> bool {
    // IEEE-754 f64 integers with magnitude >= 2^53 are always even.
    if v.abs() >= 9_007_199_254_740_992.0 {
        return false;
    }
    (v.round() as i64).abs() % 2 == 1
}

fn trim_decimal(mut s: String) -> String {
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        "0".to_string()
    } else {
        s
    }
}

fn format_from_log10(prefix: &str, log10: f64) -> String {
    if log10.abs() < 1e15 {
        let mut exp = log10.floor() as i64;
        let mut mant = 10_f64.powf(log10 - exp as f64);
        if (mant * 1000.0).round() >= 10_000.0 {
            mant = 1.0;
            exp += 1;
        }
        format!("{prefix}{mant:.3} × 10^{exp}")
    } else {
        format!("{prefix}10^{log10:.3e}")
    }
}
