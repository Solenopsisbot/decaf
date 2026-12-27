//! Fabric's `fabric-compat` decoration for one mod's Mixin configs.
//!
//! Fabric Loader 0.20.1 (`FabricMixinBootstrap.MixinConfigDecorator.getMixinCompat`, the same
//! bytecode as 0.19.3's)
//! intersects the version intervals of the mod's `fabricloader`/`fabric-loader`
//! dependencies (`depends`, and the complement of `breaks`), takes the minimum of the
//! first resulting interval, and maps it through `FabricMixinVersions`: the first loader
//! version (newest first) that minimum reaches selects the compatibility level. With no
//! lower bound the level is 0.9.2 (9002). The level changes how Mixin applies injectors,
//! so it must be exact: anything this module cannot parse the way Fabric does answers
//! `None`, and the weaver then weaves nothing from that mod and counts its targets.
use serde_json::Value;
use std::cmp::Ordering;

/// `FabricMixinVersions` in Fabric Loader 0.20.1, newest first (`javap -c` of
/// `getMinLoaderVersion`). 0.19.3's table ended at `0.19.0`; 0.20.1 adds the 0.19.4 and 0.20.0
/// rows, the levels sponge-mixin 0.17.5 (the one `scripts/fetch_mixin.sh` pins) knows.
const TABLE: [(&str, i32); 7] = [
    ("0.20.0", 17005),
    ("0.19.4", 17004),
    ("0.19.0", 17001),
    ("0.18.4", 17000),
    ("0.17.3", 16005),
    ("0.16.0", 14000),
    ("0.12.0-", 10000),
];
/// `FabricUtil.COMPATIBILITY_0_9_2`: no lower bound on the loader version.
const UNBOUNDED: i32 = 9002;

/// The `fabric-compat` level for a mod with this `fabric.mod.json`, or `None` when Decaf
/// cannot compute Fabric's answer (an unparsable predicate, or no compatible loader
/// version at all, where Fabric itself stops the launch).
pub fn level(metadata: &Value) -> Option<i32> {
    let mut intervals = vec![Interval::ANY];
    for (key, complement) in [("depends", false), ("breaks", true)] {
        let Some(deps) = metadata.get(key).and_then(Value::as_object) else {
            continue;
        };
        for (id, matcher) in deps {
            if id != "fabricloader" && id != "fabric-loader" {
                continue;
            }
            let mut set = matcher_intervals(matcher)?;
            if complement {
                set = not(&set);
            }
            intervals = and(&intervals, &set);
        }
    }
    let first = intervals.first()?;
    let Some((min, _)) = &first.min else {
        return Some(UNBOUNDED);
    };
    for (loader, mixin) in TABLE {
        if min.cmp(&Version::table(loader)) != Ordering::Less {
            return Some(mixin);
        }
    }
    Some(UNBOUNDED)
}

/// Whether a dependency's version matcher (a string or an array of them) admits `version`,
/// or `None` when Decaf cannot read the matcher or the version the way Fabric does.
///
/// Test-only since review round 3: the real Fabric Loader decides whether a set's ranges
/// admit its MixinExtras (`loader::real`). The tests keep it to check the grammar and
/// interval reading [`level`] shares against Fabric's answers (`PREDICATE_ORACLE`).
#[cfg(test)]
pub fn admits(matcher: &Value, version: &str) -> Option<bool> {
    let version = Version::parse(version)?;
    let above = |bound: &Option<(Version, bool)>| match bound {
        None => true,
        Some((min, inclusive)) => match version.cmp(min) {
            Ordering::Greater => true,
            Ordering::Equal => *inclusive,
            Ordering::Less => false,
        },
    };
    let below = |bound: &Option<(Version, bool)>| match bound {
        None => true,
        Some((max, inclusive)) => match version.cmp(max) {
            Ordering::Less => true,
            Ordering::Equal => *inclusive,
            Ordering::Greater => false,
        },
    };
    Some(
        matcher_intervals(matcher)?
            .iter()
            .any(|interval| above(&interval.min) && below(&interval.max)),
    )
}

/// A semantic version as Fabric compares it: numeric components (missing ones are 0),
/// then the pre-release, where no pre-release ranks above any. Build metadata is ignored.
///
/// hotspot-compat review: only a strict subset of `SemanticVersionImpl`'s grammar is read,
/// the subset every answer of which was checked against Fabric Loader 0.20.1
/// (`tests::PREDICATE_ORACLE`). Anything outside it is `None`, and the caller refuses:
///
/// - `core ("-" pre)? ("+" build)?`, split at the first `+`, then at the first `-`;
/// - core components `0|[1-9][0-9]*`, each below `i32::MAX` (Fabric reads them with
///   `Integer.parseInt`, and a bound one above it would overflow when a range adds one);
/// - `pre` and `build` Fabric's `DOT_SEPARATED_ID`, `[-0-9A-Za-z]+(\.[-0-9A-Za-z]+)*`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    parts: Vec<u32>,
    pre: Option<String>,
}

