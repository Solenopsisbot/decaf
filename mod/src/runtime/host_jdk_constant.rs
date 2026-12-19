//! JDK constants and small value objects as host handles (#156 P1b): `TimeUnit`,
//! `CodingErrorAction`, `Character.UnicodeBlock`, the `Locale` constants, a compiled `Pattern`
//! and NeoForge's `ArtifactVersion`. They were the text `time-unit/<NAME>`,
//! `coding-error-action/<NAME>`, `unicode-block/<NAME>`, `locale/<US|ROOT|ENGLISH>`,
//! `regex-pattern/<text>` and `artifact-version/<text>`, which a String could spell
//! (`String.valueOf("regex-pattern/x")` printed `x`). `charset/` is not here: open
//! contributor work (Gabbotampo's #4 and #6) is on it.
//!
//! * **`TimeUnit`** (an enum without constant bodies, so `final`), **`CodingErrorAction`** and
//!   **`UnicodeBlock`** (`final`, one instance per constant): key the constant's name, one key
//!   one object (canonical). `toString` is the name, `equals` identity, `hashCode` an identity
//!   hash (counted); `TimeUnit.compareTo` is the ordinals' difference (`Enum.compareTo`).
//! * **`Locale`** (`final`): key `<language>_<country>` (`Locale.US` is `en_US`, `ROOT` `_`).
//!   `equals` compares language and country, `hashCode` is `BaseLocale`'s
//!   (`jdk_locale_thread::locale_hash`), `toString` `en_US`. Java 25 caches locales:
//!   `Locale.of("en", "US")` and `forLanguageTag("en-US")` answer the `Locale.US` object.
//!   Every handle is a cached locale (the deprecated `new Locale(..)`, the only fresh one,
//!   is a jar object in `jdk_locale_thread.rs`), but the cache holds its entries softly, so
//!   one key is provably one object only for the `Locale` constants, which the class holds
//!   strongly: those keys are canonical, the rest are not. A future handle for `new Locale`
//!   needs a per-allocation key.
//! * **`Pattern`** (`final`): key `[serial, text]`, a serial per `compile`: one key one object.
//!   `toString`/`pattern()` is the text, `equals` identity, `hashCode` identity (counted).
//! * **`Predicate` from `Pattern.asPredicate()`**: key `[serial, text]`, a serial per call (the
//!   JDK builds a new lambda each time). Only `test(String)` is answered (`regex_calls.rs`); `toString`,
//!   `hashCode` and the class are counted (the JDK's is a hidden lambda class, `ClassRule::Unknown`),
//!   `instanceof` is `Object`/`Predicate` only, `equals` is identity.
//! * **`ArtifactVersion`** (NeoForge's `DefaultArtifactVersion`, Maven's `ComparableVersion`
//!   behind it): key its text, class unknown (`ArtifactVersion`, `Comparable` declared).
//!   `toString` is the text; `equals` is `compareTo == 0`: `true` for one text, counted for two
//!   (`1.0` equals `1.0.0`); `hashCode` counted. Never canonical.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::host_ref::{HostKind, HostRef, Methods, Nested, instance_of_class};
use crate::runtime::{NativeError, Value};

/// `TimeUnit`'s constants in declaration order (their ordinals).
pub(crate) const TIME_UNITS: [&str; 7] = [
    "NANOSECONDS",
    "MICROSECONDS",
    "MILLISECONDS",
    "SECONDS",
    "MINUTES",
    "HOURS",
    "DAYS",
];

fn key_of(value: &Value, kind: HostKind) -> Option<&str> {
    match value {
        Value::Host(handle) if handle.kind() == kind => Some(handle.key()),
        _ => None,
    }
}

/// The `TimeUnit` constant `name`.
pub(crate) fn time_unit(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::TimeUnit, name))
}

pub(crate) fn time_unit_name(value: &Value) -> Option<&str> {
    key_of(value, HostKind::TimeUnit)
}

pub(crate) fn rounding_mode(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::RoundingMode, name))
}

