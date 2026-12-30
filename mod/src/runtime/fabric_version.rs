//! Fabric Loader's `SemanticVersion` (`SemanticVersionImpl(text, false)` in Fabric Loader 0.20.1,
//! SHA-256 `d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad`).
//!
//! `ModMetadata.getVersion()` is `Version.parse(text)` (`V1ModMetadataParser` and
//! `BuiltinModMetadata`): a `SemanticVersionImpl` when `SemanticVersionImpl(text, false)`
//! accepts the text, else a `StringVersion`.
//!
//! This module implements a strict allow-list subset of `SemanticVersionImpl(text, false)` where
//! every accepted text is proven identical to Fabric Loader 0.20.1 (`OracleFabricVersion` run under
//! `unshare -rn`, 2026-12-08, plus `tests/fixtures/fabric_semantic_version/java25.txt`):
//! - One or more dot-separated non-negative `i32` components (`0` or `[1-9][0-9]*`, no leading
//!   zeros so `buildFriendlyName()` always equals the input text verbatim).
//! - Optional `-<prerelease>` matching the non-empty branch of `SemanticVersionImpl.DOT_SEPARATED_ID`
//!   (`[-0-9A-Za-z]+(\.[-0-9A-Za-z]+)*`).
//! - Optional `+<build>` with a non-empty build string.
//!
//! Every other text returns `None` here (leading-zero components like `"01.02"`, which Fabric
//! accepts and re-spells, or an empty prerelease or build like `"1.0.0-"` / `"1.0.0+"`, which it
//! accepts too).
//!
//! wave-1220 P2: a text the constructor surely refuses ([`string_version_certain`]: a component
//! `Integer.parseInt` throws on, such as `"4.2.2a"`, `"release-3.4.14-7"`, `"v1.0.0"` or
//! `"2147483648"`; a prerelease outside `DOT_SEPARATED_ID`; a leading or trailing `.`; an empty
//! component) is a `StringVersion` (`VersionParser.parse` catches the exception and builds
//! one): [`mod_string_version`]'s `HostKind::FabricStringVersion` handle, whose
//! `getFriendlyString` and `toString` are the text. A text Decaf cannot decide (a non-ASCII
//! character in a component, which `parseInt` may read as a digit) stays counted at
//! `ModMetadata.getVersion()`.
//!
//! Answered on a metadata handle: `getFriendlyString`, `toString`, `getVersionComponentCount`,
//! `getVersionComponent(int)` (negative: `RuntimeException`; at or past the count: `0`),
//! `getPrereleaseKey`, `getBuildKey` (`java.util.Optional<String>`), `hasWildcard` (`false`), and
//! `instanceof` of `Version`, `SemanticVersion` and `Comparable`. Counted: `compareTo`, `equals`,
//! and `hashCode`. On the exact client, fresh numeric results from `Version.parse`
//! and `SemanticVersion.parse` support pairwise comparison (see below).

use crate::runtime::host_ref::{HostKind, HostRef};
use crate::runtime::{MethodRef, NativeError, Value, host_optional};

const VERSION: &str = "net/fabricmc/loader/api/Version";
const SEMANTIC_VERSION: &str = "net/fabricmc/loader/api/SemanticVersion";

pub(crate) const PREDICATE: &str = "net/fabricmc/loader/api/metadata/version/VersionPredicate";
pub(crate) const ANY_PREDICATE: &str =
    "net/fabricmc/loader/impl/util/version/VersionPredicateParser$AnyVersionPredicate";
const JDK_PREDICATE: &str = "java/util/function/Predicate";
pub(crate) const SINGLE_PREDICATE: &str =
    "net/fabricmc/loader/impl/util/version/VersionPredicateParser$SingleVersionPredicate";
const PREDICATE_TERM: &str =
    "net/fabricmc/loader/api/metadata/version/VersionPredicate$PredicateTerm";

/// Loader 0.20.1 VersionPredicateParser.parse(String), offsets 0..78 and 550..562.
/// Only the zero-term case has a single, stateless, canonical runtime object.
/// Java split(" ") followed by String.trim() is narrower than split_whitespace().
pub(crate) fn parse_unbounded(args: &[Value]) -> Option<Value> {
    let [Value::Ref(Some(text))] = args else {
        return None;
    };
    text.split(' ')
        .all(|part| matches!(part.trim_matches(|c: char| c <= ' '), "" | "*"))
        .then(|| Value::Host(HostRef::new(HostKind::FabricAnyVersionPredicate, "")))
}

pub(crate) const PREDICATE_METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |_, _| Ok(Some("*".into())),
    instance_of: |_, wanted, _| {
        Some(matches!(
            wanted,
            ANY_PREDICATE | PREDICATE | JDK_PREDICATE | "java/lang/Object"
        ))
    },
    crosses_jars: |_, _| true,
    ..crate::runtime::host_fabric_runtime::OBJECT_METHODS
};

