//! `NumberFormat.getInstance/getNumberInstance/getIntegerInstance/getPercentInstance(Locale)`
//! answer what Java 25 answers: the captured rows in `fixtures/number_format_locale/java25.txt`.
//! What the model cannot tell is counted, never an interpreter error.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
const ORACLE: &str = include_str!("fixtures/number_format_locale/java25.txt");
const PROBE: &str = include_str!("fixtures/number_format_locale/demo/Probe.java");

#[test]
fn number_format_locale_matches_java25() {
    let fixture =
        javac_fixture::Fixture::build("number_format_locale", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "rows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        )
        .unwrap();
    let text = match answer {
        horizon_native_java::Value::Ref(Some(text)) => text,
        other => panic!("{other:?}"),
    };
    // `rows()` is the start of the capture; what follows is `tinyRow(i)` (see below).
    for (row, (ours, java)) in text.lines().zip(ORACLE.lines()).enumerate() {
        assert_eq!(ours, java, "row {row}");
    }
    assert_eq!(text, ORACLE[..text.len()]);
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        &host.unknown_host_calls()[..host.unknown_host_calls().len().min(10)]
    );
}

/// From which count of fraction digits a double below 2^-23 is counted, by the name the probe gives
/// it (`None`: never). A format that keeps fewer fraction digits than the shortest digits of the
/// double has is answered, and the answer is Java's row to the byte; a subnormal is answered only
/// when the format keeps so few fraction digits that it prints `0`.
const TINY_COUNTED_FROM: &[(&str, Option<u32>)] = &[
    ("p23", None), // 2^-23 itself: its shortest digits are the exact ones
    ("p24", Some(23)),
    ("p25", Some(24)),
    ("p31", Some(25)),
    ("p44", Some(322)),
    ("p113", Some(322)),
    ("d3p30", Some(25)),
    ("min", Some(322)),
    ("min2", Some(322)),
    ("min20", Some(322)),
    ("sub16e322", Some(322)),
    ("e8", Some(22)),
    ("e30", Some(322)),
];

/// The percent rows (a percent format multiplies by 100 first, in IEEE arithmetic).
const TINY_PERCENT_COUNTED_FROM: &[(&str, Option<u32>)] =
    &[("p31", Some(24)), ("p44", Some(340)), ("min2", Some(340))];

/// Java 25 does not print every double below 2^-23 with `Double.toString`'s digits: 2^-24 is
/// `0.000000059604644775390625` for a format keeping 24 fraction digits, and `UNNECESSARY` throws at
/// 22 and 23 fraction digits and not at 24; a subnormal may print other digits than
/// `Double.toString` (`20 * MIN_VALUE` is `1.0E-322` to `DecimalFormat`). The rows after `rows()`
/// in `java25.txt` are those calls, run one by one: each is either counted (and then no answer is
/// handed on) or answered with Java's row to the byte, and the counted ones are the ones listed
/// above, for 2^-24, 2^-31 and `2 * MIN_VALUE` at 22, 23, 24 and 340 fraction digits in `HALF_EVEN`,
/// `DOWN` and `UNNECESSARY` among them.
#[test]
fn doubles_below_two_to_the_minus_23_are_answered_exactly_or_counted() {
    // The rows past `rows()`: `label=value`, the label `tiny[p]_<name>_<fraction digits>_<mode>`.
    let start = ORACLE.find("\ntiny_").unwrap() + 1;
    let rows = ORACLE[start..].lines().collect::<Vec<_>>();
    let fixture =
        javac_fixture::Fixture::build("number_format_locale_tiny", &[("demo/Probe.java", PROBE)]);
    let (mut answered, mut counted) = (0, 0);
    for (index, row) in rows.iter().enumerate() {
        let label = row.split('=').next().unwrap();
        let mut parts = label.splitn(4, '_');
        let (kind, name) = (parts.next().unwrap(), parts.next().unwrap());
        let fraction: u32 = parts.next().unwrap().parse().unwrap();
        let table = if kind == "tinyp" {
            TINY_PERCENT_COUNTED_FROM
        } else {
            TINY_COUNTED_FROM
        };
        let from = table
            .iter()
            .find(|(known, _)| *known == name)
            .unwrap_or_else(|| panic!("{label}: no entry"))
            .1;
        let expect_counted = from.is_some_and(|from| fraction >= from);
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "tinyRow",
            "(I)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Int(index as i32)],
            &mut host,
        );
        if expect_counted {
            counted += 1;
            assert!(!host.unknown_host_calls().is_empty(), "{label} is answered");
            // A counted value is never handed on as a text the program can read.
            assert!(
                !matches!(result, Ok(horizon_native_java::Value::Ref(Some(_)))),
                "{label}: {result:?}"
            );
        } else {
            answered += 1;
            assert!(
                host.unknown_host_calls().is_empty(),
                "{label}: {:?}",
                host.unknown_host_calls()
            );
            match result.unwrap() {
                horizon_native_java::Value::Ref(Some(text)) => {
                    assert_eq!(text, format!("{row}\n"), "{label}");
                }
                other => panic!("{label}: {other:?}"),
            }
        }
    }
    assert_eq!((answered, counted), (219, 189));
}

const COUNTED: &str = r#"package demo;
import java.math.BigDecimal;
import java.text.DecimalFormat;
import java.text.NumberFormat;
import java.text.ParseException;
import java.util.Currency;
import java.util.Locale;

public class Counted {
  static String text(NumberFormat f, double v) { return f.format(v); }

