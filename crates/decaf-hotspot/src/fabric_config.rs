//! Explicit Fabric CLI inputs. Only the requested client jar is read here.
use horizon_native_java::{DefaultLanguage, NativeJar, PresentedFolder, StdHost};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Read;
use std::sync::Arc;

/// Private launch input. The jar is never added to either class path or the host resource map.
#[derive(Clone)]
pub(crate) struct ClientVersion {
    version: Vec<u8>,
    /// Every entry name, one per line, in the central directory's order. Names only: they give
    /// the client's builtin `minecraft` container its root (`loader/builtin_roots.rs`).
    names: Arc<str>,
    /// The bytes of the few entries a mod may read through that root ([`Self::READABLE`]).
    data: Arc<[(String, Vec<u8>)]>,
    /// The keys of the default `Language`, from [`Self::LANGUAGE_FILES`]. Their text is not kept.
    language: DefaultLanguage,
}

impl ClientVersion {
    const JAR: &str = "4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d";
    const ENTRY: &str = "70444a856374443fbd57e4b23e9acfdd50309b25906ced3e3cf658abf25dd3ae";
    /// SHA-256 of [`Self::names`] over that jar: 34,227 names, each followed by a newline.
    const NAMES: &str = "2616c63acb3493adc5cc4ce248bf3b4307bdcf66625ccfb490197429f72149a6";
    /// The only entries whose bytes are kept: Moog's Structure Lib (`Files.readString`) and
    /// Cristel Lib (`Files.newInputStream`) read the game's own structure sets.
    const READABLE: &str = "data/minecraft/worldgen/structure_set/";
    /// SHA-256 of [`Self::data`] over that jar: for each of the 21 `.json` entries under
    /// [`Self::READABLE`], in the jar's order, its name, a newline and its 7,882 bytes in all.
    const DATA: &str = "839e559a52242e7376a7fc85a02d2a76dbd8e3ece4d1b89173d9da48df82dde2";
    /// What `Language.loadDefault` reads, with each size.
    const LANGUAGE_FILES: [(&str, u64); 2] = [
        ("assets/minecraft/lang/en_us.json", 546_577),
        ("assets/minecraft/lang/deprecated.json", 29_552),
    ];
    /// SHA-256 of [`Self::LANGUAGE_FILES`] over that jar: each name, a newline and its bytes.
    const LANGUAGE: &str = "c215f69c3e5a28f3a574efdddb78be4cfef47f3c1ec1735caa75529825678090";

    pub fn read(path: &str) -> Result<Self, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|e| e.to_string())?;
        if format!("{:x}", hash.finalize()) != Self::JAR {
            return Err("expected the pinned Fabric 26.3 client jar".into());
        }
        let mut jar = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        jar.by_name("version.json")
            .map_err(|e| e.to_string())?
            .take(422 + 1) // bound a replacement between the jar and entry checks
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if format!("{:x}", Sha256::digest(&bytes)) != Self::ENTRY {
            return Err("changed 26.3 client version.json".into());
        }
        let mut names = String::new();
        for i in 0..jar.len() {
            let name = jar
                .name_for_index(i)
                .ok_or("missing client jar entry name")?
                .map_err(|e| e.to_string())?;
            writeln!(names, "{name}").map_err(|e| e.to_string())?;
        }
        if format!("{:x}", Sha256::digest(&names)) != Self::NAMES {
            return Err("changed 26.3 client entry names".into());
        }
        let mut data = Vec::new();
        let mut hash = Sha256::new();
        for name in names
            .lines()
            .filter(|name| name.starts_with(Self::READABLE) && name.ends_with(".json"))
        {
            let mut bytes = Vec::new();
            jar.by_name(name)
                .map_err(|e| e.to_string())?
                .take(1794 + 1) // the largest, bounded as above
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            hash.update(name);
            hash.update(b"\n");
            hash.update(&bytes);
            data.push((name.to_owned(), bytes));
        }
        if format!("{:x}", hash.finalize()) != Self::DATA {
            return Err("changed 26.3 client structure sets".into());
        }
        let mut files = Vec::new();
        let mut hash = Sha256::new();
        for (name, size) in Self::LANGUAGE_FILES {
            let mut bytes = Vec::new();
            jar.by_name(name)
                .map_err(|e| e.to_string())?
                .take(size + 1) // bounded as above
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            hash.update(name);
            hash.update(b"\n");
            hash.update(&bytes);
            files.push(bytes);
        }
        if format!("{:x}", hash.finalize()) != Self::LANGUAGE {
            return Err("changed 26.3 client default language".into());
        }
        Ok(Self {
            version: bytes,
            names: names.into(),
            data: data.into(),
            language: DefaultLanguage::vanilla(&files[0], &files[1])?,
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.version
    }

    pub fn names(&self) -> &str {
        &self.names
    }

    /// Entry names and their exact bytes, in the jar's order.
    pub fn data(&self) -> &[(String, Vec<u8>)] {
        &self.data
    }

    /// The default `Language` of a launch with no other copy of its files.
    pub fn language(&self) -> &DefaultLanguage {
        &self.language
    }
}

