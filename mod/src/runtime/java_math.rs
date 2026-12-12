//! `java.lang.Math` on `double` and `float`, as the JDK specifies it.
//!
//! `floor`, `ceil`, `rint`, `sqrt`, `abs` and `round` are exact in Java, and
//! IEEE 754 gives Rust the same answers, signed zeros and NaN included;
//! `round`'s tie and saturation rules are spelled out below. The functions
//! answered here were compared with JDK 25 on x86-64 and agree bit for bit.
//!
//! The fdlibm functions below are answered for `StrictMath` on every host.
//! `Math` uses the same model only on AArch64, where HotSpot routes these
//! methods through fdlibm; other `Math` architectures stay counted.

use crate::runtime::fdlibm;
use crate::runtime::{MethodRef, NativeError, Value, double_value, expect_float, float_value};

/// `Math.round(double)`: the closest `long`, ties toward positive infinity.
/// NaN is 0 and an out-of-range value saturates, which is what Rust's `as`
/// does. `value - floor` is exact, so 0.49999999999999994 rounds to 0, as the
/// JDK has since Java 7 (`floor(value + 0.5)` would answer 1).
fn round_double(value: f64) -> i64 {
    let floor = value.floor();
    let rounded = if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    rounded as i64
}

/// `Math.round(float)`, the same rule on `f32` and `int`.
fn round_float(value: f32) -> i32 {
    let floor = value.floor();
    let rounded = if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    rounded as i32
}

/// `Math.pow` where its javadoc fixes the result to the bit, whatever algorithm computes the
/// rest: a zero exponent, an exponent of one, a zero or infinite base or exponent (the javadoc's
/// special cases), and two integers whose power is exactly representable ("exactly equal to the
/// mathematical result"). A base with a fraction (`0.5`, `0x1p-512`) is not covered by that clause
/// even when its power is a power of two: it is `None`, as is every other input, and a `NaN`
/// result, whose sign and payload bits the javadoc leaves open.
fn pow_by_specification(base: f64, exponent: f64) -> Option<f64> {
    if exponent == 0.0 {
        return Some(1.0);
    }
    if base.is_nan() || exponent.is_nan() {
        return None;
    }
    if exponent == 1.0 {
        return Some(base);
    }
    // Every double of 2^53 or more is an even integer.
    let odd_integer = |value: f64| {
        value.is_finite()
            && value.fract() == 0.0
            && value.abs() < 9_007_199_254_740_992.0
            && value % 2.0 != 0.0
    };
    if exponent.is_infinite() {
        let magnitude = base.abs();
        return if magnitude == 1.0 {
            None
        } else if (magnitude > 1.0) == (exponent > 0.0) {
            Some(f64::INFINITY)
        } else {
            Some(0.0)
        };
    }
    if base == 0.0 {
        let odd = base.is_sign_negative() && odd_integer(exponent);
        return Some(match (exponent > 0.0, odd) {
            (true, false) => 0.0,
            (true, true) => -0.0,
            (false, false) => f64::INFINITY,
            (false, true) => f64::NEG_INFINITY,
        });
    }
    if base.is_infinite() {
        let odd = base < 0.0 && odd_integer(exponent);
        return Some(match (exponent > 0.0, odd) {
            (true, false) => f64::INFINITY,
            (true, true) => f64::NEG_INFINITY,
            (false, false) => 0.0,
            (false, true) => -0.0,
        });
    }
    if exponent.fract() != 0.0 {
        return None;
    }
    let magnitude = base.abs();
    let sign = |value: f64| {
        if base < 0.0 && odd_integer(exponent) {
            -value
        } else {
            value
        }
    };
    if magnitude == 1.0 {
        return Some(sign(1.0));
    }
    // The javadoc's exactness clause is for two integers: a base with a fraction (0.5, 0x1p-512)
    // is left to the algorithm, whatever its power looks like.
    if exponent.abs() > 1_000_000.0 || base.fract() != 0.0 {
        return None;
    }
    let exponent = exponent as i64;
    // A power of two: the power is one too, exact down to the smallest subnormal.
    if magnitude.to_bits() & 0x000f_ffff_ffff_ffff == 0 {
        let k = i64::from(((magnitude.to_bits() >> 52) & 0x7ff) as i32) - 1023;
        let total = k * exponent;
        return match total {
            -1022..=1023 => Some(sign(f64::from_bits(((total + 1023) as u64) << 52))),
            -1074..=-1023 => Some(sign(f64::from_bits(1u64 << (total + 1074)))),
            _ => None,
        };
    }
    if exponent < 0 || magnitude >= 18_446_744_073_709_551_616.0 {
        return None;
    }
    let mut power: u128 = 1;
    for _ in 0..exponent {
        power = power.checked_mul(magnitude as u128)?;
    }
    // Exact when what is left after the trailing zero bits is below 2^53.
    if power >> power.trailing_zeros() < 1 << 53 {
        Some(sign(power as f64))
    } else {
        None
    }
}

