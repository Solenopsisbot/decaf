//! Opt-in file-effect proofs. The artifact is generated locally by
//! tools/game_file_effects.py. A self-reported server hash alone is not a proof.
//!
//! v3 data (w1220 P5 stage 2) may also run JDK and bundled-library classes. Those are pinned
//! by their class bytes, not by the server hash: a closure lists `!Class` for each, and a row
//! `!Class<TAB>sha256` gives the bytes the generator read. [`Proofs::activate`] admits such a
//! member only when every copy of each of its classes the game loader can see has exactly those
//! bytes ([`pinned_digests`]). The generator's dispatch conditions (`@Class#method(desc)`, its
//! `--conditions` output) need a check of loaded mod classes this runtime does not make, so data
//! that carries one is refused outright rather than assumed.
use crate::bridge::{self, ExecContextId};
use horizon_native_java::MethodRef;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const SERVER: &str = "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";
const PROOFS: &str = "0c21cc21f0cca803b45d1ea83aa6d598e9de4ae58ad3196b330cf19c386b06f2";

pub fn identity() -> Value {
    json!({"game_sha256": SERVER, "effects_sha256": PROOFS})
}

pub struct Proofs {
    // Complete declaring / initialization closure, for transformation vetoes, with a
    // `!Class` entry for each pinned class it depends on.
    members: HashMap<String, Vec<String>>,
    // Pinned class (internal name) -> SHA-256 of the class bytes the generator read.
    pinned: HashMap<String, String>,
}

impl Proofs {
    pub fn read(path: &str) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("--fabric-game-file-effects: {e}"))?;
        if format!("{:x}", Sha256::digest(&bytes)) != PROOFS {
            return Err("--fabric-game-file-effects: unverified 26.3 file-effect data".into());
        }
        Self::parse(&bytes, SERVER)
    }

    pub(crate) fn parse(bytes: &[u8], sha: &str) -> Result<Self, String> {
        let mut rows = std::str::from_utf8(bytes)
            .map_err(|e| e.to_string())?
            .lines();
        if rows.next() != Some(format!("game-file-effects-v3\t{sha}").as_str()) {
            return Err("wrong file-effect format or game jar".into());
        }
        let mut members = HashMap::new();
        let mut pinned = HashMap::new();
        for row in rows {
            let (member, closure) = row.split_once('\t').ok_or("missing file-effect closure")?;
            if member.starts_with('@') {
                return Err(
                    "file-effect dispatch conditions are not checked by this runtime".into(),
                );
            }
            if let Some(class) = member.strip_prefix('!') {
                if class.is_empty()
                    || class.contains(['#', '(', ','])
                    || closure.len() != 64
                    || !closure.bytes().all(|b| b.is_ascii_hexdigit())
                    || pinned
                        .insert(class.to_owned(), closure.to_owned())
                        .is_some()
                {
                    return Err("invalid file-effect class pin".into());
                }
                continue;
            }
            let deps: Vec<_> = closure.split(',').map(String::from).collect();
            if deps.iter().any(|s| {
                s.starts_with('@')
                    || !((s.contains('#') && s.contains('('))
                        || (s.len() > 1 && s.starts_with('!') && !s.contains(['#', '('])))
            }) || !deps.iter().any(|s| s == member)
                || members.insert(member.into(), deps).is_some()
            {
                return Err("invalid file-effect closure".into());
            }
        }
        // Every pinned class a closure names has its bytes; a row nobody names is harmless.
        let unpinned = members
            .values()
            .flatten()
            .filter_map(|s| s.strip_prefix('!'))
            .any(|class| !pinned.contains_key(class));
        if unpinned {
            return Err("file-effect closure names an unpinned class".into());
        }
        Ok(Self { members, pinned })
    }

    /// The classes whose bytes [`Self::activate`] needs ([`pinned_digests`]).
    pub fn pinned_classes(&self) -> Vec<String> {
        let mut classes: Vec<_> = self.pinned.keys().cloned().collect();
        classes.sort();
        classes
    }

    pub fn report(&self, report: &Value) -> Value {
        let mut summary = identity();
        let mut inert = Vec::new();
        let mut unknown = Vec::new();
        if let Some(calls) = report["unknown_host_calls"].as_array() {
            for row in calls {
                if let Some(key) = row[0].as_str()
                    && key.starts_with("net/minecraft/")
                    && key.contains('(')
                {
                    if self.members.contains_key(key) {
                        inert.push(key);
                    } else {
                        unknown.push(key);
                    }
                }
            }
        }
        summary["vanilla_inert"] = json!(inert);
        summary["may_touch"] = json!(unknown);
        summary
    }

    /// The members the proofs admit under `changed` (the Mixin hooks) and `digests` (pinned
    /// class -> SHA-256 of every copy the game loader sees, or empty when copies differ or none
    /// was found; [`pinned_digests`]).
    pub fn activate(
        &self,
        changed: &[String],
        selection: u64,
        digests: &HashMap<String, String>,
    ) -> Active {
        let veto: HashSet<_> = changed.iter().map(String::as_str).collect();
        let hooked = |member: &String| {
            if let Some(class) = member.strip_prefix('!') {
                // Different bytes, or a Mixin on the class: what the generator read is not
                // what would run.
                return veto.contains(class) || digests.get(class) != self.pinned.get(class);
            }
            // Parsed closures always include the method itself and every
            // active-use initializer, even a currently empty one.
            let (owner, _) = member.split_once('#').unwrap();
            let (name, _) = member.split_once('(').unwrap();
            veto.contains(owner) || veto.contains(name) || veto.contains(member.as_str())
        };
        let mut active = Active {
            selection,
            digest: format!("{:x}", Sha256::digest(changed.join("\n"))),
            ..Default::default()
        };
        if !veto.contains("") && !veto.contains("?") {
            active.members.extend(
                self.members
                    .iter()
                    .filter(|(_, deps)| !deps.iter().any(hooked))
                    .map(|(member, _)| member.clone()),
            );
        }
        active
    }
}

