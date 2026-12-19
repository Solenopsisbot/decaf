//! One Fabric launch's Mixin decisions. Query after selection and re-read after
//! re-selection. Only an observed, exact veto can retire a declared hook.
//! Class names are internal names, e.g. `net/minecraft/world/level/block/Block`.

use jni::JNIEnv;
use jni::objects::JString;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Prepared,
    Vetoed,
    Filtered,
    Unresolved,
}

#[derive(Debug)]
pub struct Decision {
    pub provider: String,
    pub config: String,
    pub mixin: String,
    pub target: String,
    pub state: State,
    pub exact: bool,
    pub reason: String,
}

#[derive(Debug)]
pub struct Selection {
    digest: String,
    current: bool,
    configs: BTreeMap<String, String>,
    entries: Vec<Decision>,
}

impl Selection {
    /// A cache dependency in addition to pack, class, method, environment and policy inputs.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Count attribution only. A clean config can contain filtered declarations.
    pub fn config_exact(&self, config: &str) -> bool {
        self.current && self.configs.get(config).is_some_and(String::is_empty)
    }

    pub fn entries(&self) -> &[Decision] {
        &self.entries
    }

    /// False on a missing, ambiguous or uncertain match. Consult the static
    /// inventory too, including unknown targets and any other configs or hooks.
    pub fn exact_veto(&self, provider: &str, config: &str, mixin: &str, target: &str) -> bool {
        if !self.current || target == "?" {
            return false;
        }
        let mut seen = false;
        for e in &self.entries {
            if e.provider == provider && e.config == config && e.mixin == mixin {
                if e.target == "?" {
                    return false;
                }
                if e.target == target {
                    if seen || !e.exact || e.state != State::Vetoed {
                        return false;
                    }
                    seen = true;
                }
            }
        }
        seen
    }

    /// Decode the trusted runtime's `mixin.selection_artifact` report field.
    /// Unsupported versions or malformed rows supply no evidence.
    pub fn from_artifact(artifact: &Value) -> Option<Self> {
        let data = &artifact["data"];
        if data["version"].as_u64()? != 1 {
            return None;
        }
        let current = data["current"].as_bool()?;
        let digest = artifact["digest"].as_str()?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let configs = data["configs"]
            .as_object()?
            .iter()
            .map(|(name, reason)| Some((name.clone(), reason.as_str()?.to_owned())))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let mut entries = Vec::new();
        for row in data["entries"].as_array()? {
            let state = match row["state"].as_str()? {
                "prepared" => State::Prepared,
                "vetoed" => State::Vetoed,
                "filtered" => State::Filtered,
                "unresolved" => State::Unresolved,
                _ => return None,
            };
            let config = row["config"].as_str()?;
            let reason = row["reason"].as_str()?;
            let exact = row["exact"].as_bool()?;
            if exact
                && (!current
                    || !reason.is_empty()
                    || !configs.get(config)?.is_empty()
                    || !matches!(state, State::Prepared | State::Vetoed))
            {
                return None;
            }
            entries.push(Decision {
                provider: row["provider"].as_str()?.into(),
                config: config.into(),
                mixin: row["mixin"].as_str()?.into(),
                target: row["target"].as_str()?.into(),
                state,
                exact,
                reason: reason.into(),
            });
        }
        Some(Self {
            digest: digest.into(),
            current,
            configs,
            entries,
        })
    }
}

/// Fetch the current snapshot without running another selection or reading a jar.
/// None before publication, without the weaver or after failure. A snapshot is
/// launch-local. Never retain it across a late config or another launch.
pub fn current(env: &mut JNIEnv<'_>) -> Result<Option<Selection>, String> {
    let value = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "mixinSelection",
            "()Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    if value.is_null() {
        return Ok(None);
    }
    let text: String = env
        .get_string(&JString::from(value))
        .map_err(|e| e.to_string())?
        .into();
    let artifact = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Selection::from_artifact(&artifact)
        .map(Some)
        .ok_or_else(|| "Invalid Mixin selection artifact".into())
}
