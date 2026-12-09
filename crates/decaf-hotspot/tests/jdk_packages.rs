// Review round 10 (NB3): HotSpot's sandbox policy and the interpreter draw the JDK's package
// boundary with one list. `Policy.jdk` (Java, decides what mod bytecode may call directly) and
// `horizon_native_java::JDK_PACKAGE_PREFIXES` (Rust, decides which unmodelled constructors are
// counted) cannot share code, so this test parses `Policy.jdk` and fails unless both say the
// same: every `owner.startsWith("...")` is a JDK prefix, every `!owner.startsWith("...")` an
// exclusion.
use horizon_native_java::{JDK_PACKAGE_PREFIXES, NOT_JDK_PACKAGE_PREFIXES, is_jdk_owner};
use std::collections::BTreeSet;

const POLICY: &str = include_str!("../java/decaf/rt/sandbox/Policy.java");

/// `Policy.jdk`'s body: from its signature to the first closing brace.
fn jdk_body() -> &'static str {
    let start = POLICY
        .find("static boolean jdk(String owner)")
        .expect("Policy.jdk is gone");
    let body = &POLICY[start..];
    &body[..body.find('}').expect("Policy.jdk has no body")]
}

/// The prefixes `Policy.jdk` tests, split into (JDK, excluded).
fn policy_prefixes() -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut jdk, mut excluded) = (BTreeSet::new(), BTreeSet::new());
    let body = jdk_body();
    let mut rest = body;
    while let Some(at) = rest.find("owner.startsWith(\"") {
        let negated = rest[..at].ends_with('!');
        let literal = &rest[at + "owner.startsWith(\"".len()..];
        let end = literal.find('"').expect("unterminated prefix");
        let prefix = literal[..end].to_owned();
        if negated {
            excluded.insert(prefix);
        } else {
            jdk.insert(prefix);
        }
        rest = &literal[end..];
    }
    (jdk, excluded)
}

#[test]
fn the_interpreter_and_hotspot_policy_share_the_jdk_packages() {
    let (jdk, excluded) = policy_prefixes();
    assert!(
        jdk.contains("java/"),
        "parsed nothing from {:?}",
        jdk_body()
    );
    let rust_jdk = JDK_PACKAGE_PREFIXES
        .iter()
        .map(|prefix| (*prefix).to_owned())
        .collect::<BTreeSet<_>>();
    let rust_excluded = NOT_JDK_PACKAGE_PREFIXES
        .iter()
        .map(|prefix| (*prefix).to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(rust_jdk, jdk, "JDK packages differ from Policy.jdk");
    assert_eq!(rust_excluded, excluded, "exclusions differ from Policy.jdk");
}

#[test]
fn jna_is_not_the_jdk() {
    assert!(is_jdk_owner("com/sun/net/httpserver/HttpPrincipal"));
    assert!(is_jdk_owner("org/xml/sax/InputSource"));
    assert!(!is_jdk_owner("com/sun/jna/Memory"));
    assert!(!is_jdk_owner("net/minecraft/world/item/Item"));
}