/// The erased bridge casts to Version before the typed method returns true.
/// Keep unknowns, raw non-versions, other methods and overloads counted.
fn predicate_call(r: &MethodRef, args: &[Value]) -> Call {
    match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (PREDICATE | JDK_PREDICATE | ANY_PREDICATE, "test", "(Ljava/lang/Object;)Z")
        | (ANY_PREDICATE, "test", "(Lnet/fabricmc/loader/api/Version;)Z") => match args {
            [Value::Ref(None)] => Call::Answer(Ok(Value::Int(1))),
            [Value::Host(h)] if h.kind() == HostKind::FabricVersion => {
                Call::Answer(Ok(Value::Int(1)))
            }
            _ => Call::Counted,
        },
        (
            "java/lang/Object" | PREDICATE | JDK_PREDICATE | ANY_PREDICATE,
            "getClass" | "equals" | "hashCode" | "toString",
            _,
        ) => Call::Other,
        _ => Call::Counted,
    }
}

/// Loader 0.20.1 `VersionPredicateParser.parse(String)` of exactly one term, an operator (or
/// none: equality) and a version of the [`parse_semantic`] subset: each call makes a new
/// `SingleVersionPredicate` (offsets 526-583). Several terms, a wildcard, a `StringVersion`
/// and every text the parser throws on return `None`.
pub(crate) fn parse_single(args: &[Value], next: &mut usize) -> Option<Value> {
    let [Value::Ref(Some(text))] = args else {
        return None;
    };
    let mut terms = text
        .split(' ')
        .map(|part| part.trim_matches(|c: char| c <= ' '))
        .filter(|part| !matches!(*part, "" | "*"));
    let (Some(term), None) = (terms.next(), terms.next()) else {
        return None;
    };
    let version = [">=", "<=", ">", "<", "=", "~", "^"]
        .iter()
        .find_map(|operator| term.strip_prefix(operator))
        .unwrap_or(term);
    parse_semantic(version)?;
    let number = *next;
    *next = number.checked_add(1)?;
    Some(Value::Host(HostRef::of_values(
        HostKind::FabricSingleVersionPredicate,
        &[Value::Long(number as i64), Value::Ref(Some(term.into()))],
    )))
}

/// `SingleVersionPredicate.test` on a version Decaf holds. A null version throws there, and a
/// `StringVersion` compares otherwise: both counted, as is every other member.
fn single_predicate_call(r: &MethodRef, handle: &HostRef, args: &[Value]) -> Call {
    let test = matches!(
        (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
        (
            PREDICATE | JDK_PREDICATE | SINGLE_PREDICATE,
            "test",
            "(Ljava/lang/Object;)Z"
        ) | (
            SINGLE_PREDICATE,
            "test",
            "(Lnet/fabricmc/loader/api/Version;)Z"
        )
    );
    if test
        && let [Value::Long(_), Value::Ref(Some(term))] = handle.held()
        && let [Value::Host(version)] = args
        && version.kind() == HostKind::FabricVersion
        && let [_, Value::Ref(Some(text))] = version.held()
        && parse_semantic(text).is_some()
        && let Some(matches) = crate::runtime::nested_jars::fabric_predicate_matches(term, Some(text))
    {
        return Call::Answer(Ok(Value::Int(matches.into())));
    }
    if r.name == "getClass" {
        return Call::Other;
    }
    Call::Counted
}

/// `equals`, `hashCode` and `toString` read the operator and the version: counted.
pub(crate) const SINGLE_PREDICATE_METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |_, _, _| Ok(None),
    instance_of: |_, wanted, _| {
        Some(matches!(
            wanted,
            SINGLE_PREDICATE | PREDICATE | PREDICATE_TERM | JDK_PREDICATE | "java/lang/Object"
        ))
    },
    crosses_jars: |_, _| true,
    ..crate::runtime::host_fabric_runtime::OBJECT_METHODS
};

struct Parsed<'a> {
    components: Vec<i32>,
    prerelease: Option<&'a str>,
    build: Option<&'a str>,
}

