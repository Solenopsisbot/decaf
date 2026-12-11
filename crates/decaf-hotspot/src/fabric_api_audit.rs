//! Realpack-r20 (docs/hotspot/fabric-api-audit.md): file-inert entries for the 17 Fabric API
//! `onInitialize`/`init` members Decaf counts and never runs.
//!
//! Real Fabric runs each of these entrypoints against the real game. Decaf's host serves Fabric
//! API from generated shims, so it counts the entrypoint (`Entrypoints.run`, `hostShim`), and
//! before r20 every such count set the file epoch: from then on every file call in the launch
//! was counted. `tools/fabric_api_audit.py` read the real 0.168.0+26.3 code of each member over
//! Fabric API and the Minecraft 26.3 server classes and found it file-inert (no write, create,
//! delete, rename or attribute change on a path mods can see) under conditions this module
//! checks. When every condition holds the count stays, but the epoch is not set. When any fails,
//! the call counts exactly as before ([`decide`] says why).
//!
//! The conditions, by where they are checked:
//! 1. The member is one of the audited ones, by owner, name and descriptor ([`Audit::member`]).
//! 2. Plan time ([`pins`]): every launch jar whose mod id is an audited Fabric API module has the
//!    audited SHA-256, and so does the outer `fabric-api` jar. At decision time: the shim facts'
//!    `# decaf-shims 1` digest is the audited one.
//! 3. `fabric.event.dumpInvokers` is unset in the launch's property state (Java reads it:
//!    `Models.propertyPresent`), and no `System#setProperty`, `#clearProperty` or
//!    `#setProperties` has been counted in this session ([`Session::note_counted`]). The calls
//!    lane's `setProperty` overlay will replace the second half.
//! 4. No mixin of the launch, other than the audited Fabric API modules' own, targets a class in
//!    the member's closure, or touches a method the JDK-callback tier reaches ([`check_mixins`];
//!    Java supplies one row per applying mixin, `Weaving.auditRows`).
//! 5. No mod class contains what the open sites need to stay inside Fabric API's own objects
//!    ([`scan_mods`]: a `getStreamCodec` override, a network-addon constructor, `startSession`).
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

use serde_json::Value;

/// The audit's runtime data (`tools/fabric_api_audit.py --data`).
const DATA: &str = include_str!("../data/fabric-api-audit.json");

/// The property that makes `CombinedInvokerFactory` write every generated invoker to disk.
pub(crate) const DUMP_PROPERTY: &str = "fabric.event.dumpInvokers";

/// Methods the JDK calls on objects it is handed (`CALLBACKS` in the audit tool). A mixin that
/// injects into or adds one of these may run inside any audited call, whatever it targets.
const CALLBACK_NAMES: [&str; 4] = ["hashCode", "equals", "toString", "compareTo"];

pub(crate) struct Audit {
    pub fabric_api_sha256: String,
    pub fabric_api_jar: String,
    pub facts_digest: String,
    /// Fabric API module id -> (nested jar file name, SHA-256).
    pub modules: BTreeMap<String, (String, String)>,
    members: Vec<Member>,
    /// Class -> names of the methods the JDK-callback tier reaches in it (union of the members).
    callback: HashMap<String, HashSet<String>>,
    declares: Vec<(String, String)>,
    constructs: HashSet<String>,
    calls: Vec<(String, String)>,
}

struct Member {
    owner: String,
    name: String,
    desc: String,
    /// Core closure classes plus the owners of the static fields it reads.
    classes: HashSet<String>,
}

fn strings(v: &Value) -> impl Iterator<Item = String> + '_ {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
}

fn pair(v: &Value) -> Option<(String, String)> {
    Some((
        v.get(0)?.as_str()?.to_owned(),
        v.get(1)?.as_str()?.to_owned(),
    ))
}

