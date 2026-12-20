//! Explicit Fabric CLI inputs. No host file access.
use horizon_native_java::{NativeJar, StdHost};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct FabricConfig {
    files: BTreeMap<String, String>,
    pub load_late: Option<String>,
    pub use_server_arguments: bool,
    /// The declared launch (`declared_launch.rs`): the default for an eligible configured
    /// launch, or asked for with `--fabric-tmpdir /tmp`.
    pub declared_tmpdir: bool,
    /// `--fabric-undeclared`: run a configured launch undeclared.
    pub undeclared: bool,
    /// Why a configured launch runs undeclared, for the report.
    pub undeclared_reason: Option<&'static str>,
    /// The declared launch's inputs as the JVM answered them right after it was created.
    pub launch: std::sync::OnceLock<Value>,
    /// `--fabric-epoch-ladder`: the opt-in first-mark diagnostic (`fabric_epoch_ladder`).
    /// Changes no answer, so it is neither part of [`Self::is_empty`] nor of the cache key.
    pub epoch_ladder: bool,
    pub game_effects: Option<crate::game_file_effects::Proofs>,
    pub production_client: bool,
}

impl FabricConfig {
    pub fn add(&mut self, input: &str) -> Result<(), String> {
        let (name, text) = input
            .split_once('=')
            .ok_or("--fabric-config expects NAME=TEXT")?;
        if name.is_empty()
            || name.len() > 255
            || matches!(name, "." | "..")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("--fabric-config requires a plain file name using ASCII letters, digits, dot, dash or underscore".into());
        }
        if self.files.contains_key(name) {
            return Err(format!("duplicate --fabric-config file {name}"));
        }
        self.files.insert(name.into(), text.into());
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.load_late.is_none()
            && !self.use_server_arguments
            && !self.declared_tmpdir
            && !self.undeclared
            && self.game_effects.is_none()
            && !self.production_client
    }

    /// Install once, before the first plugin. Normal snapshot and restore then
    /// give the JVM the same original files as the interpreter.
    pub fn seed(&self, host: &mut StdHost) -> Result<(), String> {
        host.seed_fabric_config_files(&self.files)
    }

    /// Include isolated Mixin planning hosts before any selected jar is linked.
    pub fn configure_plugins<'a>(&self, jars: impl Iterator<Item = &'a mut NativeJar>) {
        NativeJar::configure_fabric_plugins(jars, self.load_late.as_deref(), &self.files);
    }

    fn tmpdir_inputs() -> Value {
        json!({"os.name": "Linux", "java.io.tmpdir": "/tmp", "io.netty.tmpdir": null,
               "io.netty.native.workdir": null, "TMPDIR": null})
    }

    pub fn annotate(&self, report: &mut Value) {
        if let Some(proofs) = &self.game_effects {
            report["fabric_game_file_effects"] = proofs.report(report);
        }
        if self.declared_tmpdir {
            report["fabric_tmpdir"] = Self::tmpdir_inputs();
            report["fabric_declared_launch"] = match self.launch.get() {
                Some(inputs) => {
                    crate::declared_launch::report(inputs, crate::declared_launch::options())
                }
                None => json!({"declared": true, "inputs": "unrecorded"}),
            };
        } else if let Some(reason) = self.undeclared_reason {
            report["fabric_declared_launch"] = json!({"declared": false, "reason": reason});
        }
        if self.production_client {
            report["fabric_client_unset"] = json!(["fabric.development", "fabric.client.gametest"]);
        }
        if self.use_server_arguments {
            report["fabric_argument_policy"] = json!("resolver");
        }
        if let Some(value) = &self.load_late {
            report["fabric_load_late"] = json!(value);
        }
        if !self.files.is_empty() {
            report["fabric_config"] = self.manifest();
        }
    }

    /// A plugin can change woven methods without changing the selected mixin names.
    pub fn cache_key(&self) -> Option<String> {
        (!self.is_empty()).then(|| {
            let mut manifest = match (&self.load_late, self.use_server_arguments) {
                (raw, true) => json!({"files": self.manifest(), "fabric_load_late": raw,
                    "fabric_argument_policy": "resolver"}),
                (Some(raw), false) => json!({"files": self.manifest(), "fabric_load_late": raw}),
                (None, false) => self.manifest(),
            };
            if self.production_client {
                manifest = json!({"production_client": true, "config": manifest});
            }
            let manifest = if self.declared_tmpdir {
                json!({"fabric_tmpdir": Self::tmpdir_inputs(), "config": manifest,
                    "declared_launch": crate::declared_launch::keyed(
                        self.launch.get(), crate::declared_launch::options())})
            } else {
                manifest
            };
            let manifest = if self.game_effects.is_some() {
                json!({"game_file_effects": crate::game_file_effects::identity(), "config": manifest})
            } else {
                manifest
            };
            let digest = format!("{:x}", Sha256::digest(manifest.to_string()));
            // The prefix makes the Fabric loader compute the Mixin-changed member set
            // (`gameFileChanges`). w1220 P5 review: the declared launch needs it too, for the
            // host's Mixin-hook rule (horizon-native-java `game_mixin_hooks.rs`).
            if self.game_effects.is_some() || self.declared_tmpdir {
                format!("game-file-effects-v2:{digest}")
            } else {
                digest
            }
        })
    }

    fn manifest(&self) -> Value {
        Value::Array(self.files.iter().map(|(name, text)| json!({
            "name": name, "bytes": text.len(), "sha256": format!("{:x}", Sha256::digest(text.as_bytes()))
        })).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::Host;

    #[test]
    fn declared_tmpdir_keys_the_launch() {
        let mut config = FabricConfig {
            use_server_arguments: true,
            ..Default::default()
        };
        let stock = config.cache_key();
        config.declared_tmpdir = true;
        assert_ne!(stock, config.cache_key());
        // w1220 P5: the recorded inputs key the launch too, and an unrecorded launch never
        // shares a recorded one's key.
        let unrecorded = config.cache_key();
        config
            .launch
            .set(json!({"runtime:maxMemory": "536870912", "property:user.home": "/a"}))
            .unwrap();
        let recorded = config.cache_key();
        assert_ne!(unrecorded, recorded);
        let other = FabricConfig {
            use_server_arguments: true,
            declared_tmpdir: true,
            ..Default::default()
        };
        other
            .launch
            .set(json!({"runtime:maxMemory": "1073741824", "property:user.home": "/a"}))
            .unwrap();
        assert_ne!(other.cache_key(), recorded);
        let home = FabricConfig {
            use_server_arguments: true,
            declared_tmpdir: true,
            ..Default::default()
        };
        home.launch
            .set(json!({"runtime:maxMemory": "536870912", "property:user.home": "/b"}))
            .unwrap();
        assert_eq!(home.cache_key(), recorded, "user.home is report-only");
        let mut report = json!({});
        config.annotate(&mut report);
        assert_eq!(
            report["fabric_tmpdir"],
            json!({"os.name": "Linux", "java.io.tmpdir": "/tmp",
            "io.netty.tmpdir": null, "io.netty.native.workdir": null, "TMPDIR": null})
        );
        assert_eq!(report["fabric_declared_launch"]["declared"], true);
        assert_eq!(
            report["fabric_declared_launch"]["inputs"]["property:user.home"],
            "/a"
        );
        let mut undeclared = FabricConfig {
            use_server_arguments: true,
            undeclared_reason: Some("TMPDIR is set"),
            ..Default::default()
        };
        let mut report = json!({});
        undeclared.annotate(&mut report);
        assert_eq!(
            report["fabric_declared_launch"],
            json!({"declared": false, "reason": "TMPDIR is set"})
        );
        assert!(report.get("fabric_tmpdir").is_none());
        undeclared.undeclared_reason = None;
        let mut report = json!({});
        undeclared.annotate(&mut report);
        assert!(report.get("fabric_declared_launch").is_none());
    }

    #[test]
    fn the_standalone_provider_is_distinct_from_unspecified_arguments() {
        let mut config = FabricConfig::default();
        assert!(config.cache_key().is_none());
        config.add("a.txt=text").unwrap();
        let files_only = config.cache_key();
        config.use_server_arguments = true;
        assert_ne!(config.cache_key(), files_only);
        let mut report = json!({});
        config.annotate(&mut report);
        assert_eq!(report["fabric_argument_policy"], "resolver");
        assert!(report.get("fabric_argument_source").is_none());
    }

    #[test]
    fn fabric_config_is_flat_and_preserves_original_bytes() {
        let mut config = FabricConfig::default();
        for bad in [
            "", "=a", ".=x", "..=x", "/etc=x", "a/b=c", "a\\b=c", "c:=x", "flag",
        ] {
            assert!(config.add(bad).is_err(), "{bad}");
        }
        config.add("demo.conf=a=b\né\n").unwrap();
        assert!(config.add("demo.conf=other").is_err());
        config.add("empty=").unwrap();
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert!(config.seed(&mut host).is_err());
        let (_, files, bytes, _) = host.persistent_io_state();
        let path = "/horizon/game/config/demo.conf";
        assert_eq!(files[path], "a=b\né\n");
        assert_eq!(bytes[path], files[path].as_bytes());
        assert!(bytes["/horizon/game/config/empty"].is_empty());
        assert_eq!(config.manifest()[0]["bytes"], 7);
        assert!(!config.manifest().to_string().contains("a=b"));
    }

    #[test]
    fn fabric_config_cannot_overwrite_unknown_paths_or_partially_seed() {
        let mut config = FabricConfig::default();
        config.add("a=first").unwrap();
        config.add("b=second").unwrap();
        let mut host = StdHost::default();
        host.mark_presented_paths_unknown(["/horizon/game/config/b"]);
        assert!(config.seed(&mut host).is_err());
        assert!(host.io_file_unknown("/horizon/game/config/b"));
        assert!(
            !host
                .persistent_io_state()
                .1
                .contains_key("/horizon/game/config/a")
        );
    }
}