fn is_nonempty_dot_separated_id(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn parse_component(segment: &str) -> Option<i32> {
    if segment == "0" {
        return Some(0);
    }
    let bytes = segment.as_bytes();
    if bytes.is_empty() || !matches!(bytes[0], b'1'..=b'9') {
        return None;
    }
    if !bytes[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    segment.parse::<i32>().ok()
}

fn parse_semantic(text: &str) -> Option<Parsed<'_>> {
    if text.is_empty() {
        return None;
    }
    let (before_build, build) = match text.split_once('+') {
        Some((head, build)) => {
            if build.is_empty() {
                return None;
            }
            (head, Some(build))
        }
        None => (text, None),
    };
    let (version_part, prerelease) = match before_build.split_once('-') {
        Some((head, pre)) => {
            if !is_nonempty_dot_separated_id(pre) {
                return None;
            }
            (head, Some(pre))
        }
        None => (before_build, None),
    };
    if version_part.is_empty() {
        return None;
    }
    let mut components = Vec::new();
    for segment in version_part.split('.') {
        components.push(parse_component(segment)?);
    }
    Some(Parsed {
        components,
        prerelease,
        build,
    })
}

/// The `Version` a mod reads for `(mod_id, text)`: a canonical handle per mod for a text accepted
/// by the allow-listed `SemanticVersionImpl(text, false)` grammar, `None` otherwise.
///
/// Real Fabric Loader stores each mod's parsed `Version` in a final field of `V1ModMetadata` /
/// `BuiltinModMetadata`, so repeated `getVersion()` calls on one mod return the exact same object
/// (`==`), while two distinct mods with the same version text have distinct objects.
pub(crate) fn mod_version(mod_id: &str, text: &str) -> Option<Value> {
    parse_semantic(text).map(|_| {
        Value::Host(HostRef::of_values(
            HostKind::FabricVersion,
            &[
                Value::Ref(Some(mod_id.to_owned())),
                Value::Ref(Some(text.to_owned())),
            ],
        ))
    })
}

#[cfg(test)]
pub(crate) fn version_value(text: &str) -> Option<Value> {
    mod_version("", text)
}

/// Fabric Loader 0.20.1's `StringVersion` (`javap`: `implements Version`, one final `version`
/// field; `getFriendlyString` and `toString` return it; `equals` compares it with another
/// `StringVersion`'s; `compareTo` compares the two friendly strings; `hashCode` is `Object`'s).
pub(crate) const STRING_VERSION: &str = "net/fabricmc/loader/impl/util/version/StringVersion";

/// Every type a `StringVersion` is (`Version extends Comparable<Version>`).
const STRING_VERSION_SUPERTYPES: &[&str] = &[
    STRING_VERSION,
    VERSION,
    "java/lang/Comparable",
    "java/lang/Object",
];

/// wave-1220 P2: whether Fabric Loader 0.20.1's `VersionParser.parse(text, false)` surely builds a
/// `StringVersion` for `text`, that is whether `new SemanticVersionImpl(text, false)` surely
/// throws (`VersionParser.parse` catches `VersionParsingException`, the only exception the
/// constructor lets out: it wraps `parseInt`'s `NumberFormatException`). The constructor
/// (`javap -c`, offsets 4-445; `storeX` false skips the wildcard branch):
/// 1. the build is everything after the first `+` (never checked); the prerelease everything
///    after the first `-` of the rest; the rest is the version part;
/// 2. a prerelease must match `DOT_SEPARATED_ID`, `|[-0-9A-Za-z]+(\.[-0-9A-Za-z]+)*` (the empty
///    string included);
/// 3. the version part must not end or start with `.`;
/// 4. `split("\\.")` (no trailing empty strings left, after 3) gives the components; each must be
///    non-empty after `trim()` (which drops chars up to U+0020) and an `Integer.parseInt`: an
///    optional sign (never here: `+` and `-` were cut) and decimal digits in `int` range.
///
/// Any failure throws, whatever else the text holds, so one sure failure decides. `parseInt` reads
/// every Unicode decimal digit (`Character.digit`), so a component holding a non-ASCII character
/// is no sure failure here; an ASCII character other than `0`-`9` is (its `digit` is -1 in radix
/// 10). An empty text is no version at all (Fabric refuses it before parsing): `false`. So is a
/// text holding U+FFFD, which may stand for a lone surrogate the document held: the friendly
/// string would not be Fabric's.
pub(crate) fn string_version_certain(text: &str) -> bool {
    if text.is_empty() || text.contains('\u{FFFD}') {
        return false;
    }
    let rest = text.split_once('+').map_or(text, |(rest, _)| rest);
    let (core, prerelease) = match rest.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (rest, None),
    };
    // `DOT_SEPARATED_ID` matches the empty string, or identifiers joined by single dots.
    if let Some(prerelease) = prerelease
        && !prerelease.is_empty()
        && !is_nonempty_dot_separated_id(prerelease)
    {
        return true;
    }
    if core.ends_with('.') || core.starts_with('.') {
        return true;
    }
    // `"".split("\\.")` is `[""]`; with no leading or trailing `.` left, Rust's split agrees.
    core.split('.').any(|component| {
        let trimmed = component.trim_matches(|c: char| c <= ' ');
        if trimmed.is_empty() {
            return true;
        }
        if component
            .bytes()
            .any(|b| b.is_ascii() && !b.is_ascii_digit())
        {
            return true;
        }
        // All ASCII digits: out of `int` range is `parseInt`'s `NumberFormatException`.
        component.is_ascii() && component.parse::<i32>().is_err()
    })
}

/// wave-1220 P2: the `StringVersion` mod `mod_id`'s metadata holds for `text`, where Fabric surely
/// builds one ([`string_version_certain`]): one object per mod, as `V1ModMetadata.version` is
/// one final field, keyed `[mod_id, text]` like [`mod_version`]'s.
pub(crate) fn mod_string_version(mod_id: &str, text: &str) -> Option<Value> {
    string_version_certain(text).then(|| {
        Value::Host(HostRef::of_values(
            HostKind::FabricStringVersion,
            &[
                Value::Ref(Some(mod_id.to_owned())),
                Value::Ref(Some(text.to_owned())),
            ],
        ))
    })
}

