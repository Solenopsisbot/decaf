//! Conditional file-epoch exemption for counted Fabric API shims. The historical trace
//! identifies candidates, not eligibility. See docs/hotspot/fabric-api-audit.md for the
//! six independently checked event registrations and the server bootstrap boundary.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};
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
    module: String,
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
                module: s(&m["module"])?,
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

// The other 11 candidates still depend on trace-specific receivers or initializers.
// Keep this list in sync with tools/fabric_api_audit.py --check-events.
const EVENTS: [&str; 6] = [
    "net/fabricmc/fabric/impl/lookup/ApiLookupImpl",
    "net/fabricmc/fabric/impl/attachment/AttachmentEntrypoint",
    "net/fabricmc/fabric/impl/dimension/DimensionModificationImpl",
    "net/fabricmc/fabric/impl/event/interaction/InteractionEventsRouter",
    "net/fabricmc/fabric/impl/event/lifecycle/LifecycleEventsImpl",
    "net/fabricmc/fabric/impl/tag/convention/v2/TranslationConventionLogWarnings",
];

// environment=client in the pinned nested metadata. All other modules are universal.
const CLIENT_ONLY: [&str; 7] = [
    "fabric-key-mapping-api-v1",
    "fabric-model-loading-api-v1",
    "fabric-renderer-api-v1",
    "fabric-renderer-indigo",
    "fabric-rendering-v1",
    "fabric-screen-api-v1",
    "fabric-sound-api-v1",
];

#[derive(Clone, Debug)]
pub(crate) struct PlanAudit {
    // Selected class path, in order. An embedder can pause between prepare and open.
    sources: Vec<(String, [u8; 32])>,
    slots: HashMap<i32, String>,
    bootstrap: Result<(), String>,
}

#[derive(Default)]
pub(crate) struct Session {
    plan: Option<Result<PlanAudit, String>>,
    property_written: Option<String>,
}

impl Session {
    pub(crate) fn install(&mut self, plan: Result<PlanAudit, String>) {
        self.plan = Some(if self.plan.is_some() {
            Err("audit plan reinstalled in one session".into())
        } else {
            plan
        });
    }

    /// A counted writer vetoes the rest of this session, even after a clear.
    pub(crate) fn note_counted(&mut self, owner: &str, name: &str) {
        if self.property_written.is_none()
            && owner == "java/lang/System"
            && matches!(name, "setProperty" | "clearProperty" | "setProperties")
        {
            self.property_written = Some(format!("java/lang/System#{name}"));
        }
    }
}

impl PlanAudit {
    pub(crate) fn checked(&self, paths: &[String]) -> Result<Self, String> {
        if self.bootstrap.is_err() {
            return Ok(self.clone());
        }
        if paths.len() != self.sources.len() {
            return Err("selected class path changed".into());
        }
        for (path, (source, sha)) in paths.iter().zip(&self.sources) {
            if source != path
                || std::fs::File::open(path)
                    .and_then(crate::file_digest::hash)
                    .ok()
                    .as_ref()
                    != Some(sha)
            {
                return Err(format!("{path}: selected input changed after prepare"));
            }
        }
        Ok(self.clone())
    }
}

