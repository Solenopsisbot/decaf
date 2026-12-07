//! Train and select application archives from immutable installed classpath entries.
use crate::vm::VmConfig;
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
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

fn select(config: &VmConfig, mode: &str, root: &Path) -> io::Result<PathBuf> {
    if !matches!(mode, "aot" | "cds") {
        return Err(io::Error::other("expected aot or cds"));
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
        return Ok(cache);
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
        return Ok(cache);
    }
    if refusal.is_file() || has_indirect_classpath(&jars)? {
        if key(config, mode, &jars, &digests)? == id {
            fs::File::create(refusal)?;
        }
        return Err(refused());
    }
    let stage = tempfile::tempdir_in(root)?;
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
    Ok(cache)
}

pub(crate) fn managed_options(config: &VmConfig) -> Vec<String> {
    let Some(mode) = env::var_os("DECAF_ARCHIVE_MODE") else {
        return vec![];
    };
    let selected = env::var_os("DECAF_ARCHIVE_DIR")
        .ok_or_else(|| io::Error::other("missing DECAF_ARCHIVE_DIR"))
        .and_then(|dir| select(config, &mode.to_string_lossy(), Path::new(&dir)));
    match selected {
        Ok(path) => {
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
            vec!["-Xshare:off".into()]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