/// The parsed audit data. Panics if the committed file is malformed: a unit test parses it.
pub(crate) fn audit() -> &'static Audit {
    static AUDIT: OnceLock<Audit> = OnceLock::new();
    AUDIT.get_or_init(|| parse(DATA).expect("data/fabric-api-audit.json is well-formed"))
}

fn parse(text: &str) -> Result<Audit, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let s = |v: &Value| v.as_str().map(str::to_owned).ok_or("missing string");
    let modules = v["modules"]
        .as_object()
        .ok_or("no modules")?
        .iter()
        .map(|(id, m)| Ok((id.clone(), (s(&m["jar"])?, s(&m["sha256"])?))))
        .collect::<Result<_, String>>()?;
    let members = v["members"]
        .as_array()
        .ok_or("no members")?
        .iter()
        .map(|m| {
            Ok(Member {
                owner: s(&m["owner"])?,
                name: s(&m["name"])?,
                desc: s(&m["desc"])?,
                classes: strings(&m["classes"]).collect(),
            })
        })
        .collect::<Result<_, String>>()?;
    let callback = v["callback"]
        .as_object()
        .ok_or("no callback")?
        .iter()
        .map(|(c, names)| (c.clone(), strings(names).collect()))
        .collect();
    let scan = &v["mod_scan"];
    Ok(Audit {
        fabric_api_sha256: s(&v["fabric_api"]["sha256"])?,
        fabric_api_jar: s(&v["fabric_api"]["jar"])?,
        facts_digest: s(&v["facts_digest"])?,
        modules,
        members,
        callback,
        declares: scan["declares"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(pair)
            .collect(),
        constructs: strings(&scan["constructs"]).collect(),
        calls: scan["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(pair)
            .collect(),
    })
}

impl Audit {
    fn member(&self, owner: &str, name: &str, desc: &str) -> Option<&Member> {
        self.members
            .iter()
            .find(|m| m.owner == owner && m.name == name && m.desc == desc)
    }

    /// Number of audited members (17 for 0.168.0+26.3).
    #[cfg(test)]
    pub(crate) fn member_count(&self) -> usize {
        self.members.len()
    }
}

/// Per-session state (`bridge::State::fabric_api_audit`).
#[derive(Default)]
pub(crate) struct Session {
    /// [`pins`] for this launch's jars; `None` until `Plan::open` installs it (a session with no
    /// plan, such as a probe table, never applies an entry).
    pins: Option<Result<(), String>>,
    /// Every launch jar that is not an audited Fabric API module ([`scan_mods`] reads these).
    mod_jars: Vec<String>,
    /// [`scan_mods`]' answer, computed on the first decision that gets that far.
    scan: Option<Result<(), String>>,
    /// A `System` property writer was counted this session (condition 3).
    property_written: Option<String>,
}

impl Session {
    /// `Plan::open`: the launch's pins and the jars the mod scan reads.
    pub(crate) fn install(&mut self, plan: &PlanAudit) {
        self.pins = Some(plan.pins.clone());
        self.mod_jars = plan.mod_jars.clone();
        self.scan = None;
    }

    /// Every counted call (`sandbox::count`): a counted `System` property writer disables the
    /// entries for the rest of the session.
    pub(crate) fn note_counted(&mut self, owner: &str, name: &str) {
        if self.property_written.is_none()
            && owner == "java/lang/System"
            && matches!(name, "setProperty" | "clearProperty" | "setProperties")
        {
            self.property_written = Some(format!("java/lang/System#{name}"));
        }
    }
}

/// What the plan computes for the audit: the pins and the jars to scan.
#[derive(Clone, Debug)]
pub(crate) struct PlanAudit {
    pub pins: Result<(), String>,
    pub mod_jars: Vec<String>,
}

/// Condition 2, plan time: `jars` are the launch's jars with their Fabric mod ids. Every jar
/// whose id is `fabric-api` or an audited module must have the audited SHA-256.
pub(crate) fn pins<'a>(jars: impl IntoIterator<Item = (Option<&'a str>, &'a str)>) -> PlanAudit {
    let audit = audit();
    let mut pins = Ok(());
    let mut mod_jars = Vec::new();
    let mut seen_root = false;
    for (id, path) in jars {
        let pinned = match id {
            Some("fabric-api") => Some(audit.fabric_api_sha256.as_str()),
            Some(id) => audit.modules.get(id).map(|(_, sha)| sha.as_str()),
            None => None,
        };
        let Some(pinned) = pinned else {
            mod_jars.push(path.to_owned());
            continue;
        };
        seen_root |= id == Some("fabric-api");
        if pins.is_err() {
            continue;
        }
        let actual = std::fs::File::open(path)
            .and_then(crate::file_digest::hash)
            .map(hex);
        match actual {
            Ok(actual) if actual == pinned => {}
            Ok(actual) => {
                pins = Err(format!(
                    "{} ({path}) has SHA-256 {actual}, not the audited {pinned}",
                    id.unwrap_or("?")
                ))
            }
            Err(e) => pins = Err(format!("{path}: {e}")),
        }
    }
    if pins.is_ok() && !seen_root {
        pins = Err(format!("no {} in the launch", audit.fabric_api_jar));
    }
    PlanAudit { pins, mod_jars }
}

