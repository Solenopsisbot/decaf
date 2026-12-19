//! Fabric Loader's `SemanticVersion`, for the version texts Java 25 has shown
//! (`tests/fixtures/fabric_semantic_version/java25.txt` and
//! `tests/fixtures/fabric_modmetadata_version/java25.txt`, Fabric Loader 0.20.1).
//!
//! `ModMetadata.getVersion()` is `Version.parse(text)` (`V1ModMetadataParser` and
//! `BuiltinModMetadata`): a `SemanticVersionImpl` when `SemanticVersionImpl(text, false)`
//! accepts the text, else a `StringVersion`. Carpet reads the game version that way
//! (`(SemanticVersion) version`, then `getVersionComponent(1)` and `(2)`).
//!
//! A text is answered when [`parse`] accepts it, and `parse` accepts only what the loader's parser
//! provably turns into a `SemanticVersion` for ASCII text, with the friendly string rebuilt from
//! the parsed parts as the loader does (`01.2` is `1.2`, `1.0.0-` keeps its empty pre-release).
//! Both oracle captures hold the loader's answer for every shape the parser tells apart (the core
//! components, a pre-release and a build part, empty parts, leading zeros, the `int` bound, the
//! texts it rejects); the fixture tests run every row and the unit tests below a few. The game's
//! own version is the exception: the loader normalizes it before parsing, so only a release id
//! (ASCII digits and dots, except the April Fools id `2.0`) is answered for it
//! ([`game_version_value`]). For every other text
//! `getVersion()` is counted (an unknown host call), never a plain `String`: the loader answers
//! the texts it rejects (`v1.0.0`, `abc`, `1.x`, `2147483648`) with a `StringVersion`, a class this
//! runtime does not model, so a cast, `instanceof`, `getClass()` or `toString` on a `String` would
//! differ from it even where the friendly string matches. Non-ASCII text is counted too, even
//! where the loader accepts it (a build part such as `+é`): the oracle shows it as a
//! `SemanticVersion`, but its decoding is not exercised here. This holds for every route to a
//! `Version` (a jar's `fabric.mod.json`, the built-in `minecraft` and `java` mods, and a mod known
//! only by the host's mod list).
//!
//! Answered on a handle: `getFriendlyString`, `toString`, `getVersionComponentCount`,
//! `getVersionComponent(int)` (negative: `RuntimeException`; at or past the count: `0`),
//! `getPrereleaseKey`, `getBuildKey` (`java.util.Optional<String>`), `hasWildcard` (always `false`
//! here), `instanceof` of `Version`, `SemanticVersion` and `Comparable`, and, between two
//! `SemanticVersion` handles, `compareTo` (the loader's order), `equals` (equal components, the
//! shorter padded with zeros, and equal pre-release and build; so `1.0` equals `1.0.0`) and
//! `hashCode`. Counted: `compareTo(null)` and a `compareTo` against anything but such a handle
//! (the loader compares friendly strings there), `Version.parse` and `SemanticVersion.parse`
//! (the oracle shows their throws, which the runtime does not model).

use crate::runtime::host_ref::{HostKind, HostRef};
use crate::runtime::{MethodRef, NativeError, Value, host_optional};

const VERSION: &str = "net/fabricmc/loader/api/Version";
const SEMANTIC_VERSION: &str = "net/fabricmc/loader/api/SemanticVersion";

/// A text the loader's `SemanticVersionImpl(text, false)` accepts: the loader's own fields.
#[derive(Debug, PartialEq, Eq)]
struct Parsed {
    components: Vec<i32>,
    prerelease: Option<String>,
    build: Option<String>,
}

