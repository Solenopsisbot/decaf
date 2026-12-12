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
    for (row, (ours, java)) in text.lines().zip(ORACLE.lines()).enumerate() {
        assert_eq!(ours, java, "row {row}");
    }
    assert_eq!(text, ORACLE);
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        &host.unknown_host_calls()[..host.unknown_host_calls().len().min(10)]
    );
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
    // 12 and 18 are answered below; every other case is counted.
    for which in (0..=19).filter(|which| ![12, 18].contains(which)) {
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

/// A percent format reads `12%` as 0.12, and a rounding mode of `UNNECESSARY` throws what Java
/// throws, with nothing counted.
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
