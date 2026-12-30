//! Loud skip reporting for `crates/decaf-hotspot` tests when external inputs are absent.
//!
//! Every test or helper that skips on a missing input calls [`skip_missing`]:
//! - When `DECAF_REQUIRE_INPUTS` is set (non-empty and not `"0"`), or when any legacy per-suite
//!   requirement flag in `extra_require_vars` (such as `DECAF_REQUIRE_MIXIN` or
//!   `DECAF_REQUIRE_MODMETA`) is set, missing inputs **fail** the test loudly.
//! - Otherwise the helper prints `skipped: <test_name>: <reason>` to stderr so skips are always
//!   reported by test name (and still match existing `skipped:` log checks such as
//!   `scripts/gate_runes.sh`).

use std::ffi::OsString;

fn is_enabled(val: Option<OsString>) -> bool {
    val.is_some_and(|v| !v.is_empty() && v != "0")
}

fn required_flag<'a>(
    extra_require_vars: &[&'a str],
    mut lookup: impl FnMut(&str) -> Option<OsString>,
) -> Option<&'a str> {
    if is_enabled(lookup("DECAF_REQUIRE_INPUTS")) {
        return Some("DECAF_REQUIRE_INPUTS");
    }
    extra_require_vars
        .iter()
        .copied()
        .find(|var| is_enabled(lookup(var)))
}

/// Report a missing test input loudly, or panic when inputs are required.
///
/// `fallback_name` is used only when the current thread has no libtest test name (for example
/// under `--test-threads=1`, where libtest runs tests on the `"main"` thread).
pub fn skip_missing(fallback_name: &str, reason: &str, extra_require_vars: &[&str]) {
    let thread = std::thread::current();
    let test_name = match thread.name() {
        Some(name) if !name.is_empty() && name != "main" => name,
        _ => fallback_name,
    };
    if let Some(flag) = required_flag(extra_require_vars, |var| std::env::var_os(var)) {
        panic!("MISSING REQUIRED INPUT ({flag} is set) in test `{test_name}`: {reason}");
    }
    eprintln!("skipped: {test_name}: {reason}");
}

#[cfg(test)]
mod tests {
    use super::{required_flag, skip_missing};
    use std::ffi::OsString;

    #[test]
    fn required_flag_honors_global_and_extra_require_vars() {
        assert_eq!(
            required_flag(&["DECAF_REQUIRE_MIXIN"], |k| {
                (k == "DECAF_REQUIRE_INPUTS").then(|| OsString::from("1"))
            }),
            Some("DECAF_REQUIRE_INPUTS")
        );
        assert_eq!(
            required_flag(&["DECAF_REQUIRE_MIXIN"], |k| {
                (k == "DECAF_REQUIRE_MIXIN").then(|| OsString::from("1"))
            }),
            Some("DECAF_REQUIRE_MIXIN")
        );
        assert_eq!(
            required_flag(&["DECAF_REQUIRE_MIXIN"], |k| {
                (k == "DECAF_REQUIRE_INPUTS").then(|| OsString::from("0"))
            }),
            None
        );
        assert_eq!(required_flag(&["DECAF_REQUIRE_MIXIN"], |_| None), None);
    }

    #[test]
    fn skip_missing_panics_when_required() {
        let var = "DECAF_TEST_SKIP_UNIT_PROBE";
        // SAFETY: unique variable name read only by this test.
        unsafe { std::env::set_var(var, "1") };
        let res = std::panic::catch_unwind(|| {
            skip_missing("unit_probe", "missing synthetic fixture", &[var]);
        });
        // SAFETY: restoring test-local env var.
        unsafe { std::env::remove_var(var) };
        let err = res.expect_err("skip_missing must panic when required");
        let msg = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .unwrap_or("");
        assert!(
            msg.contains("DECAF_REQUIRE_INPUTS") || msg.contains(var),
            "{msg}"
        );
        assert!(msg.contains("missing synthetic fixture"), "{msg}");
    }
}