/// `SemanticVersionImpl(text, false)`, for the ASCII texts it accepts; `None` for every text the
/// loader rejects (it then builds a `StringVersion`) and for every text this model does not
/// answer for (non-ASCII, where the oracle is not exercised).
///
/// The loader splits the build part off at the first `+`, the pre-release at the first `-` of what
/// is left, checks the pre-release against `|[-0-9A-Za-z]+(\.[-0-9A-Za-z]+)*`, and reads each
/// `.`-separated component of the rest with `Integer.parseInt`, which for ASCII text is an
/// optional sign and digits that fit an `int`; no sign survives the splits above (`+` and `-` end
/// the core), so a component is digits only, leading zeros allowed.
fn parse(text: &str) -> Option<Parsed> {
    if text.is_empty() || !text.is_ascii() {
        return None;
    }
    let (rest, build) = match text.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (text, None),
    };
    let (core, prerelease) = match rest.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (rest, None),
    };
    if let Some(prerelease) = prerelease
        && !prerelease.is_empty()
        && !prerelease.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte == b'-' || byte.is_ascii_alphanumeric())
        })
    {
        return None;
    }
    if core.ends_with('.') || core.starts_with('.') {
        return None;
    }
    let components = core
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            part.parse::<i32>().ok()
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Parsed {
        components,
        prerelease: prerelease.map(str::to_owned),
        build: build.map(str::to_owned),
    })
}

impl Parsed {
    /// `getFriendlyString()`, rebuilt from the parts as the loader's `buildFriendlyName` does.
    fn friendly(&self) -> String {
        let mut text = String::new();
        for (index, component) in self.components.iter().enumerate() {
            if index > 0 {
                text.push('.');
            }
            text.push_str(&component.to_string());
        }
        if let Some(prerelease) = &self.prerelease {
            text.push('-');
            text.push_str(prerelease);
        }
        if let Some(build) = &self.build {
            text.push('+');
            text.push_str(build);
        }
        text
    }

    /// `getVersionComponent(index)` for `index >= 0`: past the count, `0` (no wildcard here).
    fn component(&self, index: usize) -> i32 {
        self.components.get(index).copied().unwrap_or(0)
    }

    /// `equals` between two `SemanticVersionImpl`s.
    fn equals(&self, other: &Parsed) -> bool {
        let count = self.components.len().max(other.components.len());
        (0..count).all(|index| self.component(index) == other.component(index))
            && self.prerelease == other.prerelease
            && self.build == other.build
    }

    /// `hashCode()`: `Arrays.hashCode(components) * 73 + prerelease.hashCode() * 11 +
    /// build.hashCode()`, the last two when present.
    fn hash_code(&self) -> i32 {
        let components = self.components.iter().fold(1i32, |hash, component| {
            hash.wrapping_mul(31).wrapping_add(*component)
        });
        components
            .wrapping_mul(73)
            .wrapping_add(
                self.prerelease
                    .as_deref()
                    .map_or(0, |text| java_hash(text).wrapping_mul(11)),
            )
            .wrapping_add(self.build.as_deref().map_or(0, java_hash))
    }

    /// `compareTo(other)` between two `SemanticVersionImpl`s.
    fn compare(&self, other: &Parsed) -> i32 {
        let count = self.components.len().max(other.components.len());
        for index in 0..count {
            let order = int_compare(self.component(index), other.component(index));
            if order != 0 {
                return order;
            }
        }
        match (&self.prerelease, &other.prerelease) {
            (None, None) => 0,
            (Some(_), None) => -1,
            (None, Some(_)) => 1,
            (Some(a), Some(b)) => compare_prerelease(a, b),
        }
    }
}

/// `String.hashCode()` of an ASCII string.
fn java_hash(text: &str) -> i32 {
    text.bytes().fold(0i32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(i32::from(byte))
    })
}