/// SHA-256 of `class`'s bytes for each pinned class, read through the Fabric loader the game and
/// mods load through (`decaf.rt.GameClassPins`): every copy it can see, its own and its
/// parents'. A class with no copy, or copies that differ, maps to "", which no pin matches.
pub fn pinned_digests(
    env: &mut jni::JNIEnv,
    proofs: &Proofs,
) -> Result<HashMap<String, String>, String> {
    let classes = proofs.pinned_classes();
    let names = env
        .new_object_array(
            classes.len() as i32,
            "java/lang/String",
            jni::objects::JObject::null(),
        )
        .map_err(|e| e.to_string())?;
    for (i, class) in classes.iter().enumerate() {
        let name = env.new_string(class).map_err(|e| e.to_string())?;
        env.set_object_array_element(&names, i as i32, name)
            .map_err(|e| e.to_string())?;
    }
    let answer = env
        .call_static_method(
            "decaf/rt/GameClassPins",
            "digests",
            "([Ljava/lang/String;)[Ljava/lang/String;",
            &[(&names).into()],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let answer = jni::objects::JObjectArray::from(answer);
    let mut digests = HashMap::new();
    for (i, class) in classes.into_iter().enumerate() {
        let digest = env
            .get_object_array_element(&answer, i as i32)
            .map_err(|e| e.to_string())?;
        let digest: String = env
            .get_string((&digest).into())
            .map_err(|e| e.to_string())?
            .into();
        digests.insert(class, digest);
    }
    Ok(digests)
}

// A late Mixin selection can happen during reentrant Java work or on
// a worker. Revocation must not require borrowing the live bridge state.
use std::sync::atomic::{AtomicU64, Ordering};
static SELECTION: AtomicU64 = AtomicU64::new(0);

pub fn selection() -> u64 {
    SELECTION.load(Ordering::SeqCst)
}

pub extern "system" fn reselected(_: jni::JNIEnv, _: jni::objects::JClass) {
    SELECTION.fetch_add(1, Ordering::SeqCst);
    // Every launch: both views of the plan the host settled read the first
    // selection (`HostContext::settle_selected_mixins`, one revocation).
    horizon_native_java::clinit_hooks::revoke();
}

#[derive(Default)]
pub struct Active {
    members: HashSet<String>,
    selection: u64,
    pub digest: String,
}

impl Active {
    pub fn len(&self) -> usize {
        if self.selection == selection() {
            self.members.len()
        } else {
            0
        }
    }

    pub fn permits(&self, r: &MethodRef) -> bool {
        !self.members.is_empty()
            && self.selection == selection()
            && r.owner.starts_with("net/minecraft/")
            && bridge::current_exec_context() == ExecContextId::Thread(0)
            && self
                .members
                .contains(&format!("{}#{}{}", r.owner, r.name, r.descriptor))
    }
}