/// The text of a [`mod_string_version`] handle.
fn string_version_text(handle: &HostRef) -> Option<String> {
    match handle.values().as_deref() {
        Some([_, Value::Ref(Some(text))]) if handle.kind() == HostKind::FabricStringVersion => {
            Some(text.clone())
        }
        _ => None,
    }
}

/// A call on a `StringVersion` handle: `getFriendlyString` is the text; `toString`, `getClass`,
/// `equals`, `hashCode` and `compareTo` go to [`STRING_VERSION_METHODS`] (`toString` answered,
/// the others counted: `equals` and `compareTo` read the other operand's class or friendly
/// string, which may be a mod's own `Version`, and `hashCode` is `Object`'s identity hash).
fn string_version_call(r: &MethodRef, handle: &HostRef, args: &[Value]) -> Call {
    let version_owner = matches!(r.owner.as_str(), VERSION | STRING_VERSION);
    match (r.name.as_str(), r.descriptor.as_str(), args) {
        ("getFriendlyString", "()Ljava/lang/String;", []) if version_owner => {
            match string_version_text(handle) {
                Some(text) => Call::Answer(Ok(Value::Ref(Some(text)))),
                None => Call::Counted,
            }
        }
        (
            "getClass" | "toString" | "hashCode" | "equals" | "compareTo",
            "()Ljava/lang/Class;"
            | "()Ljava/lang/String;"
            | "()I"
            | "(Ljava/lang/Object;)Z"
            | "(Ljava/lang/Object;)I"
            | "(Lnet/fabricmc/loader/api/Version;)I",
            _,
        ) if version_owner
            || r.owner == "java/lang/Object"
            || r.owner == "java/lang/Comparable" =>
        {
            Call::Other
        }
        _ => Call::Counted,
    }
}

/// `StringVersion` handles: the text is `toString`; `equals`, `hashCode` and `compareTo` counted.
/// The class is exact, so `instanceof` is `true` for its four types and `false` for any other.
pub(crate) const STRING_VERSION_METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |handle, _| Ok(string_version_text(handle)),
    hash_code: |_, _| Ok(None),
    equals: |_, _, _| Ok(None),
    instance_of: |_, wanted, _| Some(STRING_VERSION_SUPERTYPES.contains(&wanted)),
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// Loader 0.20.1 VersionParser.parse(text, false) and parseSemantic(text)
/// both construct SemanticVersionImpl(text, false) at offset 21. Each
/// parse constructs a new object, even for the same text. An allocation
/// number cannot alias a metadata version's String provider id.
pub(crate) fn parse_client(args: &[Value], next: &mut usize) -> Option<Value> {
    let [Value::Ref(Some(text))] = args else {
        return None;
    };
    let parsed = parse_semantic(text)?;
    if parsed.prerelease.is_some() || !text.is_ascii() {
        return None;
    }
    let number = *next;
    *next = number.checked_add(1)?;
    Some(Value::Host(HostRef::of_values(
        HostKind::FabricVersion,
        &[Value::Long(number as i64), args[0].clone()],
    )))
}

impl HostRef {
    /// Fresh parser results have no root in FabricLoader's metadata.
    pub fn is_parsed_fabric_version(&self) -> bool {
        self.kind() == HostKind::FabricVersion
            && matches!(self.held(), [Value::Long(_), Value::Ref(Some(_))])
    }
}

// SemanticVersionImpl.compareTo, offsets 21..129 and 354. Compare only
// releases we parsed ourselves. Components past the end are zero, build
// metadata is ignored, and Integer.compare returns exactly -1, 0 or 1.
fn compare_parsed(left: &HostRef, right: &HostRef) -> Option<i32> {
    let components = |h: &HostRef| {
        let [Value::Long(_), Value::Ref(Some(text))] = h.held() else {
            return None;
        };
        let parsed = parse_semantic(text)?;
        (h.is_parsed_fabric_version() && parsed.prerelease.is_none()).then_some(parsed.components)
    };
    let a = components(left)?;
    let b = components(right)?;
    let len = a.len().max(b.len());
    let padded = |v: Vec<i32>| v.into_iter().chain(std::iter::repeat(0)).take(len);
    Some(padded(a).cmp(padded(b)) as i32)
}

/// Extract the original version text from a `HostKind::FabricVersion` handle.
fn version_text(handle: &HostRef) -> Option<String> {
    // A parsed version's friendly string is cached by the real object.
    // Do not expose a copied String with unverified reference identity.
    if handle.is_parsed_fabric_version() {
        return None;
    }
    match handle.values().as_deref() {
        Some([_, Value::Ref(Some(text))]) => Some(text.clone()),
        _ => Some(handle.key().to_owned()),
    }
}