pub(crate) fn rounding_mode_name(value: &Value) -> Option<&str> {
    key_of(value, HostKind::RoundingMode)
}

/// The `CodingErrorAction` constant `name`.
pub(crate) fn coding_error_action(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::CodingErrorAction, name))
}

pub(crate) fn coding_error_action_name(value: &Value) -> Option<&str> {
    key_of(value, HostKind::CodingErrorAction)
}

/// `CodingErrorAction`'s three constants (`IGNORE`, `REPLACE`, `REPORT`).
pub(crate) fn coding_error_action_static(r: &crate::runtime::MethodRef) -> Option<Value> {
    (r.owner == "java/nio/charset/CodingErrorAction"
        && matches!(r.name.as_str(), "IGNORE" | "REPLACE" | "REPORT"))
    .then(|| coding_error_action(&r.name))
}

const STACK_WALKER_OPTIONS: [&str; 4] = [
    "RETAIN_CLASS_REFERENCE",
    "DROP_METHOD_INFO",
    "SHOW_REFLECT_FRAMES",
    "SHOW_HIDDEN_FRAMES",
];

/// Complete captured JDK enum universes, in declaration order. Other constant
/// families in this module are not necessarily enums or complete ordered lists.
pub(crate) fn enum_values(class: &str) -> Option<Vec<Value>> {
    match class {
        "java/util/concurrent/TimeUnit" => {
            Some(TIME_UNITS.iter().map(|name| time_unit(name)).collect())
        }
        "java/lang/StackWalker$Option" => Some(
            STACK_WALKER_OPTIONS
                .iter()
                .map(|name| stack_walker_option(name))
                .collect(),
        ),
        _ => None,
    }
}

/// The `StackWalker.Option` enum constant `name`.
pub(crate) fn stack_walker_option(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::StackWalkerOption, name))
}

pub(crate) fn stack_walker_option_name(value: &Value) -> Option<&str> {
    key_of(value, HostKind::StackWalkerOption)
}

fn stack_walker_option_compare(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<i32>, NativeError> {
    Ok(
        match (
            STACK_WALKER_OPTIONS
                .iter()
                .position(|name| *name == handle.key()),
            stack_walker_option_name(other).and_then(|name| {
                STACK_WALKER_OPTIONS
                    .iter()
                    .position(|candidate| *candidate == name)
            }),
        ) {
            (Some(own), Some(theirs)) => Some(own as i32 - theirs as i32),
            _ => None,
        },
    )
}

/// The `Character.UnicodeBlock` constant `name`.
pub(crate) fn unicode_block(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::UnicodeBlock, name))
}

pub(crate) fn unicode_block_name(value: &Value) -> Option<&str> {
    key_of(value, HostKind::UnicodeBlock)
}

/// `Locale`'s constant fields and their language and country (Java 25).
const LOCALE_CONSTANTS: [(&str, &str, &str); 22] = [
    ("ENGLISH", "en", ""),
    ("FRENCH", "fr", ""),
    ("GERMAN", "de", ""),
    ("ITALIAN", "it", ""),
    ("JAPANESE", "ja", ""),
    ("KOREAN", "ko", ""),
    ("CHINESE", "zh", ""),
    ("SIMPLIFIED_CHINESE", "zh", "CN"),
    ("TRADITIONAL_CHINESE", "zh", "TW"),
    ("FRANCE", "fr", "FR"),
    ("GERMANY", "de", "DE"),
    ("ITALY", "it", "IT"),
    ("JAPAN", "ja", "JP"),
    ("KOREA", "ko", "KR"),
    ("UK", "en", "GB"),
    ("US", "en", "US"),
    ("CANADA", "en", "CA"),
    ("CANADA_FRENCH", "fr", "CA"),
    ("ROOT", "", ""),
    ("CHINA", "zh", "CN"),
    ("PRC", "zh", "CN"),
    ("TAIWAN", "zh", "TW"),
];

/// The `Locale` constant field `name` (`Locale.US`...).
pub(crate) fn locale_constant(name: &str) -> Option<Value> {
    LOCALE_CONSTANTS
        .iter()
        .find(|(field, _, _)| *field == name)
        .map(|(_, language, country)| locale(language, country))
}

