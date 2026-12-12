//! `Math.pow` answers what Java 25 answers where the javadoc fixes the result to the bit: the
//! captured rows in `fixtures/math_pow_specified/java25.txt`. The rest is counted on x86-64.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
const ORACLE: &str = include_str!("fixtures/math_pow_specified/java25.txt");
const PROBE: &str = include_str!("fixtures/math_pow_specified/demo/Probe.java");

#[test]
fn math_pow_specified_matches_java25() {
    let fixture =
        javac_fixture::Fixture::build("math_pow_specified", &[("demo/Probe.java", PROBE)]);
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
        host.unknown_host_calls()
    );
}

/// Where HotSpot computes `Math.pow` with a platform stub, an input the javadoc leaves to the
/// algorithm (a root, a base with a fraction, a negative power of a non power of two, a power too large for a double to
/// hold exactly, an overflow or underflow, a `NaN`) is counted, never answered with a guess.
#[cfg(not(target_arch = "aarch64"))]
#[test]
fn what_the_javadoc_leaves_open_is_counted() {
    const SOURCE: &str = r#"package demo;
public class Counted {
  public static double run(double base, double exponent) { return Math.pow(base, exponent); }
}"#;
    let fixture = javac_fixture::Fixture::build(
        "math_pow_specified_counted",
        &[("demo/Counted.java", SOURCE)],
    );
    let cases = [
        (2.0, 0.5),
        (1.0, 0.5),
        (10.0, -3.0),
        (3.0, -2.0),
        (1.5, 2.0),
        (10.0, 23.0),
        (3.0, 34.0),
        (15.0, 14.0),
        (-5.0, 23.0),
        (1.0e9, 3.0),
        (2.0, 1024.0),
        (2.0, -1075.0),
        (0.5, 1075.0),
        // A base with a fraction is outside the javadoc's integer clause, even when its power is
        // exact (a power of two): counted.
        (0.5, 3.0),
        (0.5, 10.0),
        (0.5, 1074.0),
        (0.25, -2.0),
        (-0.5, 3.0),
        (-0.125, 5.0),
        (f64::from_bits(0x1ff0_0000_0000_0000), 2.0),
        (-8.0, 1.0 / 3.0),
        (-8.0, 0.5),
        (1.0, f64::INFINITY),
        (-1.0, f64::NEG_INFINITY),
        (f64::NAN, 2.0),
        (2.0, f64::NAN),
        (f64::NAN, f64::NAN),
        (std::f64::consts::E, 2.0),
    ];
    for (base, exponent) in cases {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Counted",
            "run",
            "(DD)D",
            None,
            &[
                horizon_native_java::Value::Float(base),
                horizon_native_java::Value::Float(exponent),
            ],
            &mut host,
        );
        assert_eq!(
            host.unknown_host_calls(),
            vec![("java/lang/Math#pow(DD)D".to_owned(), 1)],
            "pow({base}, {exponent})"
        );
    }
}