fn hex(digest: [u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether the counted call `owner#name desc` may skip the epoch: `Ok(())` when every
/// condition holds, else the first one that fails. `property_set`: Java found
/// [`DUMP_PROPERTY`] in the launch's property state. `mixins`: Java's rows, or `None` when it
/// could not list the launch's mixins.
pub(crate) fn decide(
    session: &mut Session,
    facts_digest: Option<&str>,
    owner: &str,
    name: &str,
    desc: &str,
    property_set: bool,
    mixins: Option<&[String]>,
) -> Result<(), String> {
    let audit = audit();
    let member = audit
        .member(owner, name, desc)
        .ok_or("not an audited member")?;
    match &session.pins {
        None => return Err("no launch plan".into()),
        Some(Err(e)) => return Err(e.clone()),
        Some(Ok(())) => {}
    }
    if facts_digest != Some(audit.facts_digest.as_str()) {
        return Err(format!(
            "shim facts digest {} is not the audited {}",
            facts_digest.unwrap_or("(none)"),
            audit.facts_digest
        ));
    }
    if property_set {
        return Err(format!("{DUMP_PROPERTY} is set"));
    }
    if let Some(writer) = &session.property_written {
        return Err(format!("{writer} was counted before the entrypoint"));
    }
    check_mixins(
        audit,
        member,
        mixins.ok_or("the launch's mixins are unknown")?,
    )?;
    if session.scan.is_none() {
        session.scan = Some(scan_mods(audit, &session.mod_jars));
    }
    session.scan.clone().unwrap_or(Ok(()))
}

/// Condition 4. A row is `mod id \t mixin class \t targets \t names`, lists comma-separated:
/// the targets are internal names (`?` when Java could not read them) and the names those of
/// the target methods the mixin's injectors select plus the methods it declares (`*` when an
/// injector's selector is not a plain name).
fn check_mixins(audit: &Audit, member: &Member, rows: &[String]) -> Result<(), String> {
    for row in rows {
        let mut parts = row.split('\t');
        let (Some(id), Some(mixin), Some(targets), Some(names)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("malformed mixin row {row:?}"));
        };
        // Fabric API's own mixins are in the audit (its closure follows their injectors); the
        // pins make sure they are the audited modules'.
        if id == "fabric-api" || audit.modules.contains_key(id) {
            continue;
        }
        let names: Vec<&str> = names.split(',').filter(|n| !n.is_empty()).collect();
        // Any live object may be a JDK callback's receiver, so these count on every target. An
        // injector selects existing methods only; a declared method adds or replaces one.
        if let Some(n) = names.iter().find(|n| CALLBACK_NAMES.contains(n)) {
            return Err(format!(
                "mixin {mixin} of {id} touches `{n}`, which the JDK may call inside the entrypoint"
            ));
        }
        for target in targets.split(',').filter(|t| !t.is_empty()) {
            if target == "?" {
                return Err(format!(
                    "mixin {mixin} of {id} has targets Decaf cannot read"
                ));
            }
            if member.classes.contains(target) {
                return Err(format!(
                    "mixin {mixin} of {id} targets {target}, in the audited closure"
                ));
            }
            // `*`: an injector whose selector is not a plain name may select any method.
            if let Some(reached) = audit.callback.get(target)
                && let Some(n) = names.iter().find(|n| **n == "*" || reached.contains(**n))
            {
                return Err(format!(
                    "mixin {mixin} of {id} touches {target}#{n}, which the entrypoint may reach"
                ));
            }
        }
    }
    Ok(())
}

/// Condition 5: read every class of every non-Fabric-API launch jar (nested jars are launch
/// jars of their own) and refuse the first that declares an audited method, constructs an
/// audited class or calls an audited member.
fn scan_mods(audit: &Audit, jars: &[String]) -> Result<(), String> {
    for path in jars {
        let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("{path}: {e}"))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| format!("{path}: {e}"))?;
            let name = entry
                .name()
                .map_err(|e| format!("{path}: {e}"))?
                .into_owned();
            if !name.ends_with(".class") {
                continue;
            }
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{path}!{name}: {e}"))?;
            if let Some(hit) = class_hit(audit, &bytes) {
                return Err(format!("{path}!{name}: {hit}"));
            }
        }
    }
    Ok(())
}