/// Whether a `Locale` key is one of the constants' (one object: the class holds it strongly,
/// so the cache always answers it).
pub(crate) fn locale_canonical(key: &str) -> bool {
    LOCALE_CONSTANTS
        .iter()
        .any(|(_, language, country)| key.split_once('_') == Some((language, country)))
}

/// `BaseLocale.getInstance`'s language: ASCII lower case, and the three codes ISO 639
/// renamed answer their new spelling (`Locale.of("iw")` is `he`).
fn cached_language(language: &str) -> String {
    let language = language.to_ascii_lowercase();
    match language.as_str() {
        "iw" => "he".to_owned(),
        "ji" => "yi".to_owned(),
        "in" => "id".to_owned(),
        _ => language,
    }
}

/// `Locale.of(language, country)`: the cached locale, `None` (counted) for text the key
/// cannot carry (anything but ASCII letters in the language, letters and digits in the
/// country).
pub(crate) fn locale_of(language: &str, country: &str) -> Option<Value> {
    if !language.bytes().all(|byte| byte.is_ascii_alphabetic())
        || !country.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(locale(
        &cached_language(language),
        &country.to_ascii_uppercase(),
    ))
}

/// `Locale.forLanguageTag(tag)` for the tags this model parses exactly: empty or `und` (the
/// root locale), or a two-letter language with an optional two-letter region. Anything else
/// (scripts, variants, extensions, numeric regions, ill-formed tags) is `None`: counted.
pub(crate) fn locale_for_tag(tag: &str) -> Option<Value> {
    if tag.is_empty() || tag.eq_ignore_ascii_case("und") {
        return Some(locale("", ""));
    }
    let (language, region) = tag.split_once('-').unwrap_or((tag, ""));
    let letters = |text: &str| text.len() == 2 && text.bytes().all(|b| b.is_ascii_alphabetic());
    if !letters(language) || !(region.is_empty() || letters(region)) {
        return None;
    }
    locale_of(language, region)
}

/// The `Locale` of `language` and `country`.
pub(crate) fn locale(language: &str, country: &str) -> Value {
    Value::Host(HostRef::new(
        HostKind::Locale,
        format!("{language}_{country}"),
    ))
}

/// The language and country of a `Locale` handle. The key is the runtime's: a language and a
/// country never hold `_`.
pub(crate) fn locale_parts(value: &Value) -> Option<(&str, &str)> {
    {
        let key = key_of(value, HostKind::Locale)?;
        Some(key.split_once('_').unwrap_or(("", key)))
    }
}

static NEXT_PATTERN: AtomicU64 = AtomicU64::new(0);

/// `Pattern.compile(text)`: a new object.
pub(crate) fn pattern(text: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::RegexPattern,
        &[
            Value::Long(NEXT_PATTERN.fetch_add(1, Ordering::Relaxed) as i64),
            Value::Ref(Some(text.to_owned())),
        ],
    ))
}

static NEXT_MATCHER: AtomicU64 = AtomicU64::new(0);

/// The serial the next `matcher` call takes: every matcher made so far has a smaller one.
pub(crate) fn next_matcher_serial() -> u64 {
    NEXT_MATCHER.load(Ordering::Relaxed)
}

/// `pattern.matcher(input)`: a new `Matcher` object per call, holding the pattern
/// text and the input. `fixed` says the input is a `String`, which never changes;
/// a `StringBuilder`'s text is copied, so a later append would show in Java's
/// matcher but not here. The calls it answers, and its search state, are
/// `regex_matcher.rs`'s; every other `Matcher` method is counted.
pub(crate) fn matcher(pattern: &str, input: &str, fixed: bool) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::RegexMatcher,
        &[
            Value::Long(NEXT_MATCHER.fetch_add(1, Ordering::Relaxed) as i64),
            Value::Ref(Some(pattern.to_owned())),
            Value::Ref(Some(input.to_owned())),
            Value::Int(i32::from(fixed)),
        ],
    ))
}