/// `Integer.compare`.
fn int_compare(a: i32, b: i32) -> i32 {
    match a.cmp(&b) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `String.compareTo` of two ASCII strings: the difference of the first differing characters,
/// else of the lengths.
fn string_compare(a: &str, b: &str) -> i32 {
    for (x, y) in a.bytes().zip(b.bytes()) {
        if x != y {
            return i32::from(x) - i32::from(y);
        }
    }
    a.len() as i32 - b.len() as i32
}

/// The loader's `UNSIGNED_INTEGER`, `0|[1-9][0-9]*`.
fn is_unsigned_integer(part: &str) -> bool {
    part == "0"
        || part
            .as_bytes()
            .first()
            .is_some_and(|first| (b'1'..=b'9').contains(first))
            && part.bytes().all(|byte| byte.is_ascii_digit())
}

/// The pre-release comparison of two present keys, token by token (`StringTokenizer` on `.`, so
/// empty tokens are skipped).
fn compare_prerelease(a: &str, b: &str) -> i32 {
    let mut left = a.split('.').filter(|part| !part.is_empty());
    let mut right = b.split('.').filter(|part| !part.is_empty());
    loop {
        let Some(part_a) = left.next() else {
            return if right.next().is_some() { -1 } else { 0 };
        };
        let Some(part_b) = right.next() else {
            return 1;
        };
        match (is_unsigned_integer(part_a), is_unsigned_integer(part_b)) {
            (true, true) => {
                let order = int_compare(part_a.len() as i32, part_b.len() as i32);
                if order != 0 {
                    return order;
                }
            }
            (true, false) => return -1,
            (false, true) => return 1,
            (false, false) => {}
        }
        let order = string_compare(part_a, part_b);
        if order != 0 {
            return order;
        }
    }
}

/// The `Version` a mod reads for `text`: a handle for a text [`parse`] accepts, `None` otherwise.
/// The caller counts `getVersion()` for `None`: no plain `String` is ever handed out as a
/// `Version`, because the loader's answer for a rejected text is a `StringVersion` (a class this
/// runtime does not model), so a cast or `instanceof` on a `String` would differ from it even
/// where the text matches.
pub(crate) fn version_value(text: &str) -> Option<Value> {
    parse(text).map(|_| Value::Host(HostRef::new(HostKind::FabricVersion, text)))
}

/// The `Version` of the built-in `minecraft` mod for a seeded game version `text`. Fabric Loader
/// does not parse the game's own version id: `McVersionLookup.normalizeVersion` rewrites it first
/// (`1.21.1-pre1` becomes `1.21.1-beta.1`, `26.3-snapshot-1` becomes `26.3-alpha.1`,
/// `26.3+v260915` becomes `26.3.v.260915`, as fabric-loader 0.20.1 shows on Java 25). Only a
/// release id, ASCII digits and dots, comes out of that rewrite with the same `Version`, with one
/// exception: `McVersionLookup`'s table maps the 2013 April Fools id `2.0` to `1.5.2-2.0`, a
/// `Version` with the components `1,5,2` and the pre-release `2.0` (checked on Java 25 for every
/// digits-and-dots text up to 7 characters: `2.0` is the only one that changes). Any other seed
/// is `None` and the caller counts `getVersion()`.
pub(crate) fn game_version_value(text: &str) -> Option<Value> {
    if text.is_empty()
        || text == "2.0"
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    version_value(text)
}

/// The classes a version handle is declared as (`ClassRule::Unknown`): its class is the loader's
/// `SemanticVersionImpl`, which a mod never names.
pub(crate) fn declared_types(_: &str) -> &'static [&'static str] {
    &[SEMANTIC_VERSION, VERSION, "java/lang/Comparable"]
}

/// What a call on a version handle is.
pub(crate) enum Call {
    /// Not a version handle, or a call the shared `Object` and `Comparable` rows answer
    /// ([`METHODS`]).
    Other,
    /// A version handle's call this model does not answer: counted.
    Counted,
    /// Answered.
    Answer(Result<Value, NativeError>),
}

