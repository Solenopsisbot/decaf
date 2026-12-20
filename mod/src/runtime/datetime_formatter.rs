//! `DateTimeFormatter.ofPattern(String, Locale)` and `ofPattern(String)`, and the few calls on the
//! formatter they make that are a function of the pattern and the locale alone
//! (`datetime_pattern.rs` is the pattern language; `tests/fixtures/datetime_formatter` is the Java
//! 25 capture every answer here is a row of).
//!
//! A formatter is a handle (`HostKind::DateTimeFormatter`) holding a serial (one object per
//! construction: the class has no `equals`, so two formatters made from one pattern are two
//! objects), the pattern text and the locale, or `null` for the formatter of `ofPattern(String)`,
//! whose locale is the host's `Locale.getDefault(FORMAT)`. The class is immutable, so the handle
//! never changes; there is nothing to follow after a call this module does not answer.
//!
//! Answered:
//!
//! * `ofPattern(pattern, locale)` and `ofPattern(pattern)`: the handle, or the exception Java
//!   throws (`IllegalArgumentException` for a pattern `datetime_pattern.rs` rejects,
//!   `NullPointerException` for a `null` argument, the pattern checked first), for a pattern
//!   `datetime_pattern.rs` has rows for and a `Locale` handle;
//! * `toString()` (the printer the pattern builds: no locale is in it), `getLocale()` (the object
//!   given; counted for the default-locale formatter), `withLocale(locale)` (the receiver when the
//!   locale is equal, as Java returns it; counted for the default-locale formatter, whose answer
//!   is the receiver or a new object by the host's default), `getZone()`, `getChronology()` and
//!   `getResolverFields()` (all `null` for a formatter `ofPattern` builds).
//!
//! Counted: a pattern with no row (a run of more than 25 letters, the pad letter `p`, a character
//! outside the Basic Multilingual Plane), a `String` that is not a plain one, a locale this model
//! does not hold as a handle (a jar's `new Locale(..)`), every other call on the formatter
//! (`format`, `parse`, `withZone`, `withDecimalStyle`, `hashCode`...): what a formatter prints
//! needs a temporal and the zone, calendar data and text of a locale this model has no rows for.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::datetime_pattern::{self, Outcome};
use crate::runtime::host_ref::{HostKind, HostRef, Methods, instance_of_class};
use crate::runtime::{MethodRef, NativeError, StdHost, Value};

/// What `Object` gives a `DateTimeFormatter`: `toString` is the printer's text, `equals` is
/// identity (a handle is one object per key), `hashCode` an identity hash the host cannot know.
pub(crate) const METHODS: Methods = Methods {
    to_string: |handle, _| Ok(parts(handle).and_then(|(_, pattern, _)| printer(&pattern))),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::DateTimeFormatter => {
                Some(other.key() == handle.key())
            }
            Value::Ref(None) => Some(false),
            Value::Ref(Some(marker)) if crate::runtime::value_class::is_plain_string(marker) => Some(false),
            _ => None,
        })
    },
    instance_of: instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

const OWNER: &str = "java/time/format/DateTimeFormatter";

static NEXT: AtomicU64 = AtomicU64::new(0);

fn thrown(class: &str, message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message: Some(message.to_owned()),
        frame: None,
    }
}

/// The text of the printer `pattern` builds (`None` for a pattern this model has no row for).
fn printer(pattern: &str) -> Option<String> {
    match datetime_pattern::parse(pattern) {
        Outcome::Formatter(text) => Some(text),
        Outcome::Rejected(_) | Outcome::Unmodelled => None,
    }
}

/// A new formatter object: its serial, pattern and locale (`Value::Ref(None)`: the default).
fn new_handle(pattern: &str, locale: Value) -> Value {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    Value::Host(HostRef::of_values(
        HostKind::DateTimeFormatter,
        &[
            Value::Long(i64::try_from(serial).unwrap_or(i64::MAX)),
            Value::Ref(Some(pattern.to_owned())),
            locale,
        ],
    ))
}