/// One core component in the subset Decaf reads (see [`Version`]).
fn component(text: &str) -> Option<u32> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    let value: u32 = text.parse().ok()?;
    (value < i32::MAX as u32).then_some(value)
}

/// Fabric's `DOT_SEPARATED_ID`: non-empty identifiers of `[-0-9A-Za-z]`, joined by dots.
fn dot_separated_id(text: &str) -> bool {
    text.split('.')
        .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

impl Version {
    /// A [`TABLE`] row. `FabricMixinVersions` writes `0.12.0-`, an empty pre-release (the
    /// lowest 0.12.0), which Fabric's own constant accepts but a mod's range never needs, so
    /// [`Version::parse`] refuses it; this reads only the constant.
    fn table(text: &str) -> Self {
        match text.strip_suffix('-') {
            Some(core) => Self {
                pre: Some(String::new()),
                ..Self::parse(core).expect("table version")
            },
            None => Self::parse(text).expect("table version"),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let (text, build) = match text.split_once('+') {
            Some((text, build)) => (text, Some(build)),
            None => (text, None),
        };
        if build.is_some_and(|build| !dot_separated_id(build)) {
            return None;
        }
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if dot_separated_id(pre) => (core, Some(pre.to_owned())),
            Some(_) => return None,
            None => (text, None),
        };
        let parts = core
            .split('.')
            .map(component)
            .collect::<Option<Vec<u32>>>()?;
        Some(Self { parts, pre })
    }

    fn cmp(&self, other: &Self) -> Ordering {
        let n = self.parts.len().max(other.parts.len());
        for i in 0..n {
            let a = self.parts.get(i).copied().unwrap_or(0);
            let b = other.parts.get(i).copied().unwrap_or(0);
            if a != b {
                return a.cmp(&b);
            }
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => pre_cmp(a, b),
        }
    }
}

/// `SemanticVersionImpl.compareTo`'s pre-release order: the identifiers a
/// `StringTokenizer(pre, ".")` yields (so the empty pre-release a range bound uses has none and
/// ranks lowest). An identifier is numeric only when it is `0|[1-9][0-9]*` (`01` is
/// alphanumeric); numeric ranks below alphanumeric, two numeric ones compare by length and
/// then by text (their value, without overflow), two alphanumeric ones by text.
fn pre_cmp(a: &str, b: &str) -> Ordering {
    let numeric =
        |id: &str| id == "0" || (!id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()));
    let (mut x, mut y) = (
        a.split('.').filter(|id| !id.is_empty()),
        b.split('.').filter(|id| !id.is_empty()),
    );
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                let order = match (numeric(p), numeric(q)) {
                    (true, true) => p.len().cmp(&q.len()).then_with(|| p.cmp(q)),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => p.cmp(q),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// One version interval: a bound is `(version, inclusive)`, `None` is unbounded.
#[derive(Debug, Clone)]
struct Interval {
    min: Option<(Version, bool)>,
    max: Option<(Version, bool)>,
}

impl Interval {
    const ANY: Self = Self {
        min: None,
        max: None,
    };

    fn is_empty(&self) -> bool {
        match (&self.min, &self.max) {
            (Some((a, ai)), Some((b, bi))) => match a.cmp(b) {
                Ordering::Greater => true,
                Ordering::Equal => !(*ai && *bi),
                Ordering::Less => false,
            },
            _ => false,
        }
    }
}

/// The intervals a dependency's version matcher allows: a string, or an array of them
/// (any may match). Each string is one or more space-separated terms, all of which match.
/// A string with no term (`""`) matches everything, as Fabric's does.
fn matcher_intervals(matcher: &Value) -> Option<Vec<Interval>> {
    let strings: Vec<&str> = match matcher {
        Value::String(s) => vec![s],
        Value::Array(items) => items.iter().map(Value::as_str).collect::<Option<_>>()?,
        _ => return None,
    };
    let mut out = Vec::new();
    for predicate in strings {
        let mut set = vec![Interval::ANY];
        // `VersionPredicateParser` splits on the ASCII space alone and skips empty terms. Any
        // other whitespace stays inside a term, which then does not parse here: refused.
        for term in predicate.split(' ').filter(|term| !term.is_empty()) {
            set = and(&set, &[term_interval(term)?]);
        }
        out.extend(set);
    }
    Some(normalize(out))
}

/// One predicate term (`VersionPredicateParser`): `*`, an operator and a version, or a
/// bare version (equality). The one wildcard form read is `=`/bare `N(.N)*.x` (`x`, `X` or
/// `*` as the last component only, no pre-release or build): `1.2.x` is
/// `[1.2.0-, 1.3.0-)`. Fabric rejects or reads as a `StringVersion` a wildcard anywhere else
/// (`0.5.x.99`, `0.5.x-alpha`); those are `None` here, as is every term outside
/// [`Version`]'s subset.
fn term_interval(term: &str) -> Option<Interval> {
    if term == "*" {
        return Some(Interval::ANY);
    }
    let (op, rest) = ["<=", ">=", "<", ">", "=", "~", "^"]
        .iter()
        .find_map(|op| term.strip_prefix(op).map(|rest| (*op, rest)))
        .unwrap_or(("=", term));
    if let Some(prefix) = ["x", "X", "*"]
        .iter()
        .find_map(|w| rest.strip_suffix(w)?.strip_suffix('.'))
    {
        if op != "=" {
            return None;
        }
        let parts = prefix
            .split('.')
            .map(component)
            .collect::<Option<Vec<u32>>>()?;
        let mut upper = parts.clone();
        *upper.last_mut()? += 1;
        let low = Version {
            parts,
            pre: Some(String::new()),
        };
        let high = Version {
            parts: upper,
            pre: Some(String::new()),
        };
        return Some(Interval {
            min: Some((low, true)),
            max: Some((high, false)),
        });
    }
    let v = Version::parse(rest)?;
    let next = |index: usize| {
        let mut parts: Vec<u32> = v
            .parts
            .iter()
            .copied()
            .chain(std::iter::repeat(0))
            .take(index + 1)
            .collect();
        parts[index] += 1;
        Version {
            parts,
            pre: Some(String::new()),
        }
    };
    Some(match op {
        ">=" => Interval {
            min: Some((v, true)),
            max: None,
        },
        ">" => Interval {
            min: Some((v, false)),
            max: None,
        },
        "<=" => Interval {
            min: None,
            max: Some((v, true)),
        },
        "<" => Interval {
            min: None,
            max: Some((v, false)),
        },
        "~" => {
            let high = next(1);
            Interval {
                min: Some((v, true)),
                max: Some((high, false)),
            }
        }
        "^" => {
            let high = next(0);
            Interval {
                min: Some((v, true)),
                max: Some((high, false)),
            }
        }
        _ => Interval {
            min: Some((v.clone(), true)),
            max: Some((v, true)),
        },
    })
}

fn lower_cmp(a: &Option<(Version, bool)>, b: &Option<(Version, bool)>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Less,
        (_, None) => Ordering::Greater,
        (Some((x, xi)), Some((y, yi))) => x.cmp(y).then(yi.cmp(xi)),
    }
}

fn upper_cmp(a: &Option<(Version, bool)>, b: &Option<(Version, bool)>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Greater,
        (_, None) => Ordering::Less,
        (Some((x, xi)), Some((y, yi))) => x.cmp(y).then(xi.cmp(yi)),
    }
}