// The rows are the exact six-column declarations passed to Entrypoints.open, in
// provider order. Nothing after an untrusted main can use the bootstrap proof.
fn canonical_slots(rows: &[String]) -> Result<HashMap<i32, String>, String> {
    let mut slots = HashMap::new();
    let mut seen = HashSet::new();
    let mut trusted = true;
    if !rows.len().is_multiple_of(6) {
        return Err("incomplete declaration".into());
    }
    for (slot, row) in rows.chunks_exact(6).enumerate() {
        if row[0] != "main" {
            continue;
        }
        if !audit().modules.contains_key(&row[4]) && row[4] != "fabric-api" {
            trusted = false;
        }
        let owner = row[1].replace('.', "/");
        let name = if row[2].is_empty() {
            "onInitialize"
        } else {
            &row[2]
        };
        let Some(member) = audit().member(&owner, name, "()V") else {
            continue;
        };
        if row[4] != member.module {
            continue;
        }
        let binary = member.owner.replace('/', ".");
        let (method, definition) = if name == "onInitialize" {
            ("", binary.clone())
        } else {
            (name, format!("{binary}::{name}"))
        };
        if row[1] != binary
            || row[2] != method
            || row[3] != "default"
            || row[5] != definition
            || !seen.insert(&member.owner)
        {
            return Err(format!("ambiguous declaration of {owner}"));
        }
        if trusted {
            slots.insert(slot as i32, owner);
        }
    }
    if seen.len() != audit().members.len() {
        return Err("missing canonical main declaration".into());
    }
    Ok(slots)
}

pub(crate) fn pins<'a>(
    jars: impl IntoIterator<Item = (Option<&'a str>, &'a str)>,
    client: bool,
    stages: &[&str],
    rows: &[String],
) -> Result<PlanAudit, String> {
    if client || !matches!(stages, ["main"] | ["main", "server"]) {
        return Err("not the canonical server main phase".into());
    }
    let audit = audit();
    let jars: Vec<_> = jars.into_iter().collect();
    let mut selected = HashSet::new();
    for &(id, _) in &jars {
        let id = id.ok_or("unknown provider")?;
        if !selected.insert(id) || CLIENT_ONLY.contains(&id) {
            return Err(format!("unexpected server provider {id}"));
        }
    }
    if !selected.contains("fabric-api") {
        return Err(format!("no {} in the launch", audit.fabric_api_jar));
    }
    for id in audit.modules.keys() {
        if !CLIENT_ONLY.contains(&id.as_str()) && !selected.contains(id.as_str()) {
            return Err(format!("missing required server provider {id}"));
        }
    }
    let mut sources = Vec::new();
    let mut bootstrap = Ok(());
    for (id, path) in jars {
        let id = id.ok_or("unknown provider")?;
        let pinned = if id == "fabric-api" {
            Some(&audit.fabric_api_sha256)
        } else {
            audit.modules.get(id).map(|(_, sha)| sha)
        };
        let mut file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let digest = file
            .try_clone()
            .and_then(crate::file_digest::hash)
            .map_err(|e| format!("{path}: {e}"))?;
        if let Some(pin) = pinned {
            if &hex(digest) != pin {
                return Err(format!(
                    "{id} ({path}) has SHA-256 {}, not the audited {pin}",
                    hex(digest)
                ));
            }
        } else {
            // Rewind the very same open file. Never defer a scan to a later path lookup.
            file.rewind().map_err(|e| format!("{path}: {e}"))?;
            if let Err(reason) = scan_mod(audit, file) {
                bootstrap = Err(format!("{id} ({path}): {reason}"));
                break;
            }
        }
        sources.push((path.to_owned(), digest));
    }
    // Keep a vetoed plan for diagnostics (in particular the property-history check).
    Ok(PlanAudit {
        sources,
        slots: canonical_slots(rows)?,
        bootstrap,
    })
}