/// What a `Matcher` handle holds (see [`matcher`]).
pub(crate) struct MatcherParts {
    pub(crate) serial: u64,
    pub(crate) pattern: String,
    pub(crate) input: String,
    pub(crate) fixed: bool,
}

/// A matcher's serial and whether its input is fixed, without copying the
/// pattern and the input: what every call on a matcher needs, however long
/// its text.
pub(crate) fn matcher_identity(value: &Value) -> Option<(u64, bool)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::RegexMatcher {
        return None;
    }
    match handle.held() {
        [Value::Long(serial), _, _, Value::Int(fixed)] => Some((*serial as u64, *fixed != 0)),
        // A handle rebuilt from its key holds nothing: read it back.
        [] => matcher_parts(value).map(|parts| (parts.serial, parts.fixed)),
        _ => None,
    }
}

/// The parts of a `Matcher` handle.
pub(crate) fn matcher_parts(value: &Value) -> Option<MatcherParts> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::RegexMatcher {
        return None;
    }
    match <[Value; 4]>::try_from(handle.values()?) {
        Ok(
            [
                Value::Long(serial),
                Value::Ref(Some(pattern)),
                Value::Ref(Some(input)),
                Value::Int(fixed),
            ],
        ) => Some(MatcherParts {
            serial: serial as u64,
            pattern,
            input,
            fixed: fixed != 0,
        }),
        _ => None,
    }
}

/// The text of a `Pattern` handle.
pub(crate) fn pattern_text(value: &Value) -> Option<String> {
    let Value::Host(handle) = value else {
        return None;
    };
    handle_pattern(handle)
}

fn handle_pattern(handle: &HostRef) -> Option<String> {
    if handle.kind() != HostKind::RegexPattern {
        return None;
    }
    match <[Value; 2]>::try_from(handle.values()?) {
        Ok([_, Value::Ref(Some(text))]) => Some(text),
        _ => None,
    }
}

static NEXT_PREDICATE: AtomicU64 = AtomicU64::new(0);

/// `pattern.asPredicate()`: a new `Predicate` object (a serial per call, as the
/// JDK allocates a new lambda each time) carrying the pattern's text, so its
/// `test` can run the same `java_regex` engine `Matcher#matches` uses.
pub(crate) fn predicate(pattern: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::RegexPredicate,
        &[
            Value::Long(NEXT_PREDICATE.fetch_add(1, Ordering::Relaxed) as i64),
            Value::Ref(Some(pattern.to_owned())),
        ],
    ))
}

/// The pattern text of a `Predicate` handle.
pub(crate) fn predicate_text(value: &Value) -> Option<String> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::RegexPredicate {
        return None;
    }
    match <[Value; 2]>::try_from(handle.values()?) {
        Ok([_, Value::Ref(Some(text))]) => Some(text),
        _ => None,
    }
}

/// NeoForge's `ArtifactVersion` of `text`.
pub(crate) fn artifact_version(text: &str) -> Value {
    Value::Host(HostRef::new(HostKind::ArtifactVersion, text))
}

pub(crate) fn artifact_version_text(value: &Value) -> Option<&str> {
    key_of(value, HostKind::ArtifactVersion)
}

fn identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    })
}

fn name_text(handle: &HostRef, _: &mut dyn Nested) -> Result<Option<String>, NativeError> {
    Ok(Some(handle.key().to_owned()))
}

fn unknown_hash(_: &HostRef, _: &mut dyn Nested) -> Result<Option<i32>, NativeError> {
    Ok(None)
}

