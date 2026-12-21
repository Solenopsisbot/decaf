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
    /// Wave 1220 I2: the player's game jar, declared for the game-class island
    /// (`--fabric-game-jar`, docs/hotspot/island.md "Launch integration").
    pub game_jar: Option<GameJar>,
}

/// The game jar a launch declares (`--fabric-game-jar PATH`): the vanilla 26.3 server bundler or
/// its inner jar, as `decaf.rt.island.GameJar` accepts it. Only the island reads it, on the
/// player's machine; nothing of it is shipped or answered to a mod.
///
/// It is part of the launch's facts (the report's `fabric_game_jar`: path, size, SHA-256) and of
/// its cache key (size and SHA-256). The path is not in the key: no answer depends on where the
/// file lies, and the bytes the island reads are checked again when it opens the jar
/// (`GameJar.open` hashes the inner jar after copying it out, against the declaration's pin).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GameJar {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

impl GameJar {
    /// Read and hash the file at `path` once, as the launch declares it.
    pub fn read(path: &str) -> Result<Self, String> {
        use std::io::Read;
        if path.is_empty() {
            return Err("--fabric-game-jar expects one file".into());
        }
        let mut file =
            std::fs::File::open(path).map_err(|e| format!("--fabric-game-jar {path}: {e}"))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let mut bytes = 0u64;
        loop {
            let n = file
                .read(&mut buffer)
                .map_err(|e| format!("--fabric-game-jar {path}: {e}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            bytes += n as u64;
        }
        Ok(Self {
            path: path.to_owned(),
            bytes,
            sha256: format!("{:x}", hasher.finalize()),
        })
    }

    fn identity(&self) -> Value {
        json!({"bytes": self.bytes, "sha256": self.sha256})
    }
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
            && self.game_jar.is_none()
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
        if let Some(jar) = &self.game_jar {
            report["fabric_game_jar"] =
                json!({"path": jar.path, "bytes": jar.bytes, "sha256": jar.sha256});
        }
    }

    /// The declared config files as the island's `Declared.configInputs` takes them: the path a
    /// plugin reads (`config/NAME`) and the SHA-256 of its text, in name order.
    pub fn config_inputs(&self) -> Vec<String> {
        self.files
            .iter()
            .flat_map(|(name, text)| {
                [
                    format!("config/{name}"),
                    format!("{:x}", Sha256::digest(text.as_bytes())),
                ]
            })
            .collect()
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
            // I2: the island's classes come from this jar, and the weaver keeps the Mixins on
            // them, so a launch with an island never shares a cache with one without.
            let manifest = match &self.game_jar {
                Some(jar) => json!({"game_jar": jar.identity(), "config": manifest}),
                None => manifest,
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

    /// I2: a declared game jar is in the launch's facts (path, size, hash) and keys it by its
    /// bytes alone: another jar is another key, the same jar elsewhere is the same key.
    #[test]
    fn a_declared_game_jar_keys_the_launch_by_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            dir.path().join("a.jar"),
            dir.path().join("b.jar"),
            dir.path().join("c.jar"),
        );
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"one").unwrap();
        std::fs::write(&c, b"two").unwrap();
        let read = |p: &std::path::Path| GameJar::read(p.to_str().unwrap()).unwrap();
        let mut config = FabricConfig::default();
        assert!(config.cache_key().is_none());
        config.game_jar = Some(read(&a));
        assert!(!config.is_empty());
        let key_a = config.cache_key();
        assert!(key_a.is_some());
        config.game_jar = Some(read(&b));
        assert_eq!(config.cache_key(), key_a, "the path is not in the key");
        config.game_jar = Some(read(&c));
        assert_ne!(config.cache_key(), key_a, "the bytes are");
        let mut report = json!({});
        config.annotate(&mut report);
        assert_eq!(report["fabric_game_jar"]["bytes"], 3);
        assert_eq!(
            report["fabric_game_jar"]["sha256"],
            "3fc4ccfe745870e2c0d99f71f30ff0656c8dedd41cc1d7d3d376b0dbe685e2f3"
        );
        assert_eq!(report["fabric_game_jar"]["path"], c.to_str().unwrap());
        assert!(GameJar::read(dir.path().join("absent").to_str().unwrap()).is_err());
        assert!(GameJar::read("").is_err());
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