/// The first thing in class file `bytes` [`scan_mods`] refuses, or `None`. A class file Decaf
/// cannot read is refused too.
fn class_hit(audit: &Audit, bytes: &[u8]) -> Option<String> {
    let class = match ClassRefs::read(bytes) {
        Ok(class) => class,
        Err(e) => return Some(format!("unreadable class file ({e})")),
    };
    for (name, desc) in &class.methods {
        if audit.declares.iter().any(|(n, d)| n == name && d == desc) {
            return Some(format!("declares {name}{desc}"));
        }
    }
    for (owner, name) in &class.member_refs {
        if name == "<init>" && audit.constructs.contains(owner) {
            return Some(format!("constructs {owner}"));
        }
        if audit.calls.iter().any(|(o, n)| o == owner && n == name) {
            return Some(format!("calls {owner}#{name}"));
        }
    }
    None
}

/// The parts of a class file the scan reads: its declared methods and the members its constant
/// pool refers to.
struct ClassRefs {
    methods: Vec<(String, String)>,
    member_refs: Vec<(String, String)>,
}

impl ClassRefs {
    fn read(b: &[u8]) -> Result<Self, &'static str> {
        let u16_at = |at: usize| -> Result<usize, &'static str> {
            b.get(at..at + 2)
                .map(|s| u16::from_be_bytes([s[0], s[1]]) as usize)
                .ok_or("truncated")
        };
        let u32_at = |at: usize| -> Result<usize, &'static str> {
            b.get(at..at + 4)
                .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize)
                .ok_or("truncated")
        };
        if b.get(..4) != Some(&[0xca, 0xfe, 0xba, 0xbe]) {
            return Err("not a class file");
        }
        let count = u16_at(8)?;
        // (tag, a, b) per slot: a UTF-8 entry keeps its byte range in a..b.
        let mut pool = vec![(0u8, 0usize, 0usize); count.max(1)];
        let mut at = 10;
        let mut i = 1;
        while i < count {
            let tag = *b.get(at).ok_or("truncated")?;
            pool[i] = match tag {
                1 => {
                    let len = u16_at(at + 1)?;
                    let entry = (1, at + 3, at + 3 + len);
                    at += 3 + len;
                    entry
                }
                3 | 4 => {
                    at += 5;
                    (tag, 0, 0)
                }
                5 | 6 => {
                    at += 9;
                    i += 1;
                    (tag, 0, 0)
                }
                7 | 8 | 16 | 19 | 20 => {
                    let entry = (tag, u16_at(at + 1)?, 0);
                    at += 3;
                    entry
                }
                9..=12 | 17 | 18 => {
                    let entry = (tag, u16_at(at + 1)?, u16_at(at + 3)?);
                    at += 5;
                    entry
                }
                15 => {
                    at += 4;
                    (tag, 0, 0)
                }
                _ => return Err("bad constant tag"),
            };
            i += 1;
        }
        let utf = |i: usize| -> Result<String, &'static str> {
            match pool.get(i) {
                Some(&(1, s, e)) => b
                    .get(s..e)
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                    .ok_or("truncated"),
                _ => Err("bad utf8 index"),
            }
        };
        let class_name = |i: usize| match pool.get(i) {
            Some(&(7, n, _)) => utf(n),
            _ => Err("bad class index"),
        };
        let mut member_refs = Vec::new();
        for &(tag, a, nt) in &pool {
            if matches!(tag, 10 | 11)
                && let Some(&(12, n, _)) = pool.get(nt)
            {
                member_refs.push((class_name(a)?, utf(n)?));
            }
        }
        // access, this, super, interfaces, fields, methods.
        at += 6;
        let interfaces = u16_at(at)?;
        at += 2 + 2 * interfaces;
        let skip_attributes = |mut at: usize| -> Result<usize, &'static str> {
            let n = u16_at(at)?;
            at += 2;
            for _ in 0..n {
                at += 6 + u32_at(at + 2)?;
            }
            Ok(at)
        };
        let fields = u16_at(at)?;
        at += 2;
        for _ in 0..fields {
            at = skip_attributes(at + 6)?;
        }
        let methods_count = u16_at(at)?;
        at += 2;
        let mut methods = Vec::with_capacity(methods_count);
        for _ in 0..methods_count {
            methods.push((utf(u16_at(at + 2)?)?, utf(u16_at(at + 4)?)?));
            at = skip_attributes(at + 6)?;
        }
        Ok(Self {
            methods,
            member_refs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Condition 2's tripwire: the committed data names the audited inputs. A new Fabric API or
    /// a regenerated shim surface changes these, and then the audit must be redone
    /// (`tools/fabric_api_audit.py`) before the entries can apply again.
    #[test]
    fn pins_are_the_audited_inputs() {
        let audit = audit();
        assert_eq!(audit.fabric_api_jar, "fabric-api-0.168.0+26.3.jar");
        assert_eq!(
            audit.fabric_api_sha256,
            "74a96cedd1bf0a16a7e93912dfba4efda6f53e65954fe77b3d3b922a41b7f94f"
        );
        assert_eq!(
            audit.facts_digest,
            "a38186c5b7f1b00e3ddecb61dd7ab89ddba1a742c1daade72d90b2c68ef4a436"
        );
        assert_eq!(audit.member_count(), 17);
        assert_eq!(
            audit.modules["fabric-api-base"],
            (
                "fabric-api-base-2.1.0+83db0abb5d.jar".to_owned(),
                audit.modules["fabric-api-base"].1.clone()
            )
        );
        assert_eq!(audit.modules.len(), 45);
    }

    fn session() -> Session {
        let mut s = Session::default();
        s.install(&PlanAudit {
            pins: Ok(()),
            mod_jars: Vec::new(),
        });
        s
    }

    const API_LOOKUP: &str = "net/fabricmc/fabric/impl/lookup/ApiLookupImpl";

    fn decide_lookup(s: &mut Session, property: bool, rows: &[String]) -> Result<(), String> {
        let digest = audit().facts_digest.clone();
        decide(
            s,
            Some(&digest),
            API_LOOKUP,
            "onInitialize",
            "()V",
            property,
            Some(rows),
        )
    }

    #[test]
    fn applies_when_every_condition_holds() {
        assert_eq!(decide_lookup(&mut session(), false, &[]), Ok(()));
        // Fabric API's own mixins are audited.
        let own =
            "fabric-registry-sync-v0\tnet.x.Mixin\tnet/minecraft/core/MappedRegistry\tregister"
                .to_owned();
        assert_eq!(decide_lookup(&mut session(), false, &[own]), Ok(()));
    }

    #[test]
    fn only_audited_members_apply() {
        let digest = audit().facts_digest.clone();
        let mut s = session();
        assert!(
            decide(
                &mut s,
                Some(&digest),
                API_LOOKUP,
                "onInitialize",
                "(I)V",
                false,
                Some(&[])
            )
            .is_err()
        );
        assert!(
            decide(
                &mut s,
                Some(&digest),
                "net/x/Other",
                "onInitialize",
                "()V",
                false,
                Some(&[])
            )
            .is_err()
        );
    }

    #[test]
    fn a_mixin_into_the_closure_disables_the_entry() {
        let row = "somemod\tcom.example.LookupMixin\tnet/fabricmc/fabric/impl/lookup/ApiLookupImpl\tonInitialize".to_owned();
        let err = decide_lookup(&mut session(), false, &[row]).unwrap_err();
        assert!(
            err.contains("targets net/fabricmc/fabric/impl/lookup/ApiLookupImpl"),
            "{err}"
        );
    }

    #[test]
    fn callback_names_disable_the_entry() {
        let row =
            "somemod\tcom.example.M\tnet/minecraft/world/level/block/Block\ttoString".to_owned();
        assert!(decide_lookup(&mut session(), false, &[row]).is_err());
        // A mixin into a class outside both tiers, touching unrelated methods, does not; nor
        // does a wildcard injector there.
        let row = "somemod\tcom.example.M\tcom/example/Unrelated\ttick,*".to_owned();
        assert_eq!(decide_lookup(&mut session(), false, &[row]), Ok(()));
        // A wildcard into a callback-tier class does.
        let row = "somemod\tcom.example.M\tnet/minecraft/world/level/block/Block\t*".to_owned();
        assert!(decide_lookup(&mut session(), false, &[row]).is_err());
    }

    #[test]
    fn the_dump_property_disables_the_entry() {
        assert!(decide_lookup(&mut session(), true, &[]).is_err());
        let mut s = session();
        s.note_counted("java/lang/System", "setProperty");
        let err = decide_lookup(&mut s, false, &[]).unwrap_err();
        assert!(err.contains("setProperty"), "{err}");
    }

    #[test]
    fn pins_and_facts_disable_the_entry() {
        let mut s = Session::default();
        assert!(decide_lookup(&mut s, false, &[]).is_err(), "no plan");
        s.install(&PlanAudit {
            pins: Err("fabric-api-base has another SHA-256".into()),
            mod_jars: Vec::new(),
        });
        assert!(decide_lookup(&mut s, false, &[]).is_err());
        let mut s = session();
        let err = decide(
            &mut s,
            Some("0".repeat(64).as_str()),
            API_LOOKUP,
            "onInitialize",
            "()V",
            false,
            Some(&[]),
        )
        .unwrap_err();
        assert!(err.contains("facts digest"), "{err}");
    }

    #[test]
    fn unknown_mixins_disable_the_entry() {
        let digest = audit().facts_digest.clone();
        assert!(
            decide(
                &mut session(),
                Some(&digest),
                API_LOOKUP,
                "onInitialize",
                "()V",
                false,
                None
            )
            .is_err()
        );
        let row = "somemod\tcom.example.M\t?\t".to_owned();
        assert!(decide_lookup(&mut session(), false, &[row]).is_err());
    }
}
