use std::{
    fs,
    path::{Path, PathBuf},
};

/// The jars `scripts/fetch_mixin.sh` pins, by file name. Gson is any `gson-*.jar` there.
const MIXIN_JARS: [&str; 7] = [
    "asm-9.10.1.jar",
    "asm-analysis-9.10.1.jar",
    "asm-commons-9.10.1.jar",
    "asm-tree-9.10.1.jar",
    "asm-util-9.10.1.jar",
    "sponge-mixin-0.17.5+mixin.0.8.7.jar",
    "mixinextras-fabric-0.5.5.jar",
];

/// The Mixin runtime and Gson, or `None` (with a note) when they were not fetched.
pub fn mixin_libs() -> Option<Vec<PathBuf>> {
    let dir = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/libs"));
    let mut jars: Vec<PathBuf> = MIXIN_JARS.iter().map(|name| dir.join(name)).collect();
    let gson = fs::read_dir(&dir).ok().and_then(|entries| {
        entries.flatten().map(|e| e.path()).find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("gson-") && n.ends_with(".jar"))
        })
    });
    let missing = gson.is_none() || jars.iter().any(|jar| !jar.is_file());
    if missing {
        let note = format!(
            "H7 tests skipped: no Mixin runtime in {} (run scripts/fetch_mixin.sh)",
            dir.display()
        );
        assert!(std::env::var_os("DECAF_REQUIRE_MIXIN").is_none(), "{note}");
        eprintln!("{note}");
        return None;
    }
    jars.extend(gson);
    Some(jars)
}
