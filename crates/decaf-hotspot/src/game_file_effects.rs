//! Opt-in file-effect proofs. The artifact is generated locally by
//! tools/game_file_effects.py. A self-reported server hash alone is not a proof.
use crate::bridge::{self, ExecContextId};
use horizon_native_java::MethodRef;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const SERVER: &str = "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";
const PROOFS: &str = "39660052c2be452fb049e9318cd62d45ac4b13ff5a4f8e358aa6df42729d1fba";

pub fn identity() -> Value {
    json!({"game_sha256": SERVER, "effects_sha256": PROOFS})
}

pub struct Proofs {
    // Complete declaring / initialization closure, for transformation vetoes.
    members: HashMap<String, Vec<String>>,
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
        if rows.next() != Some(format!("game-file-effects-v2\t{sha}").as_str()) {
            return Err("wrong file-effect format or game jar".into());
        }
        let mut members = HashMap::new();
        for row in rows {
            let (member, closure) = row.split_once('\t').ok_or("missing file-effect closure")?;
            let deps: Vec<_> = closure.split(',').map(String::from).collect();
            if deps.iter().any(|s| !s.contains('#') || !s.contains('('))
                || !deps.iter().any(|s| s == member)
                || members.insert(member.into(), deps).is_some()
            {
                return Err("invalid file-effect closure".into());
            }
        }
        Ok(Self { members })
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

    pub fn activate(&self, changed: &[String], selection: u64) -> Active {
        let veto: HashSet<_> = changed.iter().map(String::as_str).collect();
        let hooked = |member: &String| {
            // Parsed v2 closures always include the method itself and every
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

// A late Mixin selection can happen during reentrant Java work or on
// a worker. Revocation must not require borrowing the live bridge state.
use std::sync::atomic::{AtomicU64, Ordering};
static SELECTION: AtomicU64 = AtomicU64::new(0);

pub fn selection() -> u64 {
    SELECTION.load(Ordering::SeqCst)
}

pub extern "system" fn reselected(_: jni::JNIEnv, _: jni::objects::JClass) {
    SELECTION.fetch_add(1, Ordering::SeqCst);
    // Every launch: the host's codec-constant gate read the first selection.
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
