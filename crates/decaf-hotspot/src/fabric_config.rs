//! Explicit Fabric CLI inputs. No host file access.
use horizon_native_java::{NativeJar, StdHost};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct FabricConfig {
    files: BTreeMap<String, String>,
    pub load_late: Option<String>,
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
        self.files.is_empty() && self.load_late.is_none()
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

    pub fn annotate(&self, report: &mut Value) {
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
            let manifest = match &self.load_late {
                Some(raw) => json!({"files": self.manifest(), "fabric_load_late": raw}),
                None => self.manifest(),
            };
            format!("{:x}", Sha256::digest(manifest.to_string()))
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
