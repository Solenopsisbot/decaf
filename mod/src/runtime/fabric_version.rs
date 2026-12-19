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
//! Every other text (all `StringVersion` texts such as `"v1.0.0"`, `"abc"`, `"x"`, overflow
//! integers like `"2147483648"`, malformed prereleases like `"1.0.0-alpha_1"`, empty prerelease or
//! build like `"1.0.0-"` / `"1.0.0+"`, and leading-zero components like `"01.02"`) returns `None`
//! and stays counted at `ModMetadata.getVersion()` (never handed out as a plain `String`).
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