const CONSTANT_METHODS: Methods = Methods {
    to_string: name_text,
    hash_code: unknown_hash,
    equals: identity_equals,
    instance_of: instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// `Enum.compareTo`: the ordinals' difference.
fn time_unit_compare(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<i32>, NativeError> {
    let ordinal = |name: &str| TIME_UNITS.iter().position(|unit| *unit == name);
    Ok(
        match (
            ordinal(handle.key()),
            time_unit_name(other).and_then(ordinal),
        ) {
            (Some(own), Some(theirs)) => Some(own as i32 - theirs as i32),
            _ => None,
        },
    )
}

pub(crate) const TIME_UNIT_METHODS: Methods = Methods {
    compare_to: Some(time_unit_compare),
    ..CONSTANT_METHODS
};
pub(crate) const ROUNDING_MODE_METHODS: Methods = CONSTANT_METHODS;
pub(crate) const CODING_ERROR_ACTION_METHODS: Methods = CONSTANT_METHODS;
pub(crate) const STACK_WALKER_OPTION_METHODS: Methods = Methods {
    compare_to: Some(stack_walker_option_compare),
    ..CONSTANT_METHODS
};
pub(crate) const UNICODE_BLOCK_METHODS: Methods = CONSTANT_METHODS;

pub(crate) const LOCALE_METHODS: Methods =
    Methods {
        to_string: |handle, _| {
            Ok(handle.key().split_once('_').map(|(language, country)| {
                crate::runtime::jdk_locale_thread::locale_text(language, country)
            }))
        },
        hash_code: |handle, _| {
            Ok(handle.key().split_once('_').map(|(language, country)| {
                crate::runtime::jdk_locale_thread::locale_hash(language, country)
            }))
        },
        equals: |handle, other, _| {
            Ok(match other {
                Value::Host(other) if other.kind() == HostKind::Locale => {
                    Some(other.key() == handle.key())
                }
                // A jar's `new Locale(..)` is the host's to compare.
                other if crate::runtime::jar_object::object_key(other).is_some() => None,
                _ => Some(false),
            })
        },
        instance_of: instance_of_class,
        crosses_jars: |_, _| true,
        compare_to: None,
    };

/// A `Matcher`'s `toString` reports its region and last match, which the model
/// keeps only as a search position, and its hash is an identity hash: both are counted.
pub(crate) const MATCHER_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    ..CONSTANT_METHODS
};

pub(crate) const PATTERN_METHODS: Methods = Methods {
    to_string: |handle, _| Ok(handle_pattern(handle)),
    ..CONSTANT_METHODS
};

/// The types a `Pattern.asPredicate()` object surely is: its hidden lambda
/// class implements `Predicate` and nothing else.
pub(crate) fn predicate_types(_: &str) -> &'static [&'static str] {
    &["java/util/function/Predicate"]
}

/// `instanceof`/casts on a `Pattern.asPredicate()` object. The JDK 25 object is
/// a final hidden lambda class whose superclass is `Object` and whose only
/// interface is `Predicate` (`getInterfaces()` has the one entry), so it is an
/// `Object` and a `Predicate` and nothing else; its name and modifiers are not
/// modelled (`getClass()` is counted).
fn predicate_instance_of(
    _: &HostRef,
    wanted: &str,
    _: &dyn crate::runtime::host_ref::ClassHierarchy,
) -> Option<bool> {
    Some(matches!(
        wanted,
        "java/lang/Object" | "java/util/function/Predicate"
    ))
}

/// A `Predicate` from `Pattern.asPredicate()`: `toString`/`hashCode` and the
/// class are not modelled (counted); `equals` is identity.
pub(crate) const PREDICATE_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    instance_of: predicate_instance_of,
    ..CONSTANT_METHODS
};

pub(crate) fn artifact_version_types(_: &str) -> &'static [&'static str] {
    &[
        "org/apache/maven/artifact/versioning/ArtifactVersion",
        "java/lang/Comparable",
    ]
}

pub(crate) const ARTIFACT_VERSION_METHODS: Methods = Methods {
    to_string: name_text,
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::ArtifactVersion => {
                (other.key() == handle.key()).then_some(true)
            }
            // A jar's own `ArtifactVersion` compares through its own body.
            other if crate::runtime::jar_object::object_key(other).is_some() => None,
            _ => Some(false),
        })
    },
    crosses_jars: |_, _| true,
    ..crate::runtime::host_events::DECLARED_TYPE_METHODS
};

#[cfg(test)]
#[path = "host_jdk_constant_tests.rs"]
mod tests;