/// An instance call whose receiver may be a version handle.
pub(crate) fn instance_call(r: &MethodRef, receiver: &Value, args: &[Value]) -> Call {
    let Value::Host(handle) = receiver else {
        return Call::Other;
    };
    if handle.kind() != HostKind::FabricVersion {
        return Call::Other;
    }
    let Some(parsed) = parse(handle.key()) else {
        return Call::Counted;
    };
    // `equals`, `hashCode` and `compareTo` are the kind's rows, whatever the call's owner.
    if matches!(
        (r.name.as_str(), r.descriptor.as_str()),
        ("equals", "(Ljava/lang/Object;)Z") | ("hashCode", "()I")
    ) || r.name == "compareTo" && crate::runtime::object_methods::is_compare_to(&r.descriptor)
    {
        return Call::Other;
    }
    if r.owner != VERSION && r.owner != SEMANTIC_VERSION {
        return Call::Counted;
    }
    let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
        ("getFriendlyString" | "toString", "()Ljava/lang/String;", []) => {
            Value::Ref(Some(parsed.friendly()))
        }
        ("getVersionComponentCount", "()I", []) => Value::Int(parsed.components.len() as i32),
        ("getVersionComponent", "(I)I", [Value::Int(index)]) => {
            if *index < 0 {
                return Call::Answer(Err(NativeError::UncaughtException {
                    class: "java/lang/RuntimeException".into(),
                    message: Some("Tried to access negative version number component!".into()),
                    frame: None,
                }));
            }
            Value::Int(parsed.component(*index as usize))
        }
        ("getPrereleaseKey", "()Ljava/util/Optional;", []) => key(parsed.prerelease.as_deref()),
        ("getBuildKey", "()Ljava/util/Optional;", []) => key(parsed.build.as_deref()),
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

/// The other side of `equals` and `compareTo`, when it is a version handle [`parse`] accepts.
fn other_version(other: &Value) -> Option<Parsed> {
    match other {
        Value::Host(handle) if handle.kind() == HostKind::FabricVersion => parse(handle.key()),
        _ => None,
    }
}

/// A version handle's `Object` and `Comparable` rows (`equals`, `hashCode`, `compareTo`) are the
/// loader's, between two `SemanticVersion` handles; against `null` or a `String` `equals` is
/// `false`; every other `compareTo` is counted.
pub(crate) const METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |handle, _| Ok(parse(handle.key()).map(|parsed| parsed.friendly())),
    hash_code: |handle, _| Ok(parse(handle.key()).map(|parsed| parsed.hash_code())),
    equals: |handle, other, _| {
        let Some(parsed) = parse(handle.key()) else {
            return Ok(None);
        };
        Ok(match other {
            Value::Ref(_) => Some(false),
            Value::Host(_) => other_version(other).map(|other| parsed.equals(&other)),
            _ => None,
        })
    },
    crosses_jars: |_, _| true,
    compare_to: Some(|handle, other, _| {
        let Some(parsed) = parse(handle.key()) else {
            return Ok(None);
        };
        Ok(other_version(other).map(|other| parsed.compare(&other)))
    }),
    ..crate::runtime::host_events::DECLARED_TYPE_METHODS
};

#[cfg(test)]
mod tests {
    use super::*;

    /// `(a, b, a.compareTo(b), b.compareTo(a), a.equals(b), a.hashCode(), b.hashCode())` as Java 25
    /// printed them (the `describe(..)` and `pair(..)` rows of
    /// `tests/fixtures/fabric_modmetadata_version/java25.txt`).
    const PAIRS: &[(&str, &str, i32, i32, bool, i32, i32)] = &[
        ("1.2.3", "26.3", -1, 1, false, 2249641, 129210),
        (
            "0.4.0-beta.1+build.5",
            "0.4.0-beta.1+build.5",
            0,
            0,
            true,
            2095667161,
            2095667161,
        ),
        ("26.3", "26.3", 0, 0, true, 129210, 129210),
        ("1.0.0-", "1.0.0-rc.1", -1, 1, false, 2244896, 40665564),
        ("1.2.3.4.5", "1.2.3", 1, -1, false, -2133052878, 2249641),
        ("2147483647", "25", 1, -1, false, -2147481458, 4088),
        ("1.0.0-alpha", "1.0", -1, 1, false, 1024253994, 72416),
        (
            "1.0.0-alpha.1",
            "1.0.0-rc.1",
            -17,
            17,
            false,
            -1394506485,
            40665564,
        ),
        (
            "1.0.0-beta.2",
            "1.0.0-rc.1",
            -16,
            16,
            false,
            1864785372,
            40665564,
        ),
        (
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            -16,
            16,
            false,
            1906425002,
            40665564,
        ),
        ("1.0.0-rc.1", "1.0.0-rc.1", 0, 0, true, 40665564, 40665564),
        ("1.0.0-1", "1.0.0-rc.1", -1, 1, false, 2245435, 40665564),
        ("1.0.0-A", "1.0.0-rc.1", -49, 49, false, 2245611, 40665564),
        ("1.0+a+b", "1.0", 0, 0, false, 167064, 72416),
        // The `pair(..)` rows of the oracle: pre-release identifiers that are numbers compare by
        // length first (`2` before `11`, where a plain string compare would put `11` first), and
        // one with a leading zero is no number.
        (
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            -1,
            1,
            false,
            1864785372,
            1906425002,
        ),
        ("1.0.0-2", "1.0.0-11", -1, 1, false, 2245446, 2262144),
        (
            "1.0.0-alpha.9",
            "1.0.0-alpha.10",
            -1,
            1,
            false,
            -1394506397,
            -347374427,
        ),
        (
            "1.0.0-alpha.2",
            "1.0.0-alpha.3",
            -1,
            1,
            false,
            -1394506474,
            -1394506463,
        ),
        ("1.0.0-01", "1.0.0-1", 1, -1, false, 2261803, 2245435),
        ("1.0.0-1", "1.0.0-alpha", -1, 1, false, 2245435, 1024253994),
        (
            "1.0.0-1.2",
            "1.0.0-1.10.3",
            -1,
            1,
            false,
            2779111,
            -1262629269,
        ),
    ];