/// Answer a `Math` call on `double`/`float`, or `None` for any other call.
pub(crate) fn static_call(r: &MethodRef, args: &[Value]) -> Option<Result<Value, NativeError>> {
    let strict = r.owner == "java/lang/StrictMath";
    let math = r.owner == "java/lang/Math";
    if !strict && !math {
        return None;
    }
    let fdlibm_math = strict || cfg!(target_arch = "aarch64");
    let argument = |index: usize| -> Result<f64, NativeError> {
        let value = args.get(index).ok_or_else(|| {
            NativeError::Metadata(format!("{}#{} missing argument {index}", r.owner, r.name))
        })?;
        expect_float(r, value)
    };
    let unary = |op: fn(f64) -> f64| argument(0).map(|value| double_value(op(value)));
    Some(match (r.name.as_str(), r.descriptor.as_str()) {
        ("floor", "(D)D") if math => unary(f64::floor),
        ("ceil", "(D)D") if math => unary(f64::ceil),
        ("rint", "(D)D") if math => unary(f64::round_ties_even),
        ("sqrt", "(D)D") if math => unary(f64::sqrt),
        ("abs", "(D)D") if math => unary(f64::abs),
        ("abs", "(F)F") if math => argument(0).map(|value| float_value(value.abs())),
        ("round", "(D)J") if math => argument(0).map(|value| Value::Long(round_double(value))),
        ("round", "(F)I") if math => argument(0).map(|value| Value::Int(round_float(value as f32))),
        ("pow", "(DD)D") if fdlibm_math => {
            let base = match argument(0) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let exponent = match argument(1) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            let result = fdlibm::pow(base, exponent);
            // HotSpot's x86 StrictMath.pow has tier-dependent NaN payloads:
            // Xint disagrees with C1/C2 on 30 measured inputs. A NaN payload
            // therefore has no single exact answer on this host.
            if strict && !cfg!(target_arch = "aarch64") && result.is_nan() {
                return None;
            }
            Ok(double_value(result))
        }
        // HotSpot's x86-64 `Math.pow` is a stub that may differ from fdlibm in the last bit, so
        // only what the javadoc fixes to the bit is answered there.
        ("pow", "(DD)D") if math => match (argument(0), argument(1)) {
            (Ok(base), Ok(exponent)) => Ok(double_value(pow_by_specification(base, exponent)?)),
            (Err(error), _) | (_, Err(error)) => Err(error),
        },
        ("tan", "(D)D") if fdlibm_math => unary(fdlibm::tan),
        ("exp", "(D)D") if fdlibm_math => unary(fdlibm::exp),
        ("log", "(D)D") if fdlibm_math => argument(0).map(|value| {
            double_value(if math && value.is_nan() && value.is_sign_negative() {
                f64::from_bits(0x7ff8_0000_0000_0000)
            } else {
                fdlibm::log(value)
            })
        }),
        ("log10", "(D)D") if fdlibm_math => argument(0).map(|value| {
            double_value(if math && value.is_nan() && value.is_sign_negative() {
                f64::from_bits(0x7ff8_0000_0000_0000)
            } else {
                fdlibm::log10(value)
            })
        }),
        ("cbrt", "(D)D") if fdlibm_math => unary(fdlibm::cbrt),
        ("tanh", "(D)D") if fdlibm_math => unary(fdlibm::tanh),
        ("sin", "(D)D") if math && cfg!(target_arch = "aarch64") => unary(fdlibm::sin),
        ("cos", "(D)D") if math && cfg!(target_arch = "aarch64") => unary(fdlibm::cos),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, descriptor: &str, args: &[Value]) -> Value {
        let r = MethodRef {
            owner: "java/lang/Math".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        static_call(&r, args).unwrap().unwrap()
    }

    fn double(name: &str, args: &[f64]) -> f64 {
        let args: Vec<Value> = args.iter().map(|value| Value::Float(*value)).collect();
        match call(name, "(D)D", &args) {
            Value::Float(value) => value,
            other => panic!("{name} answered {other:?}"),
        }
    }

    /// Exact functions keep Java's signed zeros and NaN.
    #[test]
    fn exact_functions_follow_java() {
        assert_eq!(double("floor", &[-1.5]), -2.0);
        assert!(double("floor", &[-0.0]).is_sign_negative());
        assert!(double("ceil", &[-0.5]).is_sign_negative());
        assert_eq!(double("ceil", &[1.25]), 2.0);
        assert_eq!(double("rint", &[2.5]), 2.0);
        assert_eq!(double("rint", &[3.5]), 4.0);
        assert_eq!(double("sqrt", &[2.25]), 1.5);
        assert!(double("sqrt", &[-1.0]).is_nan());
        assert!(double("abs", &[-0.0]).is_sign_positive());
        assert_eq!(
            call("abs", "(F)F", &[Value::Float(-1.5)]),
            Value::Float(1.5)
        );
    }

    /// `round` ties toward positive infinity, maps NaN to 0 and saturates.
    #[test]
    fn round_follows_java() {
        let round = |value: f64| call("round", "(D)J", &[Value::Float(value)]);
        assert_eq!(round(2.5), Value::Long(3));
        assert_eq!(round(-2.5), Value::Long(-2));
        assert_eq!(round(0.49999999999999994), Value::Long(0));
        assert_eq!(round(f64::NAN), Value::Long(0));
        assert_eq!(round(1e300), Value::Long(i64::MAX));
        assert_eq!(round(f64::NEG_INFINITY), Value::Long(i64::MIN));
        let round = |value: f64| call("round", "(F)I", &[Value::Float(value)]);
        assert_eq!(round(-0.5), Value::Int(0));
        assert_eq!(round(1.5), Value::Int(2));
        assert_eq!(round(3e10), Value::Int(i32::MAX));
    }

    /// The standard host routes a `Math` call here.
    #[test]
    fn standard_host_answers_math_on_doubles() {
        use crate::runtime::{Host, StdHost};
        let r = MethodRef {
            owner: "java/lang/Math".into(),
            name: "floor".into(),
            descriptor: "(D)D".into(),
        };
        assert_eq!(
            StdHost::new().invoke(&r, &[Value::Float(-0.5)]).unwrap(),
            Value::Float(-1.0)
        );
    }

    /// Another owner, or a descriptor this module does not answer, is left
    /// to the host.
    #[test]
    fn other_calls_are_not_answered() {
        let r = MethodRef {
            owner: "java/lang/StrictMath".into(),
            name: "floor".into(),
            descriptor: "(D)D".into(),
        };
        assert!(static_call(&r, &[Value::Float(2.5)]).is_none());
        let r = MethodRef {
            owner: "java/lang/Math".into(),
            name: "sin".into(),
            descriptor: "(D)D".into(),
        };
        if cfg!(target_arch = "aarch64") {
            assert!(static_call(&r, &[Value::Float(0.0)]).is_some());
        } else {
            assert!(static_call(&r, &[Value::Float(0.0)]).is_none());
        }
        if !cfg!(target_arch = "aarch64") {
            let r = MethodRef {
                owner: "java/lang/Math".into(),
                name: "pow".into(),
                descriptor: "(DD)D".into(),
            };
            // 2^0.5 is the algorithm's to compute; 2^10 is fixed by the javadoc.
            assert!(static_call(&r, &[Value::Float(2.0), Value::Float(0.5)]).is_none());
        }
    }

    /// `Math.pow` where the javadoc fixes the bits (`tests/fixtures/math_pow_specified`).
    #[test]
    fn pow_is_answered_only_where_the_javadoc_fixes_it() {
        assert_eq!(pow_by_specification(2.0, 10.0), Some(1024.0));
        assert_eq!(pow_by_specification(2.0, -1074.0), Some(f64::from_bits(1)));
        assert_eq!(pow_by_specification(2.0, 1024.0), None);
        assert_eq!(pow_by_specification(-2.0, 3.0), Some(-8.0));
        // A base with a fraction is outside the javadoc's integer clause, even a power of two.
        assert_eq!(pow_by_specification(0.5, 3.0), None);
        assert_eq!(pow_by_specification(0.25, -2.0), None);
        assert_eq!(pow_by_specification(-0.5, 3.0), None);
        assert_eq!(pow_by_specification(2f64.powi(-512), 2.0), None);
        // An integer base that is a power of two, with a negative exponent, is in it.
        assert_eq!(pow_by_specification(2.0, -1.0), Some(0.5));
        assert_eq!(pow_by_specification(4.0, -2.0), Some(0.0625));
        assert_eq!(pow_by_specification(10.0, 22.0), Some(1e22));
        assert_eq!(pow_by_specification(10.0, 23.0), None);
        assert_eq!(pow_by_specification(3.0, 34.0), None);
        assert_eq!(pow_by_specification(3.0, -2.0), None);
        assert_eq!(pow_by_specification(2.0, 0.5), None);
        assert_eq!(pow_by_specification(f64::NAN, 0.0), Some(1.0));
        assert_eq!(pow_by_specification(f64::NAN, 2.0), None);
        assert_eq!(
            pow_by_specification(-0.0, 3.0).map(f64::to_bits),
            Some((-0.0f64).to_bits())
        );
        assert_eq!(pow_by_specification(-0.0, -3.0), Some(f64::NEG_INFINITY));
        assert_eq!(pow_by_specification(1.0, f64::INFINITY), None);
        assert_eq!(
            pow_by_specification(-1.0, 9_007_199_254_740_991.0),
            Some(-1.0)
        );
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn aarch64_math_pow_is_answered() {
        let r = MethodRef {
            owner: "java/lang/Math".into(),
            name: "pow".into(),
            descriptor: "(DD)D".into(),
        };
        assert!(static_call(&r, &[Value::Float(2.0), Value::Float(10.0)]).is_some());
    }
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn aarch64_math_sin_cos_match_captured_bits() {
        for (input, sin_bits, cos_bits) in [
            (0x66c4110d7079a881, 0xbfef84e405049bb1, 0xbfc61b7e6695bf7e),
            (0xe6c4110d7079a881, 0x3fef84e405049bb1, 0xbfc61b7e6695bf7e),
            (0x7fe0000000000000, 0x3fe205248cbdb760, 0xbfea719f26c232be),
            (0x7fefffffffffffff, 0x3f7452fc98b34e97, 0xbfefffe62ecfab76),
        ] {
            let input = f64::from_bits(input);
            assert_eq!(double("sin", &[input]).to_bits(), sin_bits);
            assert_eq!(double("cos", &[input]).to_bits(), cos_bits);
        }
    }
}