  public static String run(int which) throws ParseException {
    NumberFormat us = NumberFormat.getInstance(Locale.US);
    switch (which) {
      case 0: return NumberFormat.getInstance((Locale) null).format(1.5);
      case 1: return NumberFormat.getInstance(Locale.CANADA_FRENCH).format(1234.5);
      case 2: return NumberFormat.getPercentInstance(Locale.forLanguageTag("de-CH")).format(0.5);
      case 3: return NumberFormat.getIntegerInstance(Locale.KOREA).format(1234.5);
      case 4: return NumberFormat.getInstance().format(1234.5);
      case 5: return us.format(new BigDecimal("1234.5"));
      case 6: return us.format(1.0e20);
      case 7: return us.format(9.007199254740993e15);
      case 8: return NumberFormat.getPercentInstance(Locale.US).format(1.0e15);
      case 9: return "" + us.parse("1E3");
      case 10: return "" + us.parse("١٢");
      case 11: return "" + NumberFormat.getIntegerInstance(Locale.US).parse(".5");
      case 12: return "" + NumberFormat.getPercentInstance(Locale.US).parse("12%");
      case 13: { us.setRoundingMode(null); return us.format(1.5); }
      case 14: { ((DecimalFormat) us).setMultiplier(5); return us.format(1.5); }
      case 15: { ((DecimalFormat) us).applyPattern("0.0"); return us.format(1.25); }
      case 16: return ((NumberFormat) us.clone()).format(1.25);
      case 17: { us.setCurrency(Currency.getInstance("EUR")); return us.format(1.25); }
      case 18: { us.setMaximumFractionDigits(1); us.setRoundingMode(java.math.RoundingMode.UNNECESSARY); return us.format(1.25) ; }
      case 19: return NumberFormat.getIntegerInstance().format(1234567L);
      case 20: return NumberFormat.getNumberInstance().format(1234.5);
      case 21: return NumberFormat.getPercentInstance().format(0.5);
      case 22: { us.setMaximumFractionDigits(24); return us.format(0x1p-24); }
      case 23: { us.setMaximumFractionDigits(340); return us.format(0x1p-31); }
      case 24: { us.setMaximumFractionDigits(340); return us.format(2 * Double.MIN_VALUE); }
      case 25: { us.setMaximumFractionDigits(23); us.setRoundingMode(java.math.RoundingMode.UNNECESSARY); return us.format(0x1p-24); }
      case 26: { NumberFormat p = NumberFormat.getPercentInstance(Locale.US); p.setMaximumFractionDigits(340); return p.format(0x1p-31); }
      case 27: { us.setMaximumFractionDigits(340); return us.format(Double.MIN_VALUE); }
      case 28: { us.setMaximumFractionDigits(22); return us.format(0x1p-24); }
      case 29: { us.setMaximumFractionDigits(24); return us.format(0x1p-23); }
      default: return us.toString();
    }
  }
}"#;

/// Each input the model cannot tell is counted as an unknown host call, and no run ends in an
/// interpreter error: the run either finishes or stops because a counted value was used.
#[test]
fn what_the_model_cannot_tell_is_counted() {
    let fixture = javac_fixture::Fixture::build(
        "number_format_locale_counted",
        &[("demo/Counted.java", COUNTED)],
    );
    let run = |which: i32| {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Counted",
            "run",
            "(I)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Int(which)],
            &mut host,
        );
        (result, host.unknown_host_calls())
    };
    // 12, 18, 28 and 29 are answered below; every other case is counted. 19 to 21 are the no-argument
    // factories (the default locale is the host's), 22 to 27 a double below 2^-23 whose Java digits
    // are not the shortest ones, 26 a percent format of 2^-31, which is 2^-31 * 100 below it.
    for which in (0..=30).filter(|which| ![12, 18, 28, 29].contains(which)) {
        let (result, calls) = run(which);
        assert!(
            matches!(
                result,
                Ok(_) | Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
            ),
            "case {which}: {result:?}"
        );
        assert!(
            calls.iter().any(|(call, _)| {
                call.starts_with("java/text/") || call.starts_with("java/lang/Object#toString")
            }),
            "case {which}: {calls:?}"
        );
        // A counted value is never handed on as a text the program can read.
        if let Ok(value) = &result {
            assert!(
                !matches!(value, horizon_native_java::Value::Ref(Some(_))),
                "case {which}: {value:?}"
            );
        }
    }
}

/// A percent format reads `12%` as 0.12, a rounding mode of `UNNECESSARY` throws what Java throws,
/// and a double below 2^-23 is answered when the format cuts its digits shorter than the shortest
/// ones (2^-24 at 22 fraction digits) or when the double is 2^-23 itself, with nothing counted.
#[test]
fn what_the_model_answers_is_not_counted() {
    let fixture = javac_fixture::Fixture::build(
        "number_format_locale_answered",
        &[("demo/Counted.java", COUNTED)],
    );
    let run = |which: i32| {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let result = fixture.jar.invoke_method_with_args(
            "demo/Counted",
            "run",
            "(I)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Int(which)],
            &mut host,
        );
        assert!(host.unknown_host_calls().is_empty(), "case {which}");
        result
    };
    assert_eq!(
        run(12).unwrap(),
        horizon_native_java::Value::Ref(Some("0.12".into()))
    );
    assert_eq!(
        run(28).unwrap(),
        horizon_native_java::Value::Ref(Some("0.0000000596046447753906".into()))
    );
    assert_eq!(
        run(29).unwrap(),
        horizon_native_java::Value::Ref(Some("0.00000011920928955078125".into()))
    );
    match run(18) {
        Err(horizon_native_java::NativeError::UncaughtException { class, message, .. }) => {
            assert_eq!(class, "java/lang/ArithmeticException");
            assert_eq!(
                message.as_deref(),
                Some(
                    "Rounding needed with the rounding mode being set to RoundingMode.UNNECESSARY"
                )
            );
        }
        other => panic!("{other:?}"),
    }
}