    /// `(text, friendly, components, prerelease, build)` as Java 25 printed them
    /// (`tests/fixtures/fabric_modmetadata_version/java25.txt`); the fixture test runs every row.
    const ACCEPTED: &[(&str, &str, &[i32], Option<&str>, Option<&str>)] = &[
        ("1.2.3", "1.2.3", &[1, 2, 3], None, None),
        (
            "0.4.0-beta.1+build.5",
            "0.4.0-beta.1+build.5",
            &[0, 4, 0],
            Some("beta.1"),
            Some("build.5"),
        ),
        ("1.0.0-", "1.0.0-", &[1, 0, 0], Some(""), None),
        ("1.0.0+", "1.0.0+", &[1, 0, 0], None, Some("")),
        ("1.0.0-+", "1.0.0-+", &[1, 0, 0], Some(""), Some("")),
        ("01.2", "1.2", &[1, 2], None, None),
        ("007", "7", &[7], None, None),
        ("2147483647", "2147483647", &[2147483647], None, None),
        ("1.0.0--", "1.0.0--", &[1, 0, 0], Some("-"), None),
        ("1.0+a+b", "1.0+a+b", &[1, 0], None, Some("a+b")),
        ("1.0.0-a-b", "1.0.0-a-b", &[1, 0, 0], Some("a-b"), None),
    ];

    /// Texts Java 25 turns into a `StringVersion` (or rejects), and the non-ASCII ones this
    /// model does not answer.
    const REFUSED: &[&str] = &[
        "",
        "v1.0.0",
        "abc",
        "x",
        "1.x",
        "1..2",
        ".1",
        "1.",
        "2147483648",
        " 1",
        "1 .0",
        "1.0.0-a..b",
        "-1",
        "+1",
        "1.0.0-a_b",
        "1.+2",
        "1.-2",
        "1.0.0-alpha.",
        "1.0.0-.alpha",
        "1.0.0+\u{e9}",
        "1.0.0-\u{e9}",
        "26.3-local+\u{e9}",
    ];

    #[test]
    fn parse_accepts_what_the_loader_accepts() {
        for (text, friendly, components, prerelease, build) in ACCEPTED {
            let parsed = parse(text).unwrap_or_else(|| panic!("{text:?}"));
            assert_eq!(parsed.friendly(), *friendly, "{text:?}");
            assert_eq!(parsed.components, *components, "{text:?}");
            assert_eq!(parsed.prerelease.as_deref(), *prerelease, "{text:?}");
            assert_eq!(parsed.build.as_deref(), *build, "{text:?}");
        }
        for text in REFUSED {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn compare_equals_and_hash_are_java25s() {
        for (a, b, compare, reverse, equal, hash, other_hash) in PAIRS {
            let (left, right) = (parse(a).unwrap(), parse(b).unwrap());
            assert_eq!(left.compare(&right), *compare, "{a} {b}");
            assert_eq!(right.compare(&left), *reverse, "{a} {b}");
            assert_eq!(left.equals(&right), *equal, "{a} {b}");
            assert_eq!(left.hash_code(), *hash, "{a}");
            assert_eq!(right.hash_code(), *other_hash, "{b}");
        }
    }
}