fn hex(digest: [u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether the counted call `owner#name desc` may skip the epoch: `Ok(())` when every
/// condition holds, else the first one that fails. `property_set`: Java cannot prove
/// [`DUMP_PROPERTY`] stayed absent. `mixins`: Java's rows, or `None` when it
/// could not list the launch's mixins.
pub(crate) fn decide(
    session: &mut Session,
    facts_digest: Option<&str>,
    owner: &str,
    name: &str,
    desc: &str,
    slot: i32,
    property_set: bool,
    mixins: Option<&[String]>,
) -> Result<(), String> {
    let audit = audit();
    let member = audit
        .member(owner, name, desc)
        .ok_or("not an audited member")?;
    let plan = session
        .plan
        .as_mut()
        .ok_or("no launch plan")?
        .as_mut()
        .map_err(|e| e.clone())?;
    // Consume even on a facts/property/mixin veto. A retry cannot gain eligibility.
    if plan.slots.remove(&slot).as_deref() != Some(owner) {
        return Err("not an unused canonical server main slot before foreign code".into());
    }
    if facts_digest != Some(audit.facts_digest.as_str()) {
        return Err(format!(
            "shim facts digest {} is not the audited {}",
            facts_digest.unwrap_or("(none)"),
            audit.facts_digest
        ));
    }
    if property_set {
        return Err(format!(
            "{DUMP_PROPERTY} is set or a mutable properties table escaped"
        ));
    }
    if let Some(writer) = &session.property_written {
        return Err(format!("{writer} was counted before the entrypoint"));
    }
    check_mixins(
        audit,
        member,
        mixins.ok_or("the launch's mixins are unknown")?,
    )?;
    plan.bootstrap.clone()?;
    if !EVENTS.contains(&owner) {
        return Err("bootstrap proof incomplete for this member".into());
    }
    Ok(())
}

/// A row is `mod id \t mixin class \t targets \t names`, lists comma-separated:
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
        if parts.next().is_some() || id.is_empty() || mixin.is_empty() || targets.is_empty() {
            return Err(format!("malformed mixin row {row:?}"));
        }
        // Fabric API's own mixins are in the audit (its closure follows their injectors); the
        // pins make sure they are the audited modules'.
        if id == "fabric-api" || (audit.modules.contains_key(id) && !CLIENT_ONLY.contains(&id)) {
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
        // Even a mixin outside the historical tiers could change the bootstrap.
        return Err(format!("unverified bootstrap mixin {mixin} of {id}"));
    }
    Ok(())
}

// A foreign jar must be passive until its ordinary lifecycle entry. Decline
// unreviewed resources (including service providers, alternate manifests and
// mixin configs), metadata hooks, and definitions in the audited namespaces.
fn scan_mod(audit: &Audit, file: std::fs::File) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let mut metadata = false;
    let mut hook = None;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if name != "fabric.mod.json" && !name.ends_with(".class") {
            hook = Some(format!("unverified bootstrap resource {name}"));
            continue;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{name}: {e}"))?;
        if name == "fabric.mod.json" {
            if metadata {
                return Err("duplicate metadata".into());
            }
            metadata = true;
            let meta = horizon_native_java::fabric_mod_json(&bytes)?;
            if [
                "mixins",
                "accessWidener",
                "classTweaker",
                "languageAdapters",
                "custom",
            ]
            .iter()
            .any(|k| meta.get(k).is_some())
                || meta["entrypoints"].as_object().is_some_and(|entries| {
                    entries
                        .keys()
                        .any(|k| !matches!(k.as_str(), "main" | "server" | "client"))
                })
            {
                hook = Some("unverified bootstrap hooks".into());
            }
            continue;
        }
        if let Some(hit) = class_hit(audit, &name, &bytes) {
            return Err(format!("{name}: {hit}"));
        }
    }
    if !metadata {
        return Err("missing metadata".into());
    }
    if let Some(reason) = hook {
        return Err(reason);
    }
    Ok(())
}