/// Every pairwise intersection, normalized: Fabric's `VersionInterval.and`.
fn and(a: &[Interval], b: &[Interval]) -> Vec<Interval> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let min = if lower_cmp(&x.min, &y.min) == Ordering::Less {
                y.min.clone()
            } else {
                x.min.clone()
            };
            let max = if upper_cmp(&x.max, &y.max) == Ordering::Greater {
                y.max.clone()
            } else {
                x.max.clone()
            };
            let both = Interval { min, max };
            if !both.is_empty() {
                out.push(both);
            }
        }
    }
    normalize(out)
}

/// Sorted by lower bound, overlapping or touching intervals merged: Fabric's `or`.
fn normalize(mut set: Vec<Interval>) -> Vec<Interval> {
    set.retain(|i| !i.is_empty());
    set.sort_by(|a, b| lower_cmp(&a.min, &b.min));
    let mut out: Vec<Interval> = Vec::new();
    for next in set {
        if let Some(last) = out.last_mut() {
            let touches = match (&last.max, &next.min) {
                (None, _) | (_, None) => true,
                (Some((hi, hii)), Some((lo, loi))) => match lo.cmp(hi) {
                    Ordering::Less => true,
                    Ordering::Equal => *hii || *loi,
                    Ordering::Greater => false,
                },
            };
            if touches {
                if upper_cmp(&next.max, &last.max) == Ordering::Greater {
                    last.max = next.max;
                }
                continue;
            }
        }
        out.push(next);
    }
    out
}

/// The complement of a normalized set: Fabric's `VersionInterval.not`.
fn not(set: &[Interval]) -> Vec<Interval> {
    let mut out = Vec::new();
    let mut lower: Option<(Version, bool)> = None;
    let mut open = true;
    for interval in set {
        if let Some((v, inclusive)) = &interval.min {
            out.push(Interval {
                min: lower.clone(),
                max: Some((v.clone(), !inclusive)),
            });
        }
        match &interval.max {
            Some((v, inclusive)) => lower = Some((v.clone(), !inclusive)),
            None => {
                open = false;
                break;
            }
        }
    }
    if open {
        out.push(Interval {
            min: lower,
            max: None,
        });
    }
    normalize(out)
}
