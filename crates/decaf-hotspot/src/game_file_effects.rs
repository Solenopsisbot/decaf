//! Opt-in file-effect proofs. The artifact is generated locally by
//! tools/game_file_effects.py. A self-reported server hash alone is not a proof.
use crate::bridge::{self, ExecContextId};
use horizon_native_java::MethodRef;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const SERVER: &str = "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6";
const PROOFS: &str = "eef4def1ef2536cb6c4f791d6fe57f1fc9115970cc935be7dbf9d7ab78af6703";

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
        if rows.next() != Some(format!("game-file-effects-v1\t{sha}").as_str()) {
            return Err("wrong file-effect format or game jar".into());
        }
        let mut members = HashMap::new();
        for row in rows {
            let (member, classes) = row.split_once('\t').ok_or("missing file-effect closure")?;
            let deps: Vec<_> = classes.split(',').map(String::from).collect();
            let (owner, _) = member.split_once('#').ok_or("missing owner")?;
            if !deps.iter().any(|s| s == owner) || members.insert(member.into(), deps).is_some() {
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

    pub fn activate(&self, changed: &[String]) -> Active {
        if changed.iter().any(|c| c.is_empty() || c == "?") {
            return Active::default();
        }
        let veto: HashSet<_> = changed.iter().collect();
        Active(
            self.members
                .iter()
                .filter(|(_, deps)| !deps.iter().any(|c| veto.contains(c)))
                .map(|(member, _)| member.clone())
                .collect(),
        )
    }
}

#[derive(Default)]
pub struct Active(HashSet<String>);

impl Active {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn permits(&self, r: &MethodRef) -> bool {
        !self.0.is_empty()
            && r.owner.starts_with("net/minecraft/")
            && bridge::current_exec_context() == ExecContextId::Thread(0)
            && self
                .0
                .contains(&format!("{}#{}{}", r.owner, r.name, r.descriptor))
    }
}
