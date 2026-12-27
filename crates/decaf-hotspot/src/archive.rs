//! Train and select application archives from immutable installed classpath entries.
//!
//! Three modes, `DECAF_ARCHIVE_MODE`:
//!
//! - `cds` and `aot`: trained by a subprocess that loads every class of the runtime and shim
//!   jars (`CacheTrainer`), so 98% of a 112-116 MiB archive is shims no pack loads
//!   (docs/hotspot/scale.md, "Archives");
//! - `selective`: a standard JDK AppCDS static archive whose class list is what a real launch
//!   loaded (`-XX:DumpLoadedClassList`): the runtime, the libraries and the few hundred shims
//!   the pack touched, nothing else. The first launch records the list and, once its VM has
//!   shut down ([`finish`]), dumps the archive; every later launch maps it.
//!
//! Every mode shares one key and one validation path ([`select`]): an archive is used only when
//! its key (JDK build and home, VM options, and every classpath jar's path, SHA-256 and
//! mtime: the runtime jar, the shim jar and the libraries) and its own SHA-256 match; anything
//! else is rebuilt or, on any failure, the launch runs without an application archive.
use crate::vm::VmConfig;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

fn key(config: &VmConfig, mode: &str, jars: &[PathBuf], digests: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut field = |b: &[u8]| {
        hash.update((b.len() as u64).to_be_bytes());
        hash.update(b);
    };
    field(b"decaf-archive-v2");
    field(mode.as_bytes());
    field(&crate::file_digest::hash(fs::File::open(
        config.java_home.join("release"),
    )?)?);
    field(
        config
            .java_home
            .canonicalize()?
            .as_os_str()
            .as_encoded_bytes(),
    );
    field(config.class_path.as_bytes());
    for jar in jars {
        field(jar.canonicalize()?.as_os_str().as_encoded_bytes());
        field(&crate::file_digest::cached(digests, jar)?);
        let mtime = fs::metadata(jar)?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?;
        field(&mtime.as_nanos().to_be_bytes());
    }
    for opt in &config.options {
        field(opt.as_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

// Check indirect inputs on a cache miss. A hit authenticates the manifest along
// with all other bytes of the previously checked jars.
fn has_indirect_classpath(jars: &[PathBuf]) -> io::Result<bool> {
    for jar in jars {
        // A jar manifest can extend the effective classpath beyond the supplied paths.
        // Such jars need a full manifest dependency walk; leave caching off for them.
        let mut zip = zip::ZipArchive::new(fs::File::open(jar)?).map_err(io::Error::other)?;
        let manifests = zip
            .file_names_raw()
            .filter(|name| name.eq_ignore_ascii_case(b"META-INF/MANIFEST.MF"))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect::<Vec<_>>();
        for name in manifests {
            let mut manifest = zip.by_name(&name).map_err(io::Error::other)?;
            let mut contents = String::new();
            io::Read::read_to_string(&mut manifest, &mut contents)?;
            if contents.split(['\r', '\n']).any(|line| {
                line.get(..11)
                    .is_some_and(|h| h.eq_ignore_ascii_case("Class-Path:"))
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn train(config: &VmConfig, mode: &str, jars: &[PathBuf], work: &Path) -> io::Result<()> {
    let archive = work.join("cache");
    let command = || {
        let mut java = Command::new(config.java_home.join("bin/java"));
        java.args(&config.options)
            .arg("-cp")
            .arg(&config.class_path)
            .env_remove("JDK_JAVA_OPTIONS");
        java
    };
    let run = |mut cmd: Command| {
        // Keep the driver's JSON stdout clean, including HotSpot's training messages.
        let output = cmd.output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "training exited {}: {} {}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        Ok(())
    };
    let mut record = command();
    let list = work.join("classes");
    if mode == "aot" {
        record.arg(format!("-XX:AOTCacheOutput={}", archive.display()));
    } else {
        record
            .arg("-Xshare:off")
            .arg(format!("-XX:DumpLoadedClassList={}", list.display()));
    }
    record.arg("decaf.tools.CacheTrainer").args(&jars[..2]);
    run(record)?;
    if mode == "cds" {
        let mut dump = command();
        dump.arg("-Xshare:dump")
            .arg(format!("-XX:SharedClassListFile={}", list.display()))
            .arg(format!("-XX:SharedArchiveFile={}", archive.display()));
        run(dump)?;
        fs::remove_file(list)?;
    }
    if archive.metadata()?.len() == 0 {
        return Err(io::Error::other("empty archive"));
    }
    Ok(())
}

fn manifest(id: &str, archive: &Path, digests: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = id.as_bytes().to_vec();
    bytes.extend(crate::file_digest::cached(digests, archive)?);
    Ok(bytes)
}

/// Arbitrary agents, boot/module paths, extra properties and indirect flag files can change the
/// training inputs. Only the supported heap, JIT, GC and logging flags are cached, plus the one
/// property `Vm::create` itself always sets (`-Djava.awt.headless=true`; a caller cannot set
/// that property, `Vm::create` rejects it) and the three locale and time-zone pins the parity
/// board and a launcher use (`tools/hotspot_parity.py`): they change what mods compute, not
/// which classes load or link, and each is exact, so no other value is cacheable. Every option
/// is also part of the archive key.
///
/// Every flag a profile (`scripts/runtime/*.opts`) uses must be on this list, or that profile
/// silently runs without its archive; `profiles_are_cacheable` checks it.
fn cacheable(options: &[String]) -> io::Result<()> {
    const PREFIXES: [&str; 13] = [
        "-Xms",
        "-Xmx",
        "-Xmn",
        "-Xss",
        "-Xlog:",
        "-XX:+UseSerialGC",
        "-XX:+UseG1GC",
        "-XX:+UseCompactObjectHeaders",
        "-XX:ReservedCodeCacheSize=",
        "-XX:TieredStopAtLevel=",
        "-XX:MinHeapFreeRatio=",
        "-XX:MaxHeapFreeRatio=",
        "-XX:-ShrinkHeapInSteps",
    ];
    const EXACT: [&str; 4] = [
        "-Djava.awt.headless=true",
        "-Duser.language=en",
        "-Duser.country=US",
        "-Duser.timezone=UTC",
    ];
    for flag in options {
        if !EXACT.contains(&flag.as_str()) && !PREFIXES.iter().any(|p| flag.starts_with(p)) {
            return Err(io::Error::other(format!("uncacheable VM option {flag}")));
        }
    }
    Ok(())
}

/// What [`select`] decided for this launch.
enum Selected {
    /// Map this archive.
    Archive(PathBuf),
    /// No valid `selective` archive: record this launch's loaded classes ([`finish`] dumps them).
    Recording(Pending),
}

/// A `selective` archive being recorded by the running launch ([`finish`] publishes it).
struct Pending {
    java_home: PathBuf,
    class_path: String,
    options: Vec<String>,
    root: PathBuf,
    id: String,
    jars: Vec<PathBuf>,
    digests: PathBuf,
    stage: tempfile::TempDir,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn select(config: &VmConfig, mode: &str, root: &Path) -> io::Result<Selected> {
    if !matches!(mode, "aot" | "cds" | "selective") {
        return Err(io::Error::other("expected aot, cds or selective"));
    }
    cacheable(&config.options)?;
    let jars: Vec<_> = env::split_paths(&config.class_path).collect();
    if jars.len() < 2 || !jars.iter().all(|j| j.is_file()) {
        return Err(io::Error::other(
            "expected runtime jar, shim jar and explicit classpath jars",
        ));
    }
    let digests = root.join("file-digests");
    fs::create_dir_all(&digests)?;
    let id = key(config, mode, &jars, &digests)?;
    let refusal = root.join(format!("{id}.indirect-classpath"));
    let refused = || io::Error::other("jar declares an indirect manifest Class-Path");
    if refusal.is_file() {
        return Err(io::Error::other(format!("cached refusal: {}", refused())));
    }
    let dest = root.canonicalize()?.join(&id);
    let cache = dest.join("cache");
    let valid = || -> io::Result<bool> {
        Ok(fs::read(dest.join("sha256"))? == manifest(&id, &cache, &digests)?)
    };
    if valid().unwrap_or(false) {
        return Ok(Selected::Archive(cache));
    }

    // Serialize publication and repair across processes. Closing the fd releases the
    // OS lock on every error path, including a killed training process.
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(format!("{id}.lock")))?;
    lock.lock()?;
    if valid().unwrap_or(false) {
        return Ok(Selected::Archive(cache));
    }
    if refusal.is_file() || has_indirect_classpath(&jars)? {
        if key(config, mode, &jars, &digests)? == id {
            fs::File::create(refusal)?;
        }
        return Err(refused());
    }
    sweep_stale_stages(root);
    let stage = tempfile::tempdir_in(root)?;
    if mode == "selective" {
        // Nothing to train on yet: this launch is the training run. The dump waits for its
        // VM to shut down, so it never delays or changes the launch itself.
        return Ok(Selected::Recording(Pending {
            java_home: config.java_home.clone(),
            class_path: config.class_path.clone(),
            options: config.options.clone(),
            root: root.to_path_buf(),
            id,
            jars,
            digests,
            stage,
        }));
    }
    train(config, mode, &jars, stage.path())?;
    if key(config, mode, &jars, &digests)? != id {
        return Err(io::Error::other(
            "classpath changed during archive training",
        ));
    }
    fs::write(
        stage.path().join("sha256"),
        manifest(&id, &stage.path().join("cache"), &digests)?,
    )?;
    if dest.exists() {
        eprintln!("Decaf: replacing archive with invalid key or checksum");
        let invalid = tempfile::tempdir_in(root)?;
        fs::rename(&dest, invalid.path().join("old"))?;
    }
    fs::rename(stage.path(), &dest)?;
    Ok(Selected::Archive(cache))
}

/// Dump the `selective` archive the finished launch recorded the class list for, and publish it
/// under its key. Called by `Vm::destroy` once the VM is gone, so a launch's own timing never
/// includes it. Every failure only leaves the next launch to record again: the launch that
/// recorded the list already ran, correctly, without the archive.
///
/// `budget` bounds the whole dump: past it the dump process is killed and nothing is published.
pub(crate) fn finish(budget: std::time::Duration) {
    let Some(pending) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    match pending.publish(budget) {
        Ok(Some(path)) => eprintln!("Decaf: trained selective archive {}", path.display()),
        Ok(None) => {}
        Err(e) => eprintln!("Decaf: selective archive not trained: {e}"),
    }
}

/// Forget a recording whose VM never started (its staging directory goes with it).
pub(crate) fn abandon() {
    drop(PENDING.lock().unwrap_or_else(|e| e.into_inner()).take());
}

/// How old a `.tmp*` staging directory must be before a launch removes it. A recording launch
/// keeps its directory for as long as its VM lives, without holding the key's lock, so only a
/// directory nobody has touched for a day is taken to belong to a dead launch.
const STALE_STAGE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Remove staging directories an unclean shutdown left behind (a killed launch, a failed
/// `Vm::create`). Called under the key's lock; every failure is ignored, it only saves disk.
fn sweep_stale_stages(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry.file_name().to_string_lossy().starts_with(".tmp")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > STALE_STAGE);
        if stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Pending {
    /// Where the recording launch writes its class list.
    fn list(&self) -> PathBuf {
        self.stage.path().join("classes")
    }

    fn publish(self, budget: std::time::Duration) -> io::Result<Option<PathBuf>> {
        // The budget covers everything below: the lock, the dump and the publication. With none
        // left, nothing is taken or spawned.
        let began = std::time::Instant::now();
        if budget.is_zero() {
            return Err(io::Error::other("no time left to dump the archive"));
        }
        let list = self.list();
        if list.metadata().map(|m| m.len()).unwrap_or(0) == 0 {
            return Err(io::Error::other("the launch recorded no class list"));
        }
        let dest = self.root.canonicalize()?.join(&self.id);
        let cache = dest.join("cache");
        let valid = || -> io::Result<bool> {
            Ok(fs::read(dest.join("sha256"))? == manifest(&self.id, &cache, &self.digests)?)
        };
        // Another launch may have trained and published first: keep theirs.
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(format!("{}.lock", self.id)))?;
        // Another process may be training this key: wait for it, but only within the budget.
        while lock.try_lock().is_err() {
            if began.elapsed() >= budget {
                return Err(io::Error::other(
                    "the archive's lock stayed busy past the budget",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if valid().unwrap_or(false) {
            return Ok(None);
        }
        // The key covers the jars as they were when the launch began: a jar replaced while it
        // ran has other classes than the list names.
        let config = VmConfig {
            java_home: self.java_home.clone(),
            class_path: self.class_path.clone(),
            options: self.options.clone(),
        };
        if key(&config, "selective", &self.jars, &self.digests)? != self.id {
            return Err(io::Error::other(
                "classpath changed during the recording launch",
            ));
        }
        let archive = self.stage.path().join("cache");
        // The launch's own options, minus every `-Xlog`: its `file=` outputs would be truncated
        // by this process (a launch's `-Xlog:class+load:file=` log is the user's to keep).
        let log = self.stage.path().join("dump.log");
        let out = fs::File::create(&log)?;
        let mut child = Command::new(self.java_home.join("bin/java"))
            .args(self.options.iter().filter(|o| !o.starts_with("-Xlog")))
            .arg("-cp")
            .arg(&self.class_path)
            .env_remove("JDK_JAVA_OPTIONS")
            .arg("-Xshare:dump")
            .arg(format!("-XX:SharedClassListFile={}", list.display()))
            .arg(format!("-XX:SharedArchiveFile={}", archive.display()))
            .stdin(std::process::Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()?;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if began.elapsed() >= budget {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other(format!(
                    "dump did not finish within {budget:?}"
                )));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        if !status.success() {
            return Err(io::Error::other(format!(
                "dump exited {status}: {}",
                fs::read_to_string(&log).unwrap_or_default()
            )));
        }
        let _ = fs::remove_file(&log);
        if archive.metadata()?.len() == 0 {
            return Err(io::Error::other("empty archive"));
        }
        fs::remove_file(&list)?;
        fs::write(
            self.stage.path().join("sha256"),
            manifest(&self.id, &archive, &self.digests)?,
        )?;
        if dest.exists() {
            eprintln!("Decaf: replacing archive with invalid key or checksum");
            let invalid = tempfile::tempdir_in(&self.root)?;
            fs::rename(&dest, invalid.path().join("old"))?;
        }
        let stage = self.stage.keep();
        fs::rename(&stage, &dest)?;
        Ok(Some(cache))
    }
}

pub(crate) fn managed_options(config: &VmConfig) -> Vec<String> {
    let Some(mode) = env::var_os("DECAF_ARCHIVE_MODE") else {
        return vec![];
    };
    let selected = env::var_os("DECAF_ARCHIVE_DIR")
        .ok_or_else(|| io::Error::other("missing DECAF_ARCHIVE_DIR"))
        .and_then(|dir| select(config, &mode.to_string_lossy(), Path::new(&dir)));
    match selected {
        Ok(Selected::Recording(pending)) => {
            let list = pending.list();
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending);
            eprintln!(
                "Decaf: no valid selective archive; recording this launch's classes to train one at exit"
            );
            vec![
                // The JDK's own default archive stays in use: only the parent loader's
                // classes (and the JDK's) are listed, and the dump decides what is archivable.
                format!("-XX:DumpLoadedClassList={}", list.display()),
                "-Xlog:all=off:stdout".into(),
                "-Xlog:all=warning:stderr".into(),
            ]
        }
        Ok(Selected::Archive(path)) => {
            eprintln!(
                "Decaf: requesting {} archive {}",
                mode.to_string_lossy(),
                path.display()
            );
            if mode == "aot" {
                vec![
                    "-XX:AOTMode=auto".into(),
                    format!("-XX:AOTCache={}", path.display()),
                    "-Xlog:all=off:stdout".into(),
                    "-Xlog:all=warning,aot=info:stderr".into(),
                ]
            } else {
                vec![
                    "-Xshare:auto".into(),
                    format!("-XX:SharedArchiveFile={}", path.display()),
                    "-Xlog:all=off:stdout".into(),
                    "-Xlog:all=warning,aot=info:stderr".into(),
                ]
            }
        }
        Err(e) => {
            eprintln!("Decaf: proceeding without application archive: {e}");
            if mode == "selective" {
                // Only an application archive failed: keep the JDK's own (default) CDS.
                vec![]
            } else {
                vec!["-Xshare:off".into()]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Long enough for the fixture's shell-script "JDK".
    const TEST_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);

    #[test]
    fn release_flags_and_order_are_archive_inputs() {
        let home = tempfile::tempdir().unwrap();
        let mut cfg = VmConfig {
            java_home: home.path().into(),
            class_path: "a.jar:b.jar".into(),
            options: vec![],
        };
        let jars: Vec<_> = ["a.jar", "b.jar"].map(|j| home.path().join(j)).into();
        // ZIP end-of-central-directory record for an empty archive.
        let mut empty = [0; 22];
        empty[..4].copy_from_slice(b"PK\x05\x06");
        for jar in &jars {
            fs::write(jar, empty).unwrap();
        }
        fs::write(home.path().join("release"), "one").unwrap();
        let digests = home.path();
        let original = key(&cfg, "cds", &jars, digests).unwrap();
        assert_ne!(original, key(&cfg, "aot", &jars, digests).unwrap());
        let reversed = [jars[1].clone(), jars[0].clone()];
        assert_ne!(original, key(&cfg, "cds", &reversed, digests).unwrap());
        cfg.options.push("-Xss4m".into());
        assert_ne!(original, key(&cfg, "cds", &jars, digests).unwrap());
        cfg.options.clear();
        fs::write(home.path().join("release"), "two").unwrap();
        assert_ne!(original, key(&cfg, "cds", &jars, digests).unwrap());
    }

    /// A JDK home whose `java` is a script that "dumps" by writing the archive file it is told
    /// to, and two jars for a class path. Enough to run `select` and `Pending::publish`.
    fn selective_fixture() -> (tempfile::TempDir, VmConfig, PathBuf) {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("release"), "JAVA_VERSION=\"25.0.5\"").unwrap();
        fs::create_dir(home.path().join("bin")).unwrap();
        let java = home.path().join("bin/java");
        fs::write(
            &java,
            "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in -XX:SharedArchiveFile=*) echo dumped > \"${a#*=}\";; esac; done\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&java, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut empty = [0; 22];
        empty[..4].copy_from_slice(b"PK\x05\x06");
        for jar in ["rt.jar", "shims.jar"] {
            fs::write(home.path().join(jar), empty).unwrap();
        }
        let class_path = format!(
            "{}:{}",
            home.path().join("rt.jar").display(),
            home.path().join("shims.jar").display()
        );
        let root = home.path().join("archives");
        fs::create_dir(&root).unwrap();
        let config = VmConfig {
            java_home: home.path().into(),
            class_path,
            options: vec!["-Xmx512m".into()],
        };
        (home, config, root)
    }

    fn recording(config: &VmConfig, root: &Path) -> Pending {
        match select(config, "selective", root).unwrap() {
            Selected::Recording(pending) => pending,
            Selected::Archive(path) => panic!("expected a recording launch, got {path:?}"),
        }
    }

    /// The first launch records, [`Pending::publish`] trains, and the next launch maps the
    /// archive. A jar that changed (a new key), an archive whose bytes changed and a marker
    /// that names another key are all refused: the launch records again and never maps them.
    #[test]
    fn a_stale_selective_key_retrains_and_never_maps_the_old_archive() {
        let (home, config, root) = selective_fixture();
        let pending = recording(&config, &root);
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        let first = pending.publish(TEST_BUDGET).unwrap().expect("trained");
        assert_eq!(fs::read_to_string(&first).unwrap(), "dumped\n");
        let Selected::Archive(mapped) = select(&config, "selective", &root).unwrap() else {
            panic!("a valid archive was not used");
        };
        assert_eq!(mapped, first);

        // A replaced shim jar is another key: the old archive stays on disk, unused.
        let mut changed = [0; 22 + 3];
        changed[..4].copy_from_slice(b"PK\x05\x06");
        changed[22..].copy_from_slice(b"new");
        fs::write(home.path().join("shims.jar"), changed).unwrap();
        let pending = recording(&config, &root);
        assert_ne!(
            pending.id,
            first
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
        );
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        let second = pending.publish(TEST_BUDGET).unwrap().expect("retrained");
        assert_ne!(first, second);
        assert!(first.is_file(), "the old archive is left alone");

        // Its bytes changed after publication: the checksum no longer matches.
        fs::write(&second, "tampered").unwrap();
        let pending = recording(&config, &root);
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        pending
            .publish(TEST_BUDGET)
            .unwrap()
            .expect("a damaged archive is replaced");
        assert_eq!(fs::read_to_string(&second).unwrap(), "dumped\n");

        // A marker copied from the other key does not authenticate this archive.
        let marker = second.parent().unwrap().join("sha256");
        let other = first.parent().unwrap().join("sha256");
        fs::copy(other, &marker).unwrap();
        assert!(matches!(
            select(&config, "selective", &root).unwrap(),
            Selected::Recording(_)
        ));
    }

    /// The JVM options, the JDK build and the mode are in the key, so a launch with other
    /// flags or another JDK never maps this archive, and `selective` never maps a `cds` one.
    #[test]
    fn selective_key_follows_jdk_flags_and_mode() {
        let (home, mut config, root) = selective_fixture();
        let jars: Vec<_> = env::split_paths(&config.class_path).collect();
        let digests = root.join("digests");
        fs::create_dir(&digests).unwrap();
        let base = key(&config, "selective", &jars, &digests).unwrap();
        assert_ne!(base, key(&config, "cds", &jars, &digests).unwrap());
        config.options.push("-Xss512k".into());
        assert_ne!(base, key(&config, "selective", &jars, &digests).unwrap());
        config.options.pop();
        fs::write(home.path().join("release"), "JAVA_VERSION=\"25.0.6\"").unwrap();
        assert_ne!(base, key(&config, "selective", &jars, &digests).unwrap());
    }

    /// A launch that never reaches shutdown leaves no archive, and an empty class list is an
    /// error, not an empty archive.
    #[test]
    fn selective_publishes_nothing_without_a_class_list() {
        let (_home, config, root) = selective_fixture();
        let pending = recording(&config, &root);
        assert!(pending.publish(TEST_BUDGET).is_err());
        assert!(matches!(
            select(&config, "selective", &root).unwrap(),
            Selected::Recording(_)
        ));
    }

    /// The dump must not run with the launch's `-Xlog` options: a `file=` output would be
    /// truncated by it. The fixture "JDK" records the arguments it was given.
    #[test]
    fn the_dump_gets_none_of_the_launchs_xlog_options() {
        let (home, mut config, root) = selective_fixture();
        let log = home.path().join("launch.log");
        fs::write(&log, "the launch's own log").unwrap();
        config
            .options
            .push(format!("-Xlog:class+load:file={}", log.display()));
        let java = home.path().join("bin/java");
        fs::write(
            &java,
            format!(
                "#!/bin/sh\necho \"$@\" > {}\nfor a in \"$@\"; do case \"$a\" in -XX:SharedArchiveFile=*) echo dumped > \"${{a#*=}}\";; esac; done\n",
                home.path().join("args").display()
            ),
        )
        .unwrap();
        let pending = recording(&config, &root);
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        pending.publish(TEST_BUDGET).unwrap().expect("trained");
        let args = fs::read_to_string(home.path().join("args")).unwrap();
        assert!(
            args.contains("-Xmx512m") && args.contains("-Xshare:dump"),
            "{args}"
        );
        assert!(!args.contains("-Xlog"), "{args}");
        assert_eq!(fs::read_to_string(&log).unwrap(), "the launch's own log");
    }

    /// A dump that outlasts its budget is killed and publishes nothing, so shutdown never waits
    /// for it past the caller's deadline.
    #[test]
    fn a_dump_past_its_budget_is_killed_and_publishes_nothing() {
        let (home, config, root) = selective_fixture();
        fs::write(home.path().join("bin/java"), "#!/bin/sh\nsleep 30\n").unwrap();
        let pending = recording(&config, &root);
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        let began = std::time::Instant::now();
        let err = pending
            .publish(std::time::Duration::from_millis(200))
            .unwrap_err();
        assert!(err.to_string().contains("did not finish"), "{err}");
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
        assert!(matches!(
            select(&config, "selective", &root).unwrap(),
            Selected::Recording(_)
        ));
    }

    /// With no budget left, nothing is locked, spawned or published.
    #[test]
    fn a_zero_budget_spawns_nothing() {
        let (home, config, root) = selective_fixture();
        fs::write(
            home.path().join("bin/java"),
            format!("#!/bin/sh\ntouch {}\n", home.path().join("ran").display()),
        )
        .unwrap();
        let pending = recording(&config, &root);
        fs::write(pending.list(), "java/lang/Object id: 0\n").unwrap();
        let id = pending.id.clone();
        assert!(pending.publish(std::time::Duration::ZERO).is_err());
        assert!(!home.path().join("ran").exists());
        assert!(!root.join(&id).exists(), "nothing was published");
    }

    /// Staging directories of dead launches are swept (a day old), a live one's is not, and a
    /// recording whose VM never started is dropped with its directory.
    #[test]
    fn stale_staging_directories_are_swept_and_an_abandoned_recording_is_dropped() {
        let (_home, config, root) = selective_fixture();
        let old = root.join(".tmpOLD");
        let fresh = root.join(".tmpFRESH");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&fresh).unwrap();
        let day_and_a_bit =
            std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 3600);
        fs::File::open(&old)
            .unwrap()
            .set_modified(day_and_a_bit)
            .unwrap();
        let pending = recording(&config, &root);
        assert!(!old.exists(), "a stale staging directory is removed");
        assert!(
            fresh.exists(),
            "a recent one may belong to a running launch"
        );
        let stage = pending.stage.path().to_path_buf();
        *PENDING.lock().unwrap() = Some(pending);
        abandon();
        assert!(
            !stage.exists(),
            "an abandoned recording leaves no directory"
        );
        assert!(PENDING.lock().unwrap().is_none());
    }

    /// Each profile, with the property `Vm::create` adds to every launch, can be archived.
    /// Before this check, `-Djava.awt.headless=true` (added on 2026-12-03) made every archive
    /// request fall back to `-Xshare:off` unnoticed.
    #[test]
    fn profiles_are_cacheable() {
        for profile in ["lowmem", "throughput"] {
            let mut options = VmConfig::with_settings(".".into(), "", profile, "")
                .unwrap()
                .options;
            options.push("-Djava.awt.headless=true".into());
            // The parity board's locale pins keep the archive too.
            options.extend(
                [
                    "-Duser.language=en",
                    "-Duser.country=US",
                    "-Duser.timezone=UTC",
                ]
                .map(String::from),
            );
            cacheable(&options).unwrap_or_else(|e| panic!("{profile}: {e}"));
        }
        for refused in [
            "-Dsome.property=1",
            "-Djava.awt.headless=false",
            "-Duser.language=de",
            "-Duser.timezone=Europe/Berlin",
            "-javaagent:x.jar",
            "-XX:Flags=x",
        ] {
            assert!(cacheable(&[refused.to_owned()]).is_err(), "{refused}");
        }
    }
}