/// Exact runtime class in Fabric Loader 0.20.1 (`SemanticVersionImpl(text, false)`).
pub(crate) const SEMANTIC_VERSION_IMPL: &str =
    "net/fabricmc/loader/impl/util/version/SemanticVersionImpl";
/// Deprecated superclass of `SemanticVersionImpl` in Fabric Loader 0.20.1 (`javap`).
const DEPRECATED_SEMANTIC_VERSION_IMPL: &str =
    "net/fabricmc/loader/util/version/SemanticVersionImpl";

const SEMANTIC_VERSION_SUPERTYPES: &[&str] = &[
    SEMANTIC_VERSION_IMPL,
    DEPRECATED_SEMANTIC_VERSION_IMPL,
    SEMANTIC_VERSION,
    VERSION,
    "java/lang/Comparable",
    "java/lang/Object",
];

fn version_instance_of(
    _: &HostRef,
    wanted: &str,
    hierarchy: &dyn crate::runtime::host_ref::ClassHierarchy,
) -> Option<bool> {
    if SEMANTIC_VERSION_SUPERTYPES.contains(&wanted)
        || hierarchy.is_instance(SEMANTIC_VERSION_IMPL, wanted) == Some(true)
    {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false)
        || crate::runtime::host_ref::exact_class_rules_out(SEMANTIC_VERSION_IMPL, wanted))
    .then_some(false)
}

/// What a call on a version handle is.
pub(crate) enum Call {
    /// Not a version handle.
    Other,
    /// A version handle's call not in the allow-list: counted.
    Counted,
    /// Answered.
    Answer(Result<Value, NativeError>),
}

fn is_version_owner(owner: &str) -> bool {
    matches!(
        owner,
        VERSION | SEMANTIC_VERSION | SEMANTIC_VERSION_IMPL | DEPRECATED_SEMANTIC_VERSION_IMPL
    )
}

/// An instance call whose receiver may be a version handle.
pub(crate) fn instance_call(r: &MethodRef, receiver: &Value, args: &[Value]) -> Call {
    let Value::Host(handle) = receiver else {
        return Call::Other;
    };
    if handle.kind() == HostKind::FabricAnyVersionPredicate {
        return if handle.key().is_empty() {
            predicate_call(r, args)
        } else {
            Call::Counted
        };
    }
    if handle.kind() == HostKind::FabricSingleVersionPredicate {
        return single_predicate_call(r, handle, args);
    }
    if handle.kind() == HostKind::FabricStringVersion {
        return string_version_call(r, handle, args);
    }
    if handle.kind() != HostKind::FabricVersion {
        return Call::Other;
    }
    if handle.is_parsed_fabric_version()
        && (is_version_owner(&r.owner) || r.owner == "java/lang/Comparable")
        && r.name == "compareTo"
        && matches!(
            r.descriptor.as_str(),
            "(Ljava/lang/Object;)I" | "(Lnet/fabricmc/loader/api/Version;)I"
        )
    {
        // The model runtime also reaches METHODS directly for Comparable.
        return Call::Other;
    }
    let Some(text) = version_text(handle) else {
        return Call::Counted;
    };
    let Some(parsed) = parse_semantic(&text) else {
        return Call::Counted;
    };
    // Object methods (`getClass`, `toString`, `equals`, `hashCode`) and `Comparable.compareTo`
    // fall through to `StdHost` / `host_object_method` (`METHODS`), whether dispatched through
    // `Object`/`Comparable`, the API interfaces, or the exact `SemanticVersionImpl` shim.
    if matches!(
        (r.name.as_str(), r.descriptor.as_str()),
        ("getClass", "()Ljava/lang/Class;")
            | ("toString", "()Ljava/lang/String;")
            | ("hashCode", "()I")
            | ("equals", "(Ljava/lang/Object;)Z")
            | ("compareTo", "(Ljava/lang/Object;)I")
            | ("compareTo", "(Lnet/fabricmc/loader/api/Version;)I")
    ) && (r.owner == "java/lang/Object"
        || r.owner == "java/lang/Comparable"
        || is_version_owner(&r.owner))
    {
        return Call::Other;
    }
    if !is_version_owner(&r.owner) {
        return Call::Counted;
    }
    let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
        ("getFriendlyString", "()Ljava/lang/String;", []) => Value::Ref(Some(text)),
        ("getVersionComponentCount", "()I", []) => Value::Int(parsed.components.len() as i32),
        ("getVersionComponent", "(I)I", [Value::Int(index)]) => {
            if *index < 0 {
                return Call::Answer(Err(NativeError::UncaughtException {
                    class: "java/lang/RuntimeException".into(),
                    message: Some("Tried to access negative version number component!".into()),
                    frame: None,
                }));
            }
            Value::Int(parsed.components.get(*index as usize).copied().unwrap_or(0))
        }
        ("getPrereleaseKey", "()Ljava/util/Optional;", []) => key(parsed.prerelease),
        ("getBuildKey", "()Ljava/util/Optional;", []) => key(parsed.build),
        ("hasWildcard", "()Z", []) => Value::Int(0),
        _ => return Call::Counted,
    };
    Call::Answer(Ok(answer))
}