/// A handle's serial, pattern and locale.
fn parts(handle: &HostRef) -> Option<(i64, String, Value)> {
    if handle.kind() != HostKind::DateTimeFormatter {
        return None;
    }
    let values = handle.values()?;
    match values.as_slice() {
        [
            Value::Long(serial),
            Value::Ref(Some(pattern)),
            locale @ (Value::Ref(None) | Value::Host(_)),
        ] => Some((*serial, pattern.clone(), locale.clone())),
        _ => None,
    }
}

/// A `Locale` handle's key: what `Locale.equals` compares in the locales this model holds.
fn locale_key(value: &Value) -> Option<(&str, &str)> {
    crate::runtime::host_jdk_constant::locale_parts(value)
}

/// `DateTimeFormatter.ofPattern`; `None` for any other call.
pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != OWNER || r.name != "ofPattern" {
        return None;
    }
    let with_locale = match r.descriptor.as_str() {
        "(Ljava/lang/String;)Ljava/time/format/DateTimeFormatter;" => false,
        "(Ljava/lang/String;Ljava/util/Locale;)Ljava/time/format/DateTimeFormatter;" => true,
        _ => return None,
    };
    let counted = |host: &mut StdHost| Some(host.unknown_host_call(r));
    let pattern = match args.first() {
        Some(Value::Ref(Some(text))) if crate::runtime::value_class::is_plain_string(text) => text,
        // `Objects.requireNonNull(pattern, "pattern")`, before the locale is looked at.
        Some(Value::Ref(None)) => {
            return Some(Err(thrown("java/lang/NullPointerException", "pattern")));
        }
        _ => return counted(host),
    };
    let message = match datetime_pattern::parse(pattern) {
        Outcome::Formatter(_) => None,
        Outcome::Rejected(message) => Some(message),
        Outcome::Unmodelled => return counted(host),
    };
    if with_locale {
        match args.get(1) {
            Some(locale) if locale_key(locale).is_some() => {}
            // The pattern is read first, so a bad pattern throws before a missing locale does.
            Some(Value::Ref(None)) if message.is_none() => {
                return Some(Err(thrown("java/lang/NullPointerException", "locale")));
            }
            Some(Value::Ref(None)) => {}
            _ => return counted(host),
        }
    } else if args.len() != 1 {
        return counted(host);
    }
    if let Some(message) = message {
        return Some(Err(thrown("java/lang/IllegalArgumentException", &message)));
    }
    let locale = if with_locale {
        args[1].clone()
    } else {
        Value::Ref(None)
    };
    Some(Ok(new_handle(pattern, locale)))
}

/// A call on a formatter handle; `None` when `receiver` is none.
pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    let (_, pattern, locale) = parts(handle)?;
    // What `Object` gives every class is the kind's row (`host_ref.rs`), not a formatter call.
    if matches!(
        r.name.as_str(),
        "toString" | "hashCode" | "equals" | "getClass"
    ) {
        return None;
    }
    let counted = |host: &mut StdHost| Some(host.unknown_host_call(r));
    if r.owner != OWNER {
        return counted(host);
    }
    let answer = match (r.name.as_str(), r.descriptor.as_str()) {
        ("getLocale", "()Ljava/util/Locale;") if !matches!(locale, Value::Ref(None)) => {
            Some(Ok(locale))
        }
        ("withLocale", "(Ljava/util/Locale;)Ljava/time/format/DateTimeFormatter;") => {
            match (&locale, args.first()) {
                // Whether the host's default locale is `locale` decides if the receiver comes back.
                (Value::Ref(None), _) => None,
                (_, Some(Value::Ref(None))) => {
                    Some(Err(thrown("java/lang/NullPointerException", "locale")))
                }
                (held, Some(given)) => match (locale_key(held), locale_key(given)) {
                    (Some(held_key), Some(given_key)) if held_key == given_key => {
                        Some(Ok(receiver.clone()))
                    }
                    (Some(_), Some(_)) => Some(Ok(new_handle(&pattern, given.clone()))),
                    _ => None,
                },
                _ => None,
            }
        }
        ("getZone", "()Ljava/time/ZoneId;")
        | ("getChronology", "()Ljava/time/chrono/Chronology;")
        | ("getResolverFields", "()Ljava/util/Set;") => Some(Ok(Value::Ref(None))),
        _ => None,
    };
    match answer {
        Some(result) => Some(result),
        None => counted(host),
    }
}