/// The declared game folder, as text. `decaf.rt.FabricInstall` reads it and checks it against the
/// launch. It never adds a jar, and no path it names is opened.
#[derive(Clone)]
pub(crate) struct InstallView(Vec<u8>);

impl InstallView {
    /// A view of `rows`, for tests outside this module.
    #[cfg(test)]
    pub(crate) fn of_rows(rows: &str) -> Self {
        Self(format!("decaf-fabric-install 1\ndir .\n{rows}").into_bytes())
    }

    const LIMIT: u64 = 4 << 20;

    pub fn read(path: &str) -> Result<Self, String> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(Self::LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > Self::LIMIT {
            return Err(format!("larger than {} bytes", Self::LIMIT));
        }
        Ok(Self(bytes))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// What the list says is in the game folder, for the file model. A listed path is unknown
    /// unless it is a folder listed whole, or a config file this launch supplies (`files`, by
    /// name below `config`) with the listed bytes. A list the reader cannot follow makes the
    /// whole game folder unknown; `decaf.rt.FabricInstall` refuses such a launch.
    fn presented(&self, files: &BTreeMap<String, String>) -> PresentedFolder {
        const GAME: &str = "/horizon/game";
        let mut given: BTreeMap<String, &str> = files
            .iter()
            .map(|(name, text)| (format!("config/{name}"), text.as_str()))
            .collect();
        let mut folder = PresentedFolder::default();
        let rows = std::str::from_utf8(&self.0).ok().and_then(|text| {
            text.strip_prefix("decaf-fabric-install 1\n")
                .filter(|rows| rows.is_empty() || rows.ends_with('\n'))
        });
        let plain = |path: &str| !path.split('/').any(|part| matches!(part, "" | "." | ".."));
        let mut followed = rows.is_some();
        for row in rows.unwrap_or_default().split_terminator('\n') {
            let (kind, sha, path) = match row.split_once(' ') {
                Some((kind @ ("dir" | "opaque"), path)) => (kind, "", path),
                Some(("file", rest)) => match rest.split_once(' ') {
                    Some((sha, path)) => ("file", sha, path),
                    None => ("", "", ""),
                },
                _ => ("", "", ""),
            };
            if kind == "dir" && path == "." {
                continue;
            }
            if kind.is_empty() || !plain(path) {
                followed = false;
                continue;
            }
            let supplied = match (kind, given.get(path)) {
                ("opaque", Some(_)) => true,
                ("file", Some(text)) => sha == format!("{:x}", Sha256::digest(text.as_bytes())),
                _ => false,
            };
            if supplied {
                continue;
            }
            // Listed otherwise than the launch supplies it.
            given.remove(path);
            let at = format!("{GAME}/{path}");
            if kind == "dir" {
                folder.dirs.push(at);
            } else {
                folder.opaque.push(at);
            }
        }
        if !followed {
            given.clear();
            folder = PresentedFolder::default();
            folder.opaque.push(GAME.to_owned());
        }
        folder.given = given.keys().map(|path| format!("{GAME}/{path}")).collect();
        folder
    }

    /// Whether the list says that nothing in the game folder has this `name`. The game folder
    /// itself is always listed whole, so a plain name with no line is absent. A name below
    /// `config` needs more: `dir config`, which says that `config` is listed whole too.
    /// `opaque config` says nothing about its children. No line means there is no `config`, but
    /// the model always has one, so that list does not describe this launch.
    /// `decaf.rt.FabricInstall` checks every other line before any mod code runs in the JVM.
    fn check_absent(&self, name: &str) -> Result<(), String> {
        let text = std::str::from_utf8(&self.0).map_err(|_| "the install view is not UTF-8")?;
        let rows = text
            .strip_prefix("decaf-fabric-install 1\ndir .\n")
            .filter(|rows| rows.is_empty() || rows.ends_with('\n'))
            .ok_or("the install view does not list the game folder")?;
        let in_config = name.starts_with("config/");
        let mut config_listed = false;
        for row in rows.split_terminator('\n') {
            let path = match row.split_once(' ') {
                Some(("dir" | "opaque", path)) => path,
                Some(("file", rest)) => rest.split_once(' ').map_or("", |(_, path)| path),
                _ => "",
            };
            if path.is_empty() {
                return Err("the install view has a malformed line".into());
            }
            if path
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            {
                return Err(format!(
                    "the install view lists {name}, so it is not absent"
                ));
            }
            if !in_config {
                continue;
            }
            // Another spelling of a path must not hide the name.
            if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
                return Err("the install view has a malformed line".into());
            }
            if path == "config" {
                if config_listed || row != "dir config" {
                    return Err("the install view does not list config as one folder".into());
                }
                config_listed = true;
            } else if path.starts_with("config/") && !config_listed {
                return Err(format!("the install view lists {path} before its folder"));
            }
        }
        if in_config && !config_listed {
            return Err("the install view does not list the config folder".into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct FabricConfig {
    files: BTreeMap<String, String>,
    session_files: BTreeSet<String>,
    /// `--fabric-session-folder`: names in the game folder, or in its `config`, that the
    /// install view shows absent.
    session_folders: BTreeSet<String>,
    pub load_late: Option<String>,
    pub use_server_arguments: bool,
    /// The declared launch (`declared_launch.rs`): the default for an eligible configured
    /// server launch, or asked for with `--fabric-tmpdir /tmp`, which a client always needs.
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
    /// Folders of the game the embedder keeps files in and gives none of
    /// (`StdHost::withhold_folder`). It says nothing about the launch's own inputs, so it is
    /// neither part of [`Self::is_empty`] nor of the cache key.
    pub withheld_folders: Vec<&'static str>,
    pub game_effects: Option<crate::game_file_effects::Proofs>,
    pub production_client: bool,
    /// Also declare the four Fabric data generation and game test inputs absent.
    pub play_client: bool,
    /// `--fabric-client-game-cwd`: the reference launcher starts this production client in its
    /// game folder, so `System.getProperty("user.dir")` is `/horizon/game`. Never a host path.
    pub client_game_cwd: bool,
    pub client_version: Option<ClientVersion>,
    pub install_view: Option<InstallView>,
}

impl FabricConfig {
    /// The embedded owner checks these before selection, while it can still decline the pack.
    pub fn client_unset(&self) -> &'static [&'static str] {
        const KEYS: &[&str] = &[
            "fabric.development",
            "fabric.client.gametest",
            "fabric-api.datagen",
            "fabric-api.datagen.output-dir",
            "fabric.client.gametest.testModResourcesPath",
            "fabric.client.gametest.disableJoinAsyncStackTraces",
        ];
        if !self.production_client {
            &[]
        } else if self.play_client {
            KEYS
        } else {
            &KEYS[..2]
        }
    }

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
        self.insert("--fabric-config", name, text)
    }

    fn insert(&mut self, option: &str, name: &str, text: &str) -> Result<(), String> {
        if self.files.contains_key(name) {
            return Err(format!("duplicate {option} file {name}"));
        }
        let below = |parent: &str, path: &str| {
            path.strip_prefix(parent)
                .is_some_and(|rest| rest.starts_with('/'))
        };
        if let Some(other) = self
            .files
            .keys()
            .find(|other| below(other, name) || below(name, other))
        {
            return Err(format!(
                "{option} file {name} conflicts with the config file {other}"
            ));
        }
        self.files.insert(name.into(), text.into());
        Ok(())
    }

    pub fn has_session_files(&self) -> bool {
        !self.session_files.is_empty()
    }

    /// Unlike [`Self::add`], the name may lead through subdirectories of the config directory.
    pub fn add_session_file(&mut self, input: &str) -> Result<(), String> {
        let (name, text) = input
            .split_once('=')
            .ok_or("--fabric-session-config expects NAME=TEXT")?;
        if !StdHost::is_fabric_config_name(name) {
            return Err("--fabric-session-config requires a file name of at most 255 bytes, in parts separated by single slashes, using ASCII letters, digits, dot, dash or underscore".into());
        }
        self.insert("--fabric-session-config", name, text)?;
        self.session_files.insert(name.to_owned());
        Ok(())
    }

    /// One plain name in the game folder or in its `config`. [`Self::check_session_folders`] compares it with
    /// the install view, which may come later on the command line.
    pub fn add_session_folder(&mut self, name: &str) -> Result<(), String> {
        if !StdHost::is_session_folder_name(name) {
            return Err("--fabric-session-folder requires a plain folder name, or config/ and one, using ASCII letters, digits, dot, dash or underscore".into());
        }
        if !self.session_folders.insert(name.to_owned()) {
            return Err(format!("duplicate --fabric-session-folder {name}"));
        }
        Ok(())
    }

    /// The declaration is the install view's: without one, or with a line for the folder, the
    /// launch is refused rather than started from a guess. So is a folder this launch puts a
    /// config file at or in, since it would not start absent.
    pub fn check_session_folders(&self) -> Result<(), String> {
        for name in &self.session_folders {
            self.install_view
                .as_ref()
                .ok_or("--fabric-session-folder requires --fabric-install-view")?
                .check_absent(name)
                .map_err(|e| format!("--fabric-session-folder {name}: {e}"))?;
            if let Some(folder) = name.strip_prefix("config/")
                && let Some(file) = self.files.keys().find(|file| {
                    file.strip_prefix(folder)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            {
                return Err(format!(
                    "--fabric-session-folder {name}: this launch supplies the config file {file}"
                ));
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.session_folders.is_empty()
            && self.load_late.is_none()
            && !self.use_server_arguments
            && !self.declared_tmpdir
            && !self.undeclared
            && self.game_effects.is_none()
            && !self.production_client
            && !self.play_client
            && !self.client_game_cwd
            && self.client_version.is_none()
            && self.install_view.is_none()
    }

    /// Install once, before the first plugin. Normal snapshot and restore then
    /// give the JVM the same original files as the interpreter.
    pub fn seed(&self, host: &mut StdHost) -> Result<(), String> {
        self.check_session_folders()?;
        host.seed_fabric_files(&self.files, &self.session_files)?;
        host.declare_session_folders(&self.session_folders)?;
        for folder in &self.withheld_folders {
            host.withhold_folder(folder);
        }
        // After the launch's own files: it may list one of them, or their folder.
        if let Some(view) = &self.install_view {
            host.present_folder(&view.presented(&self.files))?;
        }
        Ok(())
    }

    /// Include isolated Mixin planning hosts before any selected jar is linked. `unknown` are
    /// the paths the launch itself holds or makes, as on the launch's own host.
    pub fn configure_plugins<'a>(
        &self,
        jars: impl Iterator<Item = &'a mut NativeJar>,
        unknown: &[String],
    ) {
        let mut folder = self
            .install_view
            .as_ref()
            .map(|view| view.presented(&self.files))
            .unwrap_or_default();
        folder.unknown = unknown.to_vec();
        NativeJar::configure_fabric_plugins(jars, self.load_late.as_deref(), &self.files, &folder);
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
            report["fabric_client_unset"] = json!(self.client_unset());
        }
        if self.client_game_cwd {
            report["fabric_client_game_cwd"] = json!(true);
        }
        if self.client_version.is_some() {
            report["fabric_client_version_input"] = json!({
                "client_sha256": ClientVersion::JAR, "entry_sha256": ClientVersion::ENTRY
            });
        }
        if let Some(view) = &self.install_view {
            report["fabric_install_view"] =
                json!({"sha256": format!("{:x}", Sha256::digest(view.bytes()))});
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
        if self.has_session_files() {
            report["fabric_session_config"] = json!({
                "files": self.session_files,
                "writes": "executed Decaf operations only",
                "persistent": false,
                "experiment": true,
                "full_play": false,
            });
            if report["verdict"] == "ran-clean" {
                report["verdict"] = json!("ran-partial");
            }
        }
        if !self.session_folders.is_empty() {
            report["fabric_session_folders"] = json!({
                "folders": self.session_folders,
                "start": "absent in fabric_install_view",
                "writes": "executed Decaf operations only",
                "persistent": false,
                "experiment": true,
                "full_play": false,
            });
            if report["verdict"] == "ran-clean" {
                report["verdict"] = json!("ran-partial");
            }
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
            if self.has_session_files() {
                manifest = json!({"session_config_v1": self.session_files, "config": manifest});
            }
            if !self.session_folders.is_empty() {
                manifest = json!({"session_folders_v1": self.session_folders, "config": manifest});
            }
            if self.production_client {
                manifest = json!({"production_client": true, "config": manifest});
            }
            if self.play_client {
                manifest = json!({"play_client": true, "config": manifest});
            }
            if self.client_game_cwd {
                manifest = json!({"client_game_cwd": true, "config": manifest});
            }
            if self.client_version.is_some() {
                manifest = json!({"client_version": ClientVersion::ENTRY, "config": manifest});
            }
            // Only that there is one. A view changes no answer: it lets the version lookup give
            // its one answer, or not. Its text changes with every log file in the game folder.
            if self.install_view.is_some() {
                manifest = json!({"install_view": true, "config": manifest});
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
            // host's Mixin-hook rule (horizon-native-java `game_mixin_hooks.rs`). A declared
            // client does not get it: its hook set stays unknown, which hooks every member.
            if self.game_effects.is_some() || (self.declared_tmpdir && !self.production_client) {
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
    fn client_version_comes_from_the_pinned_client_only() {
        let sources: Vec<(String, String)> =
            serde_json::from_str(include_str!("../facts/26.3-fabric-sources.json")).unwrap();
        assert!(
            sources
                .iter()
                .any(|(name, hash)| name == "client.jar" && hash == ClientVersion::JAR)
        );
        let fake = tempfile::NamedTempFile::new().unwrap();
        assert!(ClientVersion::read(fake.path().to_str().unwrap()).is_err());
    }

    /// Needs the real client jar, which is never committed (`DECAF_FABRIC_CLIENT_JAR`).
    #[test]
    fn the_client_jar_gives_its_structure_sets_and_no_other_bytes() {
        let Some(path) = std::env::var_os("DECAF_FABRIC_CLIENT_JAR") else {
            eprintln!("skipped: needs DECAF_FABRIC_CLIENT_JAR");
            return;
        };
        let input = ClientVersion::read(path.to_str().unwrap()).unwrap();
        assert_eq!(input.data().len(), 21);
        let total: usize = input.data().iter().map(|(_, bytes)| bytes.len()).sum();
        assert_eq!(total, 7882);
        for (name, bytes) in input.data() {
            assert!(name.starts_with(ClientVersion::READABLE), "{name}");
            assert!(input.names().lines().any(|line| line == name), "{name}");
            let set: Value = serde_json::from_slice(bytes).unwrap();
            assert!(set["placement"]["type"].is_string(), "{name}");
        }
    }

    /// Needs the real client jar, as above.
    #[test]
    fn the_client_jar_gives_the_default_language_after_its_deprecations() {
        let Some(path) = std::env::var_os("DECAF_FABRIC_CLIENT_JAR") else {
            eprintln!("skipped: needs DECAF_FABRIC_CLIENT_JAR");
            return;
        };
        let input = ClientVersion::read(path.to_str().unwrap()).unwrap();
        let language = input.language();
        assert_eq!(language.len(), 8098);
        for (key, there) in [
            ("block.minecraft.shulker_box", true),
            // Removed, renamed from and renamed to.
            ("upgrade.minecraft.netherite_upgrade", false),
            (
                "item.minecraft.dune_armor_trim_smithing_template.new",
                false,
            ),
            ("item.minecraft.dune_armor_trim_smithing_template", true),
            ("subtitles.entity.sulfur_cube.squish", true),
            // A mod's own key: its language file is not loaded in the entrypoints.
            (
                "shulkerboxtooltip.config.option.server.client_integration.prefix",
                false,
            ),
        ] {
            assert_eq!(language.has(key), Some(there), "{key}");
        }
    }

    #[test]
    fn install_view_is_bounded_and_keyed_by_presence() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().to_str().unwrap();
        let mut config = FabricConfig::default();
        let mut keys = vec![config.cache_key()];
        for text in [
            "decaf-fabric-install 1\n",
            "decaf-fabric-install 1\ndir .\n",
        ] {
            std::fs::write(path, text).unwrap();
            let view = InstallView::read(path).unwrap();
            assert_eq!(view.bytes(), text.as_bytes());
            config.install_view = Some(view);
            assert!(!config.is_empty());
            let mut report = json!({});
            config.annotate(&mut report);
            assert_eq!(
                report["fabric_install_view"]["sha256"],
                format!("{:x}", Sha256::digest(text))
            );
            keys.push(config.cache_key());
        }
        assert_ne!(keys[0], keys[1]);
        assert_eq!(keys[1], keys[2]);
        file.as_file().set_len(InstallView::LIMIT + 1).unwrap();
        assert!(InstallView::read(path).is_err());
    }

    /// The declared client working directory has its own cache key on each profile, and a report
    /// marker only when it is set.
    #[test]
    fn client_game_cwd_keys_and_marks_the_launch() {
        let config = |play_client: bool, client_game_cwd: bool| FabricConfig {
            production_client: true,
            play_client,
            client_game_cwd,
            ..Default::default()
        };
        assert!(!FabricConfig::default().client_game_cwd);
        let mut keys = BTreeSet::new();
        for play in [false, true] {
            for cwd in [false, true] {
                let config = config(play, cwd);
                assert_eq!(config.cache_key(), config.cache_key());
                keys.insert(config.cache_key().unwrap());
                let mut report = json!({});
                config.annotate(&mut report);
                let marker = report.get("fabric_client_game_cwd");
                assert_eq!(marker, cwd.then_some(&json!(true)));
            }
        }
        assert_eq!(keys.len(), 4);
        let alone = FabricConfig {
            client_game_cwd: true,
            ..Default::default()
        };
        assert!(!alone.is_empty(), "the CLI must see it on any command");
    }

    /// Declaring a client keys its launch and leaves the loader's hook set unknown.
    #[test]
    fn a_declared_client_does_not_ask_for_the_mixin_hook_set() {
        let key = |client: bool, declared_tmpdir: bool| {
            FabricConfig {
                use_server_arguments: !client,
                production_client: client,
                declared_tmpdir,
                ..Default::default()
            }
            .cache_key()
            .unwrap()
        };
        assert!(key(false, true).starts_with("game-file-effects-v2:"));
        assert!(!key(true, true).starts_with("game-file-effects-v2:"));
        assert_ne!(key(true, true), key(true, false));
    }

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
    fn session_config_is_named_counted_and_part_of_selection() {
        let mut config = FabricConfig::default();
        for bad in [
            "",
            "=empty",
            "../x=data",
            "a/../b=c",
            "a/./b=c",
            "a/b/=c",
            "a\\b=c",
            "/absolute=d",
            "a..//b=c",
            "a*=wildcard",
        ] {
            assert!(config.add_session_file(bad).is_err(), "{bad}");
        }
        assert!(config.is_empty());
        config.add_session_file("x.toml=private-text").unwrap();
        assert!(config.add_session_file("x.toml=second").is_err());
        assert!(config.add("x.toml=duplicate").is_err());
        let mut strict = FabricConfig::default();
        strict.add("x.toml=private-text").unwrap();
        assert!(strict.add_session_file("x.toml=duplicate").is_err());
        assert_ne!(strict.cache_key(), config.cache_key());
        let mut report = json!({"verdict":"ran-clean"});
        config.annotate(&mut report);
        assert_eq!(report["fabric_session_config"]["files"], json!(["x.toml"]));
        assert_eq!(report["fabric_session_config"]["full_play"], false);
        assert_eq!(report["verdict"], "ran-partial");
        assert!(!report.to_string().contains("private-text"));
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        assert_eq!(
            host.persistent_io_state().2["/horizon/game/config/x.toml"],
            b"private-text"
        );
    }

    #[test]
    fn a_session_folder_needs_an_install_view_that_shows_it_absent() {
        let config = |view: Option<&str>| {
            let mut config = FabricConfig {
                install_view: view.map(|text| InstallView(text.into())),
                ..Default::default()
            };
            config.add_session_folder("packs").unwrap();
            config
        };
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "/a",
            "a\\b",
            "a b",
            "packs",
            "config/",
            "config//a",
            "config/.",
            "config/..",
            "config/../a",
            "config/a/b",
            "config/a/",
            "./config/a",
            "config/a b",
            "Config/a",
            "mods/a",
        ] {
            assert!(config(None).add_session_folder(bad).is_err(), "{bad}");
        }
        let head = "decaf-fabric-install 1\ndir .\ndir mods\n";
        let refused = [
            None,
            Some("".to_owned()),
            Some("decaf-fabric-install 1\n".to_owned()),
            Some(head.trim_end().to_owned()),
            Some(format!("{head}opaque packs\n")),
            Some(format!("{head}dir packs\n")),
            Some(format!("{head}file {} packs\n", "0".repeat(64))),
            Some(format!("{head}link packs\n")),
        ];
        for view in refused {
            let config = config(view.as_deref());
            assert!(config.check_session_folders().is_err(), "{view:?}");
            let mut host = StdHost::default();
            assert!(config.seed(&mut host).is_err(), "{view:?}");
            assert_eq!(host.unknown_host_call_count(), 0);
        }
        let config = config(Some(&format!("{head}opaque packs2\nopaque mods/packs\n")));
        config.check_session_folders().unwrap();
        assert!(!config.is_empty());
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        assert!(!host.io_is_directory("/horizon/game/packs"));
        let mut report = json!({"verdict": "ran-clean"});
        config.annotate(&mut report);
        assert_eq!(report["verdict"], "ran-partial");
        assert_eq!(
            report["fabric_session_folders"]["folders"],
            json!(["packs"])
        );
        assert_eq!(report["fabric_session_folders"]["full_play"], false);
        let plain = FabricConfig {
            install_view: config.install_view.clone(),
            ..Default::default()
        };
        assert_ne!(config.cache_key(), plain.cache_key());
        let mut report = json!({"verdict": "ran-clean"});
        plain.annotate(&mut report);
        assert!(report.get("fabric_session_folders").is_none());
        assert_eq!(report["verdict"], "ran-clean");
    }

    /// One level below `config` is as strict: `config` must be a listed folder, and the name
    /// must have no line in it.
    #[test]
    fn a_session_folder_below_config_needs_config_listed_whole() {
        const NAME: &str = "config/voicechat";
        const HEAD: &str = "decaf-fabric-install 1\ndir .\n";
        let config = |rows: Option<&str>| {
            let mut config = FabricConfig {
                install_view: rows.map(|rows| InstallView(format!("{HEAD}{rows}").into())),
                ..Default::default()
            };
            config.add_session_folder(NAME).unwrap();
            assert!(config.add_session_folder(NAME).is_err(), "duplicate");
            config
        };
        let hash = "0".repeat(64);
        for rows in [
            None,
            // `config` is not a listed folder. The script's default list has `opaque config`.
            Some("dir mods\n".to_owned()),
            Some("opaque config\ndir mods\n".into()),
            Some(format!("file {hash} config\ndir mods\n")),
            Some("link config\n".into()),
            Some("dir Config\n".into()),
            Some("dir config/\n".into()),
            Some("dir config\r\n".into()),
            Some("dir config".into()),
            // Something has the name.
            Some("dir config\ndir config/voicechat\n".into()),
            Some("dir config\nopaque config/voicechat\n".into()),
            Some(format!("dir config\nfile {hash} config/voicechat\n")),
            Some("dir config\nopaque config/voicechat/a\n".into()),
            // The order or the spelling leaves it open.
            Some("opaque config/a\ndir config\n".into()),
            Some("dir config\ndir config\n".into()),
            Some("dir config\nopaque config\n".into()),
            Some("opaque config\ndir config\n".into()),
            Some("dir config\nopaque config//voicechat\n".into()),
            Some("dir config\nopaque config/./voicechat\n".into()),
            Some("dir config\nopaque ./config/voicechat\n".into()),
            Some("dir config\nopaque mods/../config/voicechat\n".into()),
        ] {
            let config = config(rows.as_deref());
            assert!(config.check_session_folders().is_err(), "{rows:?}");
            let mut host = StdHost::default();
            assert!(config.seed(&mut host).is_err(), "{rows:?}");
            assert_eq!(host.unknown_host_call_count(), 0);
        }

        let rows = "dir config\nopaque config/voicechat2\nopaque config/a\ndir mods\n\
                    opaque mods/voicechat\nopaque voicechat\n";
        // This launch puts a file at the name or below it.
        for file in ["voicechat={}", "voicechat/a.json={}"] {
            let mut config = config(Some(rows));
            config.add_session_file(file).unwrap();
            assert!(config.check_session_folders().is_err(), "{file}");
            assert!(config.seed(&mut StdHost::default()).is_err(), "{file}");
        }

        let mut config = config(Some(rows));
        config.add_session_file("voicechat2/a.json={}").unwrap();
        config.check_session_folders().unwrap();
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        // One for the session files, one for the folders.
        assert_eq!(host.unknown_host_call_count(), 2);
        assert!(!host.io_is_directory("/horizon/game/config/voicechat"));
        let mut report = json!({"verdict": "ran-clean"});
        config.annotate(&mut report);
        assert_eq!(report["verdict"], "ran-partial");
        assert_eq!(report["fabric_session_folders"]["folders"], json!([NAME]));

        // A name in the game folder still needs no line for `config`.
        let keyed = |name: &str| {
            let mut config = FabricConfig {
                install_view: Some(InstallView(format!("{HEAD}dir config\n").into())),
                ..Default::default()
            };
            config.add_session_folder(name).unwrap();
            config.check_session_folders().unwrap();
            config.cache_key()
        };
        assert_ne!(keyed(NAME), keyed("voicechat"));
    }

    #[test]
    fn nested_names_are_for_session_files_only() {
        let mut config = FabricConfig::default();
        config.add("flat=1").unwrap();
        config
            .add_session_file("mod/a.json={\"k\":\"a=b\"}")
            .unwrap();
        config.add_session_file("mod/b.json={}").unwrap();
        assert!(config.add("mod/c.json={}").is_err());
        let key = config.cache_key();
        for (input, session_only) in [
            ("mod/a.json=again", true),
            ("mod/a.json/x=below", true),
            ("flat/x=below", true),
            ("mod=above", false),
        ] {
            assert!(config.add_session_file(input).is_err(), "{input}");
            assert!(session_only || config.add(input).is_err(), "{input}");
        }
        assert_eq!(config.cache_key(), key, "a refused name changes nothing");
        // Similar names are neither duplicates nor parents.
        config.add_session_file("mod-a.json={}").unwrap();
        config.add_session_file("other/a.json={}").unwrap();
        assert_ne!(config.cache_key(), key);

        let keyed = |input: &str| {
            let mut config = FabricConfig::default();
            config.add_session_file(input).unwrap();
            config.cache_key().unwrap()
        };
        let keys: BTreeSet<_> = ["a.json={}", "m/a.json={}", "n/a.json={}", "m/a.json={ }"]
            .map(keyed)
            .into();
        assert_eq!(keys.len(), 4);

        let mut report = json!({"verdict": "ran-clean"});
        config.annotate(&mut report);
        assert_eq!(
            report["fabric_session_config"]["files"],
            json!(["mod-a.json", "mod/a.json", "mod/b.json", "other/a.json"])
        );
        assert_eq!(report["verdict"], "ran-partial");
        assert!(!report.to_string().contains("a=b"));
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        let bytes = host.persistent_io_state().2;
        assert_eq!(bytes.len(), 5);
        assert_eq!(bytes["/horizon/game/config/mod/a.json"], b"{\"k\":\"a=b\"}");
        assert!(host.io_is_directory("/horizon/game/config/mod"));
    }

    /// Review stack E, B2: what a supplied view shows as there is not "absent". Its `opaque`
    /// rows, and `file` rows whose contents were not given, are unknown with everything below;
    /// a file it shows with the contents given stays readable; and a name a folder listed in
    /// full does not hold is still absent.
    #[test]
    fn the_install_view_reaches_the_file_model() {
        use horizon_native_java::hotspot_api::HostSession;
        let given = "a = 1\n";
        let sha = format!("{:x}", Sha256::digest(given.as_bytes()));
        let other = format!("{:x}", Sha256::digest(b"other"));
        let rows = format!(
            "dir config\ndir config/listed\nfile {sha} config/given.toml\n\
             file {sha} config/unread.toml\nfile {other} config/differs.toml\n\
             opaque config/closed\nopaque logs\nopaque options.txt\ndir saves\n"
        );
        let config = FabricConfig {
            install_view: Some(InstallView::of_rows(&rows)),
            files: BTreeMap::from([
                ("given.toml".to_owned(), given.to_owned()),
                ("differs.toml".to_owned(), given.to_owned()),
            ]),
            ..Default::default()
        };
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert!(host.io_is_directory("/horizon/game/saves"));
        let mut session = HostSession::new(Default::default(), host, Default::default());
        let mut context = session.enter();
        for path in [
            "config/unread.toml",
            "config/differs.toml",
            "config/closed",
            "config/closed/a.toml",
            "logs/latest.log",
            "options.txt",
        ] {
            assert!(!context.file_known_absent(path), "{path}");
        }
        for path in ["config/absent.toml", "config/listed/absent.toml", "saves/a"] {
            assert!(context.file_known_absent(path), "{path}");
        }
        assert!(!context.file_held_or_unknown("/horizon/game/config/listed/absent.toml"));
        // The contents given are the file's: nothing unknown about it.
        assert!(context.file_held_or_unknown("/horizon/game/config/given.toml"));
    }

    /// A view that is not in the listing format says nothing about any path, so nothing in
    /// the game folder is answered absent.
    #[test]
    fn an_unreadable_install_view_leaves_the_game_folder_unknown() {
        let config = FabricConfig {
            install_view: Some(InstallView(b"not a view\n".to_vec())),
            ..Default::default()
        };
        let mut host = StdHost::default();
        config.seed(&mut host).unwrap();
        assert!(host.io_file_unknown("/horizon/game/anything"));
    }

    #[test]
    fn withheld_folders_are_unknown_from_the_seed_on_and_change_no_key() {
        let config = FabricConfig {
            withheld_folders: vec!["/horizon/game/saves"],
            ..FabricConfig::default()
        };
        assert!(config.is_empty() && config.cache_key().is_none());
        for (config, unknown) in [(config, true), (FabricConfig::default(), false)] {
            let mut host = StdHost::default();
            config.seed(&mut host).unwrap();
            assert_eq!(
                host.io_file_unknown("/horizon/game/saves/B5/level.dat"),
                unknown
            );
            assert!(!host.io_file_unknown("/horizon/game/config/a.toml"));
            assert_eq!(host.unknown_host_call_count(), 0);
        }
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