fn key(text: Option<&str>) -> Value {
    match text {
        Some(text) => host_optional::optional_wrap(Value::Ref(Some(text.to_owned()))),
        None => host_optional::empty_optional(),
    }
}

/// `Version` handles never `equals` or hash here: counted.
pub(crate) const METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |handle, _| Ok(version_text(handle)),
    hash_code: |_, _| Ok(None),
    equals: |_, _, _| Ok(None),
    instance_of: version_instance_of,
    crosses_jars: |_, _| true,
    compare_to: Some(|left, other, _| {
        let Value::Host(right) = other else {
            return Ok(None);
        };
        Ok(compare_parsed(left, right))
    }),
};

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, desc: &str) -> MethodRef {
        MethodRef {
            owner: SEMANTIC_VERSION.into(),
            name: name.into(),
            descriptor: desc.into(),
        }
    }

    /// wave-1220 P2: the texts `SemanticVersionImpl(text, false)` surely refuses (the
    /// constructor's checks, `string_version_certain`), and those it accepts or may accept.
    /// `decaf-hotspot`'s `the_version_classifier_agrees_with_fabrics_parser` runs the same kinds
    /// of text through the real loader.
    #[test]
    fn string_versions_are_the_constructors_sure_refusals() {
        for text in [
            "abc",
            "x",
            "4.2.2a",
            "release-3.4.14-7",
            "v1.0.0",
            "1.x",
            "1..0",
            "1.0.",
            ".1",
            "-1",
            "+1",
            "1.0 ",
            " 1",
            "1.\t0",
            "2147483648",
            "1.2147483648",
            "1.0.0-be_ta",
            "1.0.0-a..b",
            "1.0-a_b+x",
            // A sure failure decides even beside a component `parseInt` may read.
            "\u{0663}.x",
        ] {
            assert!(string_version_certain(text), "{text:?}");
        }
        for text in [
            // No version at all, or a lone surrogate's stand-in.
            "",
            "a\u{FFFD}",
            // Accepted: semantic, re-spelled, empty prerelease or build, any build.
            "1.0.0",
            "2026.01.05",
            "01",
            "1.0.0-",
            "1.0.0+",
            "1.0.0+b+c",
            "1.0.0+not semantic!",
            "2147483647",
            // `parseInt` reads other Unicode digits (`Character.digit`): not decided here.
            "é",
            "1.\u{0663}",
        ] {
            assert!(!string_version_certain(text), "{text:?}");
        }
    }

    /// A `StringVersion` handle: one per mod and text, its class exact, `getFriendlyString` and
    /// `toString` the text, `instanceof` exact, `equals`/`hashCode`/`compareTo` counted.
    #[test]
    fn a_string_version_answers_its_text() {
        let a = mod_string_version("ctov", "4.2.2a").unwrap();
        assert_eq!(a, mod_string_version("ctov", "4.2.2a").unwrap());
        assert_ne!(a, mod_string_version("other", "4.2.2a").unwrap());
        assert_eq!(mod_string_version("ctov", "1.0.0"), None);
        let Value::Host(handle) = &a else {
            unreachable!()
        };
        assert_eq!(handle.class(), Some(STRING_VERSION));
        for owner in [VERSION, STRING_VERSION] {
            let r = MethodRef {
                owner: owner.into(),
                name: "getFriendlyString".into(),
                descriptor: "()Ljava/lang/String;".into(),
            };
            assert!(matches!(
                instance_call(&r, &a, &[]),
                Call::Answer(Ok(Value::Ref(Some(ref text)))) if text == "4.2.2a"
            ));
        }
        for (owner, name, descriptor) in [
            (VERSION, "toString", "()Ljava/lang/String;"),
            ("java/lang/Object", "hashCode", "()I"),
            (VERSION, "compareTo", "(Ljava/lang/Object;)I"),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert!(matches!(instance_call(&r, &a, &[]), Call::Other), "{name}");
        }
        for (owner, name, descriptor) in [
            (
                SEMANTIC_VERSION,
                "getFriendlyString",
                "()Ljava/lang/String;",
            ),
            (VERSION, "getVersionComponentCount", "()I"),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert!(
                matches!(instance_call(&r, &a, &[]), Call::Counted),
                "{name}"
            );
        }
        struct NoNested;
        impl crate::runtime::host_ref::Nested for NoNested {
            fn text_kept(&mut self, _: &crate::runtime::host_ref::HostRef) -> bool {
                true
            }
            fn hash(&mut self, _: &Value) -> Result<Option<i32>, NativeError> {
                Ok(None)
            }
            fn equals(&mut self, _: &Value, _: &Value) -> Result<Option<bool>, NativeError> {
                Ok(None)
            }
            fn text(&mut self, _: &Value) -> Result<Option<String>, NativeError> {
                Ok(None)
            }
        }
        let mut nested = NoNested;
        assert_eq!(
            (STRING_VERSION_METHODS.to_string)(handle, &mut nested).unwrap(),
            Some("4.2.2a".to_owned())
        );
        assert_eq!(
            (STRING_VERSION_METHODS.hash_code)(handle, &mut nested).unwrap(),
            None
        );
        assert!(STRING_VERSION_METHODS.compare_to.is_none());
    }

    #[test]
    fn fresh_numeric_versions_only() {
        let mut next = 7;
        let mut parse = |text: &str| parse_client(&[Value::Ref(Some(text.into()))], &mut next);
        for text in ["", "1.0-pre", "v1", "2147483648", "1+é", "01.0"] {
            assert_eq!(parse(text), None);
        }
        let first = parse("0.9.4").unwrap();
        assert_ne!(first, parse("0.9.4").unwrap());
        assert_ne!(first, mod_version("7", "0.9.4").unwrap());
        assert_eq!(next, 9);
        assert!(matches!(
            instance_call(
                &call("getFriendlyString", "()Ljava/lang/String;"),
                &first,
                &[]
            ),
            Call::Counted
        ));
    }

    /// Every term and version of the fixture, against the real loader's answers. Several terms,
    /// wildcards, non-semantic versions and texts the parser refuses are no predicate here.
    #[test]
    fn single_term_predicates_match_fabric_loader_oracle() {
        let fixture = crate::runtime::vendored_fabric_version_predicate_java25_txt::VENDORED_DATA;
        let mut lines = fixture.lines().filter(|line| !line.starts_with('#'));
        let versions: Vec<&str> = lines.next().unwrap().split(' ').skip(1).collect();
        let method = |owner: &str, argument: &str| MethodRef {
            owner: owner.into(),
            name: "test".into(),
            descriptor: format!("(L{argument};)Z"),
        };
        let mut next = 3;
        let mut terms = 0;
        for line in lines {
            let (term, expected) = line.split_once(' ').unwrap();
            assert_eq!(expected.len(), versions.len());
            let text = Value::Ref(Some(format!(" {term} *")));
            let predicate = parse_single(std::slice::from_ref(&text), &mut next).unwrap();
            assert_ne!(predicate, parse_single(&[text], &mut next).unwrap());
            for (version, expected) in versions.iter().zip(expected.bytes()) {
                for (owner, argument) in [
                    (JDK_PREDICATE, "java/lang/Object"),
                    (SINGLE_PREDICATE, VERSION),
                ] {
                    let answer = instance_call(
                        &method(owner, argument),
                        &predicate,
                        &[version_value(version).unwrap()],
                    );
                    assert!(
                        matches!(answer, Call::Answer(Ok(Value::Int(n))) if n == i32::from(expected - b'0')),
                        "{term} {version}"
                    );
                }
            }
            terms += 1;
        }
        assert_eq!((terms, next), (64, 3 + 128));
        for text in [
            "",
            "*",
            ">=",
            ">= 1",
            ">=1 <2",
            "1.x",
            ">=1.x",
            ">abc",
            "abc",
            ">=01",
            ">=1.0-",
            "\u{a0}>=1",
            ">=1\t<2",
        ] {
            assert_eq!(
                parse_single(&[Value::Ref(Some(text.into()))], &mut next),
                None,
                "{text:?}"
            );
        }
        assert_eq!(parse_single(&[Value::Ref(None)], &mut next), None);
        let one = parse_single(&[Value::Ref(Some(">=1".into()))], &mut next).unwrap();
        let test = method(JDK_PREDICATE, "java/lang/Object");
        for argument in [
            Value::Ref(None),
            Value::Ref(Some("2".into())),
            mod_string_version("m", "4.2.2a").unwrap(),
        ] {
            assert!(matches!(
                instance_call(&test, &one, &[argument]),
                Call::Counted
            ));
        }
        for name in ["toString", "hashCode", "equals", "getInterval", "getTerms"] {
            let mut other = test.clone();
            other.name = name.into();
            assert!(matches!(instance_call(&other, &one, &[]), Call::Counted));
        }
    }

    // Verified against Fabric Loader 0.20.1 (`fabric-loader-0.20.1.jar`, SHA-256
    // d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad) under
    // `unshare -rn` (OracleFabricVersion, 2026-12-08).
    #[test]
    fn accepted_semantic_versions_match_fabric_loader_oracle() {
        let cases: &[(&str, &[i32], Option<&str>, Option<&str>)] = &[
            ("0.12.3", &[0, 12, 3], None, None),
            ("26.3.5+fabric", &[26, 3, 5], None, Some("fabric")),
            ("1.4.0", &[1, 4, 0], None, None),
            ("31.14.0.72", &[31, 14, 0, 72], None, None),
            ("1.3.2+26.3", &[1, 3, 2], None, Some("26.3")),
            ("26.3.0.3", &[26, 3, 0, 3], None, None),
            ("26.3-2.1.1", &[26, 3], Some("2.1.1"), None),
            ("0.26.4+mc26.3", &[0, 26, 4], None, Some("mc26.3")),
            ("0.9.3+mc26.3", &[0, 9, 3], None, Some("mc26.3")),
            ("1.0.0-a.b+c+d", &[1, 0, 0], Some("a.b"), Some("c+d")),
            ("0.0.0", &[0, 0, 0], None, None),
            ("2147483647", &[2_147_483_647], None, None),
            ("1.0.0--a", &[1, 0, 0], Some("-a"), None),
            ("1.0.0+build_1", &[1, 0, 0], None, Some("build_1")),
        ];
        for &(text, comps, pre, build) in cases {
            let v = version_value(text).unwrap_or_else(|| panic!("{text} must be accepted"));
            let Call::Answer(Ok(friendly)) =
                instance_call(&call("getFriendlyString", "()Ljava/lang/String;"), &v, &[])
            else {
                panic!("{text} friendly");
            };
            assert_eq!(friendly, Value::Ref(Some(text.into())), "{text}");
            let Call::Answer(Ok(count)) =
                instance_call(&call("getVersionComponentCount", "()I"), &v, &[])
            else {
                panic!("{text} count");
            };
            assert_eq!(count, Value::Int(comps.len() as i32), "{text}");
            for (idx, &expected) in comps.iter().enumerate() {
                let Call::Answer(Ok(got)) = instance_call(
                    &call("getVersionComponent", "(I)I"),
                    &v,
                    &[Value::Int(idx as i32)],
                ) else {
                    panic!("{text} comp {idx}");
                };
                assert_eq!(got, Value::Int(expected), "{text}[{idx}]");
            }
            // Out-of-bounds positive indices return 0; negative indices throw RuntimeException.
            let Call::Answer(Ok(past)) = instance_call(
                &call("getVersionComponent", "(I)I"),
                &v,
                &[Value::Int(i32::MAX)],
            ) else {
                panic!("{text} past");
            };
            assert_eq!(past, Value::Int(0));
            let Call::Answer(Err(neg)) = instance_call(
                &call("getVersionComponent", "(I)I"),
                &v,
                &[Value::Int(i32::MIN)],
            ) else {
                panic!("{text} neg");
            };
            assert!(matches!(
                neg,
                NativeError::UncaughtException { ref class, .. }
                    if class == "java/lang/RuntimeException"
            ));
            let Call::Answer(Ok(got_pre)) =
                instance_call(&call("getPrereleaseKey", "()Ljava/util/Optional;"), &v, &[])
            else {
                panic!("{text} pre");
            };
            assert_eq!(got_pre, key(pre), "{text} pre");
            let Call::Answer(Ok(got_build)) =
                instance_call(&call("getBuildKey", "()Ljava/util/Optional;"), &v, &[])
            else {
                panic!("{text} build");
            };
            assert_eq!(got_build, key(build), "{text} build");
        }
    }

    #[test]
    fn non_allowlisted_or_string_version_texts_stay_counted() {
        for text in [
            "",
            "v1.0.0",
            "abc",
            "x",
            "1.0.0-",
            "1.0.0+",
            "1.0.0-+",
            "1.0.0-+build",
            "01.02.03",
            "2147483648",
            "1.0.0-a..b",
            "1.0.0-.a",
            "1.0.0-a.",
            "1.0.0-alpha_1",
            "1..0",
            ".1",
            "1.",
            "1.x",
            "1.0.0-beta.1 ",
            " 1.0.0",
        ] {
            assert_eq!(version_value(text), None, "{text:?} must stay counted");
        }
    }

    #[test]
    fn mod_version_is_canonical_per_mod_and_distinct_across_mods() {
        let a1 = mod_version("mod_a", "1.0.0").unwrap();
        let a2 = mod_version("mod_a", "1.0.0").unwrap();
        let b1 = mod_version("mod_b", "1.0.0").unwrap();
        let (Value::Host(ha1), Value::Host(ha2), Value::Host(hb1)) = (&a1, &a2, &b1) else {
            panic!("expected host handles");
        };
        assert_eq!(ha1.same_object(ha2), Some(true));
        assert_eq!(ha1.same_object(hb1), Some(false));
        // Fabric Loader 0.20.1 (`fabric-loader-0.20.1.jar`, `OracleFabricVersion`):
        // accepted semantic versions are `net.fabricmc.loader.impl.util.version.SemanticVersionImpl`.
        assert_eq!(ha1.class(), Some(SEMANTIC_VERSION_IMPL));
        assert_eq!(hb1.class(), Some(SEMANTIC_VERSION_IMPL));
        assert_eq!(version_text(ha1).as_deref(), Some("1.0.0"));
        assert_eq!(version_text(hb1).as_deref(), Some("1.0.0"));
    }
}