fn protected(name: &str) -> bool {
    [
        "net/fabricmc/",
        "net/minecraft/",
        "com/mojang/",
        "com/google/",
        "org/apache/",
        "org/slf4j/",
        "org/objectweb/",
        "org/spongepowered/",
        "com/llamalad7/",
        "io/netty/",
        "it/unimi/",
        "org/joml/",
        "org/lwjgl/",
        "java/",
        "javax/",
        "jdk/",
        "sun/",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

fn class_hit(audit: &Audit, path: &str, bytes: &[u8]) -> Option<String> {
    let class = match ClassRefs::read(bytes) {
        Ok(class) => class,
        Err(e) => return Some(format!("unreadable class file ({e})")),
    };
    // Check every version, even if this JVM would not select it. Check both the
    // lookup path and this_class, including a mismatched or relocated entry.
    let logical = match path.strip_prefix("META-INF/versions/") {
        Some(versioned) => versioned.split_once('/').map_or(path, |(_, p)| p),
        None => path,
    };
    if protected(logical) || protected(&class.owner) {
        return Some(format!("possible duplicate audited class {}", class.owner));
    }
    if logical.strip_suffix(".class") != Some(class.owner.as_str()) {
        return Some("class name does not match path".into());
    }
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
    owner: String,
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
            if matches!(tag, 10 | 11) {
                let Some(&(12, n, d)) = pool.get(nt) else {
                    return Err("bad method reference");
                };
                utf(d)?;
                member_refs.push((class_name(a)?, utf(n)?));
            }
        }
        // access, this, super, interfaces, fields, methods.
        let owner = class_name(u16_at(at + 2)?)?;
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
        if skip_attributes(at)? != b.len() {
            return Err("invalid class attributes");
        }
        Ok(Self {
            owner,
            methods,
            member_refs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pin tripwire: the committed data names the audited inputs. A new Fabric API or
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
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd"
        );
        assert_eq!(audit.member_count(), 17);
        assert_eq!(
            audit.modules["fabric-api-base"],
            (
                "fabric-api-base-2.1.0+83db0abb5d.jar".to_owned(),
                "7fa396b3839c1fc1b325067eef8fbb91b080f5bf03c49928dbfec32f28e59b72".to_owned()
            )
        );
        assert_eq!(audit.modules.len(), 45);
    }

    fn session() -> Session {
        let mut s = Session::default();
        s.install(Ok(PlanAudit {
            sources: vec![],
            slots: HashMap::from([(3, API_LOOKUP.into())]),
            bootstrap: Ok(()),
        }));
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
            3,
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
                3,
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
                3,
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
        // Outside both tiers, a foreign mixin still changes the audited bootstrap.
        let row = "somemod\tcom.example.M\tcom/example/Unrelated\ttick,*".to_owned();
        assert!(
            decide_lookup(&mut session(), false, &[row])
                .unwrap_err()
                .contains("bootstrap")
        );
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
        s.install(Err("fabric-api-base has another SHA-256".into()));
        assert!(decide_lookup(&mut s, false, &[]).is_err());
        let mut s = session();
        let err = decide(
            &mut s,
            Some("0".repeat(64).as_str()),
            API_LOOKUP,
            "onInitialize",
            "()V",
            3,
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
                3,
                false,
                None
            )
            .is_err()
        );
        let row = "somemod\tcom.example.M\t?\t".to_owned();
        assert!(decide_lookup(&mut session(), false, &[row]).is_err());
    }

    fn rows() -> Vec<String> {
        audit()
            .members
            .iter()
            .flat_map(|m| {
                let binary = m.owner.replace('/', ".");
                let (method, definition) = if m.name == "init" {
                    ("init", format!("{binary}::init"))
                } else {
                    ("", binary.clone())
                };
                [
                    "main".into(),
                    binary,
                    method.into(),
                    "default".into(),
                    m.module.clone(),
                    definition,
                ]
            })
            .collect()
    }

    #[test]
    fn declarations_are_canonical_and_consumed_even_on_veto() {
        let original = rows();
        assert_eq!(canonical_slots(&original).unwrap().len(), 17);
        for (field, value) in [
            (0, "server"),
            (2, "onInitialize"),
            (3, "kotlin"),
            (4, "foreign"),
            (5, "bad"),
        ] {
            let mut changed = original.clone();
            changed[field] = value.into();
            assert!(canonical_slots(&changed).is_err());
        }
        let mut duplicate = original.clone();
        duplicate.extend_from_slice(&original[..6]);
        assert!(canonical_slots(&duplicate).is_err());
        let mut s = session();
        assert!(decide_lookup(&mut s, false, &[]).is_ok());
        assert!(decide_lookup(&mut s, false, &[]).is_err());
        let mut s = session();
        assert!(decide_lookup(&mut s, true, &[]).is_err());
        assert!(decide_lookup(&mut s, false, &[]).is_err());
        s.install(session().plan.unwrap());
        assert!(decide_lookup(&mut s, false, &[]).is_err());
        for writer in ["clearProperty", "setProperties", "setProperty"] {
            let mut s = Session::default();
            s.note_counted("java/lang/System", writer);
            s.install(session().plan.unwrap());
            assert!(
                decide_lookup(&mut s, false, &[])
                    .unwrap_err()
                    .contains(writer)
            );
        }
    }

    #[test]
    fn only_server_main_first_once() {
        for kind in [
            "main-client",
            "fabric-client",
            "main,client",
            "main,main",
            "server,main",
            "server",
        ] {
            let (client, stages) = crate::loader::fabric::stages(kind);
            let error = pins([], client, &stages, &rows()).unwrap_err();
            assert!(error.contains("server main phase"), "{kind}: {error}");
        }
    }

    // A minimal abstract class with one declared method and one CONSTANT_Methodref.
    fn class(owner: &str, method: &str, desc: &str, target: &str, call: &str) -> Vec<u8> {
        fn utf(b: &mut Vec<u8>, s: &str) {
            b.push(1);
            b.extend((s.len() as u16).to_be_bytes());
            b.extend(s.as_bytes());
        }
        let mut b = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65, 0, 13];
        utf(&mut b, owner);
        b.extend([7, 0, 1]);
        utf(&mut b, "java/lang/Object");
        b.extend([7, 0, 3]);
        utf(&mut b, method);
        utf(&mut b, desc);
        utf(&mut b, target);
        b.extend([7, 0, 7]);
        utf(&mut b, call);
        utf(&mut b, "()V");
        b.extend([12, 0, 9, 0, 10, 10, 0, 8, 0, 11]);
        b.extend([
            4, 33, 0, 2, 0, 4, 0, 0, 0, 0, 0, 1, 4, 1, 0, 5, 0, 6, 0, 0, 0, 0,
        ]);
        b
    }

    #[test]
    fn collision_paths_and_open_sites_fail_closed() {
        let hit = |name: &str, bytes: &[u8]| class_hit(audit(), name, bytes);
        let simple = |name: &str| class(name, "run", "()V", "java/lang/Object", "<init>");
        let file = "fx/Main.class";
        let clean = simple("fx/Main");
        assert_eq!(hit(file, &clean), None);
        assert!(
            hit(file, &clean[..clean.len() - 1])
                .unwrap()
                .contains("unreadable")
        );
        for name in [
            API_LOOKUP,
            "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent",
            "net/minecraft/resources/Identifier",
            "com/mojang/math/OctahedralGroup",
        ] {
            for prefix in ["", "META-INF/versions/25/"] {
                let path = format!("{prefix}{name}.class");
                assert!(hit(&path, &simple(name)).unwrap().contains("duplicate"));
                assert!(hit(&path, &clean).unwrap().contains("duplicate"));
                assert!(hit(file, &simple(name)).unwrap().contains("duplicate"));
            }
        }
        let codec = class(
            "fx/Main",
            "getStreamCodec",
            "()Lnet/minecraft/network/codec/StreamCodec;",
            "java/lang/Object",
            "<init>",
        );
        assert!(hit(file, &codec).unwrap().contains("declares"));
        for owner in &audit().constructs {
            assert!(
                hit(file, &class("fx/Main", "run", "()V", owner, "<init>"))
                    .unwrap()
                    .contains("constructs")
            );
        }
        assert!(
            hit(
                file,
                &class(
                    "fx/Main",
                    "run",
                    "()V",
                    "net/fabricmc/fabric/impl/networking/GlobalReceiverRegistry",
                    "startSession"
                )
            )
            .unwrap()
            .contains("calls")
        );
        assert!(scan_mod(audit(), tempfile::tempfile().unwrap()).is_err());
    }

    #[test]
    fn real_zip_rejects_versioned_helper_and_bootstrap_inputs() {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions};
        let scan = |metadata: &[u8], extra: Option<(&str, &[u8])>| {
            let mut jar = ZipWriter::new(tempfile::tempfile().unwrap());
            let opts = SimpleFileOptions::default();
            jar.start_file("fabric.mod.json", opts).unwrap();
            jar.write_all(metadata).unwrap();
            if let Some((path, bytes)) = extra {
                jar.start_file(path, opts).unwrap();
                jar.write_all(bytes).unwrap();
            }
            let mut file = jar.finish().unwrap();
            file.rewind().unwrap();
            scan_mod(audit(), file)
        };
        let meta = br#"{"schemaVersion":1,"id":"foreign","version":"1"}"#;
        scan(meta, None).unwrap();
        let helper = "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent";
        let bytes = class(helper, "run", "()V", "java/lang/Object", "<init>");
        let path = format!("META-INF/versions/25/{helper}.class");
        assert!(
            scan(meta, Some((&path, &bytes)))
                .unwrap_err()
                .contains("duplicate")
        );
        assert!(
            scan(meta, Some(("fx/Bad.class", b"bad")))
                .unwrap_err()
                .contains("unreadable")
        );
        assert!(
            scan(
                meta,
                Some(("META-INF/services/java.lang.System$LoggerFinder", b"fx.Bad"))
            )
            .is_err()
        );
        assert!(scan(br#"{"schemaVersion":1,"id":"foreign","version":"1","entrypoints":{"preLaunch":["fx.Bad"]}}"#,None).is_err());
    }

    #[test]
    #[ignore = "requires DECAF_FABRIC_API_JAR"]
    fn selected_server_modules_are_individually_required_and_pinned() {
        let dir = tempfile::tempdir().unwrap();
        let outer = std::env::var("DECAF_FABRIC_API_JAR").unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&outer).unwrap()).unwrap();
        let mut jars = vec![("fabric-api".to_string(), outer)];
        for (id, (name, _)) in &audit().modules {
            let mut entry = archive.by_name(&format!("META-INF/jars/{name}")).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            let mut nested = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            let meta: Value =
                serde_json::from_reader(nested.by_name("fabric.mod.json").unwrap()).unwrap();
            assert_eq!(meta["id"], *id);
            assert_eq!(
                meta["environment"] == "client",
                CLIENT_ONLY.contains(&id.as_str())
            );
            if meta["environment"] == "client" {
                continue;
            }
            let path = dir.path().join(name);
            std::fs::write(&path, &bytes).unwrap();
            jars.push((id.clone(), path.display().to_string()));
        }
        let check = |jars: &[(String, String)]| {
            pins(
                jars.iter()
                    .map(|(id, path)| (Some(id.as_str()), path.as_str())),
                false,
                &["main"],
                &rows(),
            )
        };
        assert_eq!(jars.len(), 39);
        let plan = check(&jars).unwrap();
        let paths: Vec<_> = jars.iter().map(|(_, path)| path.clone()).collect();
        plan.checked(&paths).unwrap();
        for i in 0..jars.len() {
            let mut missing = jars.clone();
            missing.remove(i);
            assert!(check(&missing).is_err());
        }
        let (_, base) = jars.iter().find(|(id, _)| id == "fabric-api-base").unwrap();
        std::fs::write(base, b"changed nested module").unwrap();
        assert!(check(&jars).unwrap_err().contains("not the audited"));
        assert!(plan.checked(&paths).is_err());
    }
}
