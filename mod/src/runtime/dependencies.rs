//! Which jars in one mods folder depend on which, and the order to run them.
//!
//! A real Fabric or NeoForge loader puts every installed mod on one class path
//! and orders the entrypoint run by the metadata's dependency graph. The native
//! path gives each jar its own host, so a jar that calls a class from a declared
//! dependency only reaches it when the caller links that sibling jar
//! ([`crate::runtime::StdHost::link_jar`]). This module answers the graph questions the
//! game-side loader needs without reading bytes: the dependency-first run
//! order, each jar's transitive siblings to link, and the required mod ids that
//! no sibling or host-provided surface answers.

use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::NativeJar;

/// Mod ids the host itself answers, so a jar that requires one is not missing
/// a sibling jar.
///
/// The loaders and Java are always present on a real loader. `fabric-api` is
/// modelled by the host's Fabric API surface (`platform_class_present`), which
/// is why the corpus runs Fabric mods without shipping the API jar.
///
/// A mod may depend on one Fabric API module instead of the umbrella id. The
/// modules listed here are the ones whose entry points that surface answers,
/// to the same degree it answers them under `fabric-api`:
/// - `fabric-api-base`: `Event` and `EventFactory.createArrayBacked`;
/// - `fabric-lifecycle-events-v1`: the server lifecycle and tick events, which
///   the game fires (`events.rs`);
/// - `fabric-command-api-v2`: `CommandRegistrationCallback`, fired with the
///   command façade;
/// - `fabric-resource-loader-v1`: `ResourceLoader.get`; a reload listener is
///   accepted and never runs (the runtime has no resource reload);
/// - `fabric-resource-loader-v0`: `ResourceManagerHelper.get` and
///   `registerReloadListener`, answered as `client_reload.rs` answers them
///   under `fabric-api` (JDK-exact messages; a listener is accepted and never
///   runs). Fabric API 26.3 still ships this module, deprecated
///   (`fabric-api:module-lifecycle: deprecated`), and it `depends` on
///   `fabric-resource-loader-v1`, which the host also provides. Its other
///   classes (`IdentifiableResourceReloadListener`, the `Simple*ReloadListener`
///   interfaces, `ResourcePackActivationType`, `ResourceReloadListenerKeys`,
///   `ModResourcePack`) are interfaces, constants or enum values with no host
///   behaviour to answer; a call on a pack or helper the host does not
///   model is counted, not answered.
///
/// Any other module id still has to be a jar: listing it would claim a
/// surface the host does not model.
pub const HOST_PROVIDED_MODS: &[&str] = &[
    "minecraft",
    "java",
    "fabricloader",
    "fabric-api",
    "fabric-api-base",
    "fabric-lifecycle-events-v1",
    "fabric-command-api-v2",
    "fabric-resource-loader-v1",
    "fabric-resource-loader-v0",
    "neoforge",
    "forge",
];

/// The graph answers for one folder of jars, indexed like the input slice.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LoadPlan {
    /// Every jar's index, dependencies before their dependents. A dependency
    /// cycle keeps the input order for the jars it closes over.
    pub order: Vec<usize>,
    /// For each jar, the required mod ids that no sibling and no host-provided
    /// surface answers. A jar with a row here cannot load.
    pub missing: BTreeMap<usize, Vec<String>>,
    /// For each jar, the sibling indices to link, dependencies first. This is
    /// the transitive closure, because a dependency's own dependencies are on
    /// the class path of a real loader too.
    pub links: Vec<Vec<usize>>,
    /// Fabric's resolver refuses a set with an occupied id or alias key. The
    /// caller must refuse the run rather than silently choosing first-wins.
    pub resolution_errors: Vec<String>,
}

impl LoadPlan {
    /// The siblings jar `index` links, in class-path order (deepest dependency
    /// first).
    pub fn links_for(&self, index: usize) -> &[usize] {
        self.links.get(index).map_or(&[], Vec::as_slice)
    }
}

/// One jar's mod ids, lowercased because loader mod ids are compared without
/// case.
///
/// The jar's own Fabric and NeoForge ids, then the mods its bundled jars make
/// resolvable, by each loader's own rule: [`fabric_provided`] (a mod answers
/// for its `provides` aliases too, and the jars its `jars` list names are mods,
/// recursively) and [`neoforge_provided`] (the jars its JarJar metadata names
/// are mod files, recursively). `libjf` ships `libjf-base` the Fabric way, and
/// `libjf-base` provides `libjf_base`, the spelling `respackopts`' NeoForge
/// `[[dependencies]]` use; `respackopts` bundles its `muscript` the NeoForge
/// way.
///
/// One departure: an id the host answers ([`HOST_PROVIDED_MODS`]) is not
/// counted when only a bundled jar or a `provides` alias names it. `libjf-base` bundles `fabric-lifecycle-events-v1`; a real
/// loader lets that copy satisfy `spark`'s dependency, but here the host's
/// model answers it, and counting the copy would only link `libjf` into
/// `spark`'s class path and order it first. Whether the id resolves is the
/// same either way.
fn mod_ids(jar: &NativeJar) -> Vec<String> {
    let mut bundled = Vec::new();
    let entry = |name: &str| jar.resource_bytes.get(name).map(|bytes| bytes.to_vec());
    let mut budget = MAX_NESTED_MODS;
    fabric_provided(&entry, 0, &mut budget, &mut bundled);
    let mut budget = MAX_NESTED_MODS;
    neoforge_provided(&entry, 0, &mut budget, &mut bundled);
    let mut ids: Vec<String> = [jar.fabric_id.as_deref(), jar.neoforge_id.as_deref()]
        .into_iter()
        .flatten()
        .map(str::to_owned)
        .chain(bundled.into_iter().filter(|id| !is_host_provided(id)))
        .collect();
    ids = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// How deep Jar-in-Jar is followed. Both loaders recurse without a depth
/// bound; a real bundle is two levels deep (`libjf` → `libjf-base` → a Fabric
/// API module).
const MAX_NESTING: usize = 8;
/// How many nested jars one top-level jar may contribute ids from, per loader.
const MAX_NESTED_MODS: usize = 256;
/// The largest entry read from a nested jar (the top level reads the outer
/// jar's own bounded resource bytes).
const MAX_NESTED_ENTRY_BYTES: u64 = 16 << 20;

/// Answers one entry of a jar by its exact name.
type Entries<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;

/// The ids one jar's `fabric.mod.json` makes resolvable, appended to `ids`,
/// as Fabric Loader 0.19.5 does it:
///
/// - `ModResolver.selectMod` puts the candidate in the selected-mods map
///   under `getId()` and under every id of `getProvides()` (the metadata's
///   `provides`), so a dependency on any of them is satisfied by it.
/// - `ModDiscoverer$ModScanTask` reads `getJars()` (the metadata's `jars`)
///   and, for each `file`, looks the entry up by that exact name
///   (`ZipFile.getEntry`); `isValidNestedJarEntry` keeps it when it exists,
///   is not a directory and its name ends with `.jar`. Each kept jar is
///   scanned the same way (`computeNestedMods`), so its own `jars` are mods
///   too. A jar in `META-INF/jars/` that the list does not name is not a mod,
///   and an entry without a `fabric.mod.json` contributes nothing.
///
/// At `depth` 0 the jar is the top-level one, whose id is already counted.
fn fabric_provided(entry: &Entries<'_>, depth: usize, budget: &mut usize, ids: &mut Vec<String>) {
    let Some(metadata) = entry("fabric.mod.json")
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return;
    };
    if depth > 0
        && let Some(id) = metadata.get("id").and_then(serde_json::Value::as_str)
    {
        ids.push(id.to_owned());
    }
    if let Some(provides) = metadata
        .get("provides")
        .and_then(serde_json::Value::as_array)
    {
        ids.extend(
            provides
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned),
        );
    }
    let files = metadata
        .get("jars")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|jar| jar.get("file").and_then(serde_json::Value::as_str))
        .filter(|file| file.ends_with(".jar"));
    for file in files {
        nested(entry, file, depth, budget, &mut |nested, budget| {
            fabric_provided(nested, depth + 1, budget, ids)
        });
    }
}

/// The ids one jar's NeoForge metadata makes resolvable, appended to `ids`,
/// as FancyModLoader 12.0.12 with JarJarSelector 0.5.3 does it:
///
/// - `JarSelector.detect` reads `META-INF/jarjar/metadata.json`
///   (`Constants.CONTAINED_JARS_METADATA_PATH`) from each mod file and
///   `recursivelyDetectContainedJars` follows every `jars[].path` into the
///   jar it names, reading that jar's own metadata the same way.
/// - `JarInJarDependencyLocator.scanMods` adds each selected jar to the
///   discovery pipeline as a mod file, so every `[[mods]]` `modId` of its
///   `META-INF/neoforge.mods.toml` is a mod.
///
/// JarJar's version selection (`JarSelector.select` keeps one
/// version per `group:artifact` and fails the launch on disjoint ranges) is
/// mirrored by the nested-jar loader. Every named jar answers for its ids
/// here. A named path that is missing
/// fails a NeoForge launch (`Mod file {} declares Jar-in-Jar {} but does not
/// contain it`) and is skipped here.
fn neoforge_provided(entry: &Entries<'_>, depth: usize, budget: &mut usize, ids: &mut Vec<String>) {
    if depth > 0 {
        let toml = entry("META-INF/neoforge.mods.toml").or_else(|| entry("META-INF/mods.toml"));
        if let Some(text) = toml.and_then(|bytes| String::from_utf8(bytes).ok()) {
            ids.extend(neoforge_mod_ids(&text));
        }
    }
    let Some(metadata) = entry("META-INF/jarjar/metadata.json")
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return;
    };
    let paths = metadata
        .get("jars")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|jar| jar.get("path").and_then(serde_json::Value::as_str));
    for path in paths {
        nested(entry, path, depth, budget, &mut |nested, budget| {
            neoforge_provided(nested, depth + 1, budget, ids)
        });
    }
}

/// Open the nested jar `name` of the jar `entry` reads and hand its entries
/// to `scan`, within [`MAX_NESTING`] and the caller's jar budget.
fn nested(
    entry: &Entries<'_>,
    name: &str,
    depth: usize,
    budget: &mut usize,
    scan: &mut dyn FnMut(&Entries<'_>, &mut usize),
) {
    if depth >= MAX_NESTING || *budget == 0 {
        return;
    }
    let Some(bytes) = entry(name) else {
        return;
    };
    *budget -= 1;
    let Ok(zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else {
        return;
    };
    let zip = std::cell::RefCell::new(zip);
    scan(&|name| read_entry(&mut zip.borrow_mut(), name), budget);
}

/// One file entry of a nested jar, when it exists, is a file and fits
/// [`MAX_NESTED_ENTRY_BYTES`].
fn read_entry(zip: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> Option<Vec<u8>> {
    let mut file = zip.by_name(name).ok()?;
    if file.is_dir() || file.size() > MAX_NESTED_ENTRY_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
    Some(bytes)
}

/// Every `modId` of a `[[mods]]` record in a NeoForge (or Forge) mods TOML. A
/// block header ends the record before it, so a `[[dependencies.x]]` block's
/// `modId` (a requirement, not a mod) is never read as one.
fn neoforge_mod_ids(text: &str) -> Vec<String> {
    let mut in_mods = false;
    let mut ids = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_mods = line == "[[mods]]";
            continue;
        }
        if !in_mods {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "modId"
        {
            ids.push(value.trim().trim_matches('"').trim_matches('\'').to_owned());
        }
    }
    ids
}

/// Whether the host answers `id` itself ([`HOST_PROVIDED_MODS`]).
fn is_host_provided(id: &str) -> bool {
    HOST_PROVIDED_MODS
        .iter()
        .any(|host| host.eq_ignore_ascii_case(id))
}

/// Build the run order, link closure and missing-dependency rows for `jars`.
pub fn plan(jars: &[(&str, &NativeJar)]) -> LoadPlan {
    let mut candidates: BTreeMap<String, Vec<(usize, bool, Option<String>, bool)>> =
        BTreeMap::new();
    let mut resolution_errors = Vec::new();
    for (index, (_, jar)) in jars.iter().enumerate() {
        // Fabric inserts the root id and each provides alias into one map in
        // sequence. This means duplicates within one metadata document are
        // refusals too (including a repeated alias and an alias equal to id).
        let mut own_keys = BTreeSet::new();
        for id in [jar.fabric_id.as_deref(), jar.neoforge_id.as_deref()]
            .into_iter()
            .flatten()
            .chain(jar.fabric_provides.iter().map(String::as_str))
        {
            let key = id.to_ascii_lowercase();
            if !own_keys.insert(key.clone()) {
                resolution_errors.push(format!("duplicate mod {id}"));
            }
        }
        for id in [jar.fabric_id.as_deref(), jar.neoforge_id.as_deref()]
            .into_iter()
            .flatten()
        {
            candidates
                .entry(id.to_ascii_lowercase())
                .or_default()
                .push((
                    index,
                    true,
                    jar.fabric_version.clone().or(jar.neoforge_version.clone()),
                    false,
                ));
        }
        for id in &jar.fabric_provides {
            candidates
                .entry(id.to_ascii_lowercase())
                .or_default()
                .push((
                    index,
                    true,
                    jar.fabric_version.clone().or(jar.neoforge_version.clone()),
                    true,
                ));
        }
        for id in mod_ids(jar) {
            candidates
                .entry(id)
                .or_default()
                .push((index, false, None, false));
        }
    }
    let mut provided = BTreeMap::new();
    for (id, mut rows) in candidates {
        rows.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| crate::runtime::nested_jars::version_cmp(b.2.as_deref(), a.2.as_deref()))
                .then_with(|| a.0.cmp(&b.0))
        });
        let distinct: BTreeSet<_> = rows.iter().map(|row| row.0).collect();
        let duplicate_key = distinct.len() > 1;
        if duplicate_key {
            // `ModResolver.selectMod` reports this as a duplicate id/alias
            // instead of letting version ordering choose a provider.
            resolution_errors.push(format!("duplicate mod {id}"));
        }
        if !duplicate_key && let Some((index, _, _, _)) = rows.first() {
            provided.insert(id, *index);
        }
    }

    let mut missing = BTreeMap::new();
    let mut dependencies: Vec<Vec<usize>> = vec![Vec::new(); jars.len()];
    for (index, (_, jar)) in jars.iter().enumerate() {
        let mut missing_here = Vec::new();
        for required in &jar.required_mods {
            let key = required.to_ascii_lowercase();
            match provided.get(&key) {
                Some(&provider) if provider != index => {
                    if !dependencies[index].contains(&provider) {
                        dependencies[index].push(provider);
                    }
                }
                Some(_) => {}
                None if is_host_provided(required) => {}
                None => missing_here.push(required.clone()),
            }
        }
        if !missing_here.is_empty() {
            missing_here.sort();
            missing_here.dedup();
            missing.insert(index, missing_here);
        }
    }

    let mut order = Vec::with_capacity(jars.len());
    let mut visited = vec![false; jars.len()];
    let mut visiting = vec![false; jars.len()];
    for index in 0..jars.len() {
        visit(
            index,
            &dependencies,
            &mut visited,
            &mut visiting,
            &mut order,
        );
    }

    let mut links = vec![Vec::new(); jars.len()];
    for index in 0..jars.len() {
        let mut closure = Vec::new();
        let mut seen = BTreeSet::new();
        for &dependency in &dependencies[index] {
            collect_links(
                index,
                dependency,
                &dependencies,
                &mut seen,
                &mut closure,
                &mut vec![false; jars.len()],
            );
        }
        closure.retain(|&linked| linked != index);
        links[index] = closure;
    }

    LoadPlan {
        order,
        missing,
        links,
        resolution_errors,
    }
}

/// Why Fabric Loader's `ModResolver.resolve` would refuse the mods `jars` name,
/// or `None` when the set resolves as far as this module can prove.
///
/// This is the single-jar probe's resolve stage, and it is the same rule
/// HotSpot's `loader::fabric::prepare_staged` applies (`resolve` stage, reason
/// `"<mod id> requires <missing ids>"`). Real Fabric throws
/// `ModResolutionException` ("Some of your mods are incompatible with the game
/// or each other!") from `FabricLoaderImpl.load`, before any entrypoint is
/// registered, so a mod whose `depends` nothing answers never runs.
///
/// Fabric Loader 0.20.1 semantics, as far as they are modelled:
///
/// - **Missing ids.** A `depends` id that no selected jar, `provides` alias,
///   nested jar or host-provided id ([`HOST_PROVIDED_MODS`]) answers refuses.
///   Only Fabric metadata counts: a NeoForge jar's requirements are the
///   NeoForge loader's, and a universal jar's NeoForge-only ids are ignored.
/// - **Environment.** `environment: client` mods are dropped on a dedicated
///   server (`ModEnvironment.matches`, `envDisabledMods`) *before*
///   resolution. They neither need their dependencies there nor answer
///   anybody else's; `environment` is `"SERVER"` or `"CLIENT"`.
/// - **Versions.** A `depends` range the answerer's version misses refuses,
///   and a `breaks` range it matches refuses. The answerer is a selected jar,
///   a jar it bundles, or a host-provided id at the version the host answers
///   for it (`fabric_mods::host_provided_version`). An answerer with no known
///   version (`neoforge`, a jar without one) refuses any range that
///   constrains anything.
/// - **Unparseable ranges.** A range in `depends`, `breaks`, `recommends`,
///   `suggests` or `conflicts` that the predicate parser
///   (`nested_jars::fabric_range_matches_value`, checked row by row against
///   Fabric Loader's `VersionPredicateParser`) cannot evaluate refuses with
///   `"<mod> declares a version range Decaf cannot evaluate: <dep> <range>"`.
///   Fabric rejects an invalid predicate when it reads the metadata; where the
///   parser is only incomplete, resolving anyway would be a guess.
/// - **`recommends`, `suggests`, `conflicts`** never refuse: Fabric only logs
///   them.
pub fn fabric_refusal(
    jars: &[(&str, &NativeJar)],
    environment: &str,
    game_version: Option<&str>,
) -> Option<String> {
    let server = environment.eq_ignore_ascii_case("SERVER");
    let active: Vec<(&str, &NativeJar)> = jars
        .iter()
        .copied()
        .filter(|(_, jar)| !(server && jar.client_side_only))
        .collect();
    let graph = plan(&active);
    for (index, (_, jar)) in active.iter().enumerate() {
        if jar.fabric_id.is_none() {
            continue;
        }
        let declared = fabric_relation(jar, "depends");
        let missing: Vec<&String> = graph
            .missing
            .get(&index)
            .into_iter()
            .flatten()
            .filter(|id| declared.iter().any(|(declared, _)| declared == *id))
            .collect();
        if !missing.is_empty() {
            return Some(format!(
                "{} requires {}",
                jar.fabric_id.as_deref().unwrap_or("jar"),
                missing
                    .iter()
                    .map(|id| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    // A range Decaf cannot evaluate is a refusal, never a pass: Fabric rejects
    // an invalid predicate when it reads the metadata, and where Decaf's parser
    // is merely incomplete, resolving anyway would be a guess. Every relation
    // is parsed by Fabric, so every one is checked here.
    for (_, jar) in &active {
        let Some(own) = jar.fabric_id.as_deref() else {
            continue;
        };
        for kind in ["depends", "breaks", "recommends", "suggests", "conflicts"] {
            for (id, range) in fabric_relation(jar, kind) {
                if crate::runtime::nested_jars::fabric_range_matches_value(&range, Some("0.0.0")).is_none() {
                    return Some(format!(
                        "{own} declares a version range Decaf cannot evaluate: {id} {}",
                        range_text(&range)
                    ));
                }
            }
        }
    }
    for (index, (_, jar)) in active.iter().enumerate() {
        let Some(own) = jar.fabric_id.as_deref() else {
            continue;
        };
        for (kind, refuses_when) in [("depends", false), ("breaks", true)] {
            for (id, range) in fabric_relation(jar, kind) {
                let key = id.to_ascii_lowercase();
                // Who answers `id`, and at what version: a selected jar first,
                // then a jar it bundles, then the host's own mod
                // (`fabric_mods::host_provided_version`, the version the host
                // gives when a mod asks). `None`: nothing answers it, so a
                // `depends` was already refused above and a `breaks` has
                // nothing to break.
                let provider = active.iter().enumerate().find(|(other, (_, candidate))| {
                    *other != index
                        && candidate.fabric_id.as_deref().is_some_and(|fabric_id| {
                            fabric_id.eq_ignore_ascii_case(&key)
                                || candidate
                                    .fabric_provides
                                    .iter()
                                    .any(|alias| alias.eq_ignore_ascii_case(&key))
                        })
                });
                let (answerer, version): (String, Option<String>) =
                    if let Some((_, (_, p))) = provider {
                        (
                            p.fabric_id.clone().unwrap_or_else(|| id.clone()),
                            p.fabric_version.clone(),
                        )
                    } else if let Some(nested) = active.iter().find_map(|(_, candidate)| {
                        crate::runtime::nested_jars::nested_provider_version(candidate, &key)
                    }) {
                        (id.clone(), nested)
                    } else if is_host_provided(&id) {
                        (
                            id.clone(),
                            crate::runtime::fabric_mods::host_provided_version(&key, game_version),
                        )
                    } else {
                        continue;
                    };
                let verb = if refuses_when { "breaks" } else { "requires" };
                let Some(version) = version.filter(|version| !version.is_empty()) else {
                    // No version is known for the answerer, so a range that
                    // constrains anything cannot be decided: refuse.
                    if crate::runtime::nested_jars::fabric_range_is_unconstrained(&range) {
                        continue;
                    }
                    return Some(format!(
                        "{own} {verb} {id} {} but Decaf has no version for {answerer}",
                        range_text(&range)
                    ));
                };
                let matches =
                    crate::runtime::nested_jars::fabric_range_matches_value(&range, Some(&version));
                if matches == Some(refuses_when) {
                    return Some(format!(
                        "{own} {verb} {id} {} but {answerer} is {version}",
                        range_text(&range)
                    ));
                }
            }
        }
    }
    None
}

/// The `(id, range)` pairs of one relation (`depends`, `breaks`) in a jar's
/// `fabric.mod.json`.
fn fabric_relation(jar: &NativeJar, kind: &str) -> Vec<(String, serde_json::Value)> {
    jar.resource_bytes
        .get("fabric.mod.json")
        .and_then(|bytes| {
            // `parse_metadata` tolerates raw control characters in strings (as
            // Fabric's reader does), so a `depends` that parsed there must
            // parse here too (entity_model_features' description has one).
            serde_json::from_str::<serde_json::Value>(&crate::runtime::lenient_json_text(
                &String::from_utf8_lossy(bytes),
            ))
            .ok()
        })
        .and_then(|document| {
            document
                .get(kind)
                .and_then(serde_json::Value::as_object)
                .cloned()
        })
        .map(|entries| entries.into_iter().collect())
        .unwrap_or_default()
}

/// A range for a refusal message.
fn range_text(range: &serde_json::Value) -> String {
    match range {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Depth-first post-order: a jar joins the run order after every dependency it
/// can reach. A back edge is a cycle and is skipped, so the walk terminates.
fn visit(
    index: usize,
    dependencies: &[Vec<usize>],
    visited: &mut [bool],
    visiting: &mut [bool],
    order: &mut Vec<usize>,
) {
    if visited[index] || visiting[index] {
        return;
    }
    visiting[index] = true;
    for &dependency in &dependencies[index] {
        visit(dependency, dependencies, visited, visiting, order);
    }
    visiting[index] = false;
    visited[index] = true;
    order.push(index);
}

/// The dependencies of one jar, deepest first, without duplicates or a cycle.
fn collect_links(
    root: usize,
    index: usize,
    dependencies: &[Vec<usize>],
    seen: &mut BTreeSet<usize>,
    closure: &mut Vec<usize>,
    visiting: &mut [bool],
) {
    if index == root || visiting[index] || !seen.insert(index) {
        return;
    }
    visiting[index] = true;
    for &dependency in &dependencies[index] {
        collect_links(root, dependency, dependencies, seen, closure, visiting);
    }
    visiting[index] = false;
    closure.push(index);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar(id: &str, requires: &[&str]) -> NativeJar {
        NativeJar {
            fabric_id: Some(id.to_owned()),
            required_mods: requires.iter().map(|id| (*id).to_owned()).collect(),
            ..NativeJar::default()
        }
    }

    #[test]
    fn a_dependency_runs_before_its_dependent_and_is_linked() {
        let a = jar("a", &["b"]);
        let b = jar("b", &[]);
        let jars = [("a.jar", &a), ("b.jar", &b)];
        let plan = plan(&jars);
        assert_eq!(plan.order, [1, 0]);
        assert_eq!(plan.links_for(0), [1]);
        assert!(plan.links_for(1).is_empty());
        assert!(plan.missing.is_empty());
    }

    #[test]
    fn duplicate_roots_are_resolution_errors() {
        let old = NativeJar {
            fabric_id: Some("dep".into()),
            fabric_version: Some("1.0".into()),
            ..NativeJar::default()
        };
        let new = NativeJar {
            fabric_id: Some("dep".into()),
            fabric_version: Some("2.0".into()),
            ..NativeJar::default()
        };
        let consumer = jar("consumer", &["dep"]);
        let plan = plan(&[
            ("old.jar", &old),
            ("new.jar", &new),
            ("consumer.jar", &consumer),
        ]);
        assert_eq!(plan.resolution_errors, ["duplicate mod dep"]);
    }

    #[test]
    fn a_transitive_dependency_is_linked_deepest_first() {
        let a = jar("a", &["b"]);
        let b = jar("b", &["c"]);
        let c = jar("c", &[]);
        let jars = [("a.jar", &a), ("b.jar", &b), ("c.jar", &c)];
        let plan = plan(&jars);
        assert_eq!(plan.order, [2, 1, 0]);
        assert_eq!(plan.links_for(0), [2, 1]);
        assert_eq!(plan.links_for(1), [2]);
    }

    #[test]
    fn a_missing_required_mod_is_named_and_the_hosts_own_are_not() {
        let a = jar("a", &["fabric-api", "minecraft", "collective", "cupboard"]);
        let b = jar("b", &[]);
        let jars = [("a.jar", &a), ("b.jar", &b)];
        let plan = plan(&jars);
        assert_eq!(
            plan.missing.get(&0).unwrap(),
            &["collective".to_owned(), "cupboard".to_owned()]
        );
        assert!(plan.links_for(0).is_empty());
    }

    /// spark's and libjf's declared requirements (their `fabric.mod.json`):
    /// the modelled Fabric API modules are the host's, an unmodelled one is not.
    #[test]
    fn modelled_fabric_api_modules_are_the_hosts_and_others_are_missing() {
        let spark = jar(
            "spark",
            &[
                "fabricloader",
                "minecraft",
                "fabric-api-base",
                "fabric-command-api-v2",
                "fabric-lifecycle-events-v1",
            ],
        );
        let libjf = jar(
            "libjf",
            &[
                "fabricloader",
                "minecraft",
                "fabric-resource-loader-v1",
                "fabric-lifecycle-events-v1",
                "fabric-command-api-v2",
            ],
        );
        let rendering = jar("hud", &["fabric-rendering-v1"]);
        let jars = [
            ("spark.jar", &spark),
            ("libjf.jar", &libjf),
            ("hud.jar", &rendering),
        ];
        let plan = plan(&jars);
        assert_eq!(plan.missing.get(&0), None);
        assert_eq!(plan.missing.get(&1), None);
        assert_eq!(
            plan.missing.get(&2).unwrap(),
            &["fabric-rendering-v1".to_owned()]
        );
    }

    /// Fabric API 26.3 still ships `fabric-resource-loader-v0` (deprecated,
    /// depends on v1): a jar requiring it is not missing a sibling jar
    /// (issue #727; midnightlib is the corpus case).
    #[test]
    fn fabric_resource_loader_v0_is_the_hosts() {
        let midnightlib = jar(
            "midnightlib",
            &["fabricloader", "fabric-resource-loader-v0"],
        );
        let jars = [("midnightlib.jar", &midnightlib)];
        let plan = plan(&jars);
        assert!(plan.missing.is_empty(), "missing: {:?}", plan.missing);
    }

    #[test]
    fn a_cycle_terminates_and_keeps_every_jar() {
        let a = jar("a", &["b"]);
        let b = jar("b", &["a"]);
        let jars = [("a.jar", &a), ("b.jar", &b)];
        let plan = plan(&jars);
        assert_eq!(plan.order.len(), 2);
        assert_eq!(plan.order, [1, 0]);
        assert_eq!(plan.links_for(0), [1]);
    }

    /// A zip holding `entries`, as a jar on disk would.
    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn fabric_jar(metadata: &str, nested: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut entries: Vec<(&str, &[u8])> = vec![("fabric.mod.json", metadata.as_bytes())];
        entries.extend(nested.iter().map(|(name, bytes)| (*name, bytes.as_slice())));
        zip_of(&entries)
    }

    /// `libjf`'s layout, with the rules Fabric Loader 0.19.5's bytecode reads
    /// (`ModResolver.selectMod`, `ModDiscoverer$ModScanTask`): a listed
    /// nested jar answers for its id and its `provides`, its own listed jars
    /// do too, and a jar the `jars` list does not name, or names without the
    /// `.jar` suffix, is not a mod.
    #[test]
    fn nested_jars_provide_their_ids_and_aliases_as_fabric_loader_selects_them() {
        let module = fabric_jar(
            r#"{"schemaVersion":1,"id":"api-module","version":"1","provides":["api_module_alias"]}"#,
            &[],
        );
        let base = fabric_jar(
            r#"{"schemaVersion":1,"id":"lib-base","version":"1","provides":["lib_base"],
                "jars":[{"file":"META-INF/jars/api-module.jar"}]}"#,
            &[("META-INF/jars/api-module.jar", module)],
        );
        let elsewhere = fabric_jar(
            r#"{"schemaVersion":1,"id":"lib-elsewhere","version":"1"}"#,
            &[],
        );
        let unlisted = fabric_jar(
            r#"{"schemaVersion":1,"id":"lib-unlisted","version":"1"}"#,
            &[],
        );
        let zipped = fabric_jar(
            r#"{"schemaVersion":1,"id":"lib-zipped","version":"1"}"#,
            &[],
        );
        let no_metadata = zip_of(&[("README", b"not a mod")]);
        let outer = NativeJar::from_bytes(&fabric_jar(
            r#"{"schemaVersion":1,"id":"lib","version":"1","jars":[
                {"file":"META-INF/jars/lib-base.jar"},
                {"file":"libs/lib-elsewhere.jar"},
                {"file":"META-INF/jars/lib-zipped.zip"},
                {"file":"META-INF/jars/plain.jar"},
                {"file":"META-INF/jars/absent.jar"}]}"#,
            &[
                ("META-INF/jars/lib-base.jar", base),
                ("libs/lib-elsewhere.jar", elsewhere),
                ("META-INF/jars/lib-unlisted.jar", unlisted),
                ("META-INF/jars/lib-zipped.zip", zipped),
                ("META-INF/jars/plain.jar", no_metadata),
            ],
        ))
        .unwrap();
        let dependent = jar(
            "dependent",
            &[
                "lib",
                "lib-base",
                "lib_base",
                "api-module",
                "api_module_alias",
                "lib-elsewhere",
                "lib-unlisted",
                "lib-zipped",
            ],
        );
        let jars = [("dependent.jar", &dependent), ("lib.jar", &outer)];
        let plan = plan(&jars);
        assert_eq!(
            plan.missing.get(&0).unwrap(),
            &["lib-unlisted".to_owned(), "lib-zipped".to_owned()]
        );
        assert_eq!(plan.links_for(0), [1]);
        assert_eq!(plan.order, [1, 0]);
    }

    /// A NeoForge layout, with the rules FancyModLoader 12.0.12 and
    /// JarJarSelector 0.5.3 read (`JarSelector.recursivelyDetectContainedJars`,
    /// `JarInJarDependencyLocator.scanMods`): every jar
    /// `META-INF/jarjar/metadata.json` names is a mod file whose `[[mods]]`
    /// are mods, its own JarJar jars too; a jar in `META-INF/jars/` the
    /// metadata does not name is not, and a dependency's `modId` is not a mod.
    #[test]
    fn jarjar_jars_provide_their_mod_ids_as_neoforge_selects_them() {
        let toml = |mods: &[&str], extra: &str| {
            let mut text = String::from("modLoader = \"javafml\"\n");
            for id in mods {
                text += &format!("[[mods]]\nmodId = \"{id}\"\nversion = \"1\"\n");
            }
            text + extra
        };
        let jarjar = |paths: &[&str]| {
            let jars = paths
                .iter()
                .map(|path| {
                    format!(r#"{{"identifier":{{"group":"g","artifact":"a"}},"path":"{path}"}}"#)
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(r#"{{"jars":[{jars}]}}"#)
        };
        let deep = zip_of(&[(
            "META-INF/neoforge.mods.toml",
            toml(&["deep_nf"], "").as_bytes(),
        )]);
        let inner_toml = toml(
            &["inner_a", "inner_b"],
            "[[dependencies.inner_a]]\nmodId = \"dep_x\"\ntype = \"required\"\n",
        );
        let inner_jarjar = jarjar(&["META-INF/jars/deep.jar"]);
        let inner = zip_of(&[
            ("META-INF/neoforge.mods.toml", inner_toml.as_bytes()),
            ("META-INF/jarjar/metadata.json", inner_jarjar.as_bytes()),
            ("META-INF/jars/deep.jar", &deep),
        ]);
        let unlisted = zip_of(&[(
            "META-INF/neoforge.mods.toml",
            toml(&["unlisted_nf"], "").as_bytes(),
        )]);
        let outer_toml = toml(&["outer"], "");
        let outer_jarjar = jarjar(&["META-INF/jars/inner.jar", "META-INF/jars/absent.jar"]);
        let outer = NativeJar::from_bytes(&zip_of(&[
            ("META-INF/neoforge.mods.toml", outer_toml.as_bytes()),
            ("META-INF/jarjar/metadata.json", outer_jarjar.as_bytes()),
            ("META-INF/jars/inner.jar", &inner),
            ("META-INF/jars/unlisted.jar", &unlisted),
        ]))
        .unwrap();
        let dependent = jar(
            "dependent",
            &[
                "outer",
                "inner_a",
                "inner_b",
                "deep_nf",
                "unlisted_nf",
                "dep_x",
            ],
        );
        let jars = [("dependent.jar", &dependent), ("outer.jar", &outer)];
        let plan = plan(&jars);
        assert_eq!(
            plan.missing.get(&0).unwrap(),
            &["dep_x".to_owned(), "unlisted_nf".to_owned()]
        );
        assert_eq!(plan.links_for(0), [1]);
    }

    /// The named departure in [`mod_ids`]: a bundled copy of a module the
    /// host models does not make its bundle a dependency; the host answers.
    #[test]
    fn a_bundled_host_module_does_not_link_its_bundle() {
        let events = fabric_jar(
            r#"{"schemaVersion":1,"id":"fabric-lifecycle-events-v1","version":"1"}"#,
            &[],
        );
        let library = NativeJar::from_bytes(&fabric_jar(
            r#"{"schemaVersion":1,"id":"library","version":"1",
                "jars":[{"file":"META-INF/jars/events.jar"}]}"#,
            &[("META-INF/jars/events.jar", events)],
        ))
        .unwrap();
        let dependent = jar("dependent", &["fabric-lifecycle-events-v1"]);
        let jars = [("dependent.jar", &dependent), ("library.jar", &library)];
        let plan = plan(&jars);
        assert!(plan.missing.is_empty(), "missing: {:?}", plan.missing);
        assert!(plan.links_for(0).is_empty());
    }

    /// A top-level mod's own `provides` answers for it too (`selectMod` puts
    /// every alias in the map, whatever the candidate's depth).
    #[test]
    fn a_jars_own_provides_alias_satisfies_a_dependency() {
        let provider = NativeJar::from_bytes(&fabric_jar(
            r#"{"schemaVersion":1,"id":"config-v2","version":"2","provides":["config-v1"]}"#,
            &[],
        ))
        .unwrap();
        let dependent = jar("dependent", &["config-v1"]);
        let jars = [("dependent.jar", &dependent), ("config.jar", &provider)];
        let plan = plan(&jars);
        assert!(plan.missing.is_empty(), "missing: {:?}", plan.missing);
        assert_eq!(plan.links_for(0), [1]);
    }

    #[test]
    fn an_id_match_is_case_insensitive() {
        let a = jar("a", &["Collective"]);
        let b = jar("collective", &[]);
        let jars = [("a.jar", &a), ("b.jar", &b)];
        let plan = plan(&jars);
        assert_eq!(plan.links_for(0), [1]);
        assert!(plan.missing.is_empty());
    }

    /// A jar parsed from real `fabric.mod.json` text, so `depends` carries
    /// its version ranges and the environment gate is the loader's own parse.
    fn parsed(metadata: &str) -> NativeJar {
        NativeJar::from_bytes(&fabric_jar(metadata, &[])).unwrap()
    }

    #[test]
    fn refusal_names_a_depends_id_nothing_answers() {
        let mod_a = parsed(
            r#"{"schemaVersion":1,"id":"a","version":"1","depends":{"cloth-config":"*","konkrete":">=1","minecraft":"*","fabricloader":"*"}}"#,
        );
        let refusal = fabric_refusal(&[("a.jar", &mod_a)], "SERVER", None);
        assert_eq!(
            refusal.as_deref(),
            Some("a requires cloth-config, konkrete")
        );
    }

    #[test]
    fn refusal_accepts_a_selected_sibling_a_provides_alias_and_the_host() {
        let sibling =
            parsed(r#"{"schemaVersion":1,"id":"lib-v2","version":"2","provides":["lib"]}"#);
        let mod_a = parsed(
            r#"{"schemaVersion":1,"id":"a","version":"1","depends":{"lib":"*","fabric-api":"*","fabric-resource-loader-v0":"*","fabric-lifecycle-events-v1":"*"}}"#,
        );
        assert_eq!(
            fabric_refusal(&[("a.jar", &mod_a), ("lib.jar", &sibling)], "SERVER", None),
            None
        );
        // Without the sibling only the alias is unanswered; the host's own ids are not.
        assert_eq!(
            fabric_refusal(&[("a.jar", &mod_a)], "SERVER", None).as_deref(),
            Some("a requires lib")
        );
    }

    #[test]
    fn refusal_accepts_a_nested_jar_and_its_alias() {
        let nested = fabric_jar(
            r#"{"schemaVersion":1,"id":"inner","version":"1","provides":["inner-alias"]}"#,
            &[],
        );
        let outer = NativeJar::from_bytes(&fabric_jar(
            r#"{"schemaVersion":1,"id":"outer","version":"1","depends":{"inner":"*","inner-alias":"*"},"jars":[{"file":"META-INF/jars/inner.jar"}]}"#,
            &[("META-INF/jars/inner.jar", nested)],
        ))
        .unwrap();
        assert_eq!(
            fabric_refusal(&[("outer.jar", &outer)], "SERVER", None),
            None
        );
    }

    #[test]
    fn a_client_only_mod_and_its_depends_are_dropped_on_the_server() {
        let client_only = parsed(
            r#"{"schemaVersion":1,"id":"c","version":"1","environment":"client","depends":{"sodium":"*"}}"#,
        );
        assert_eq!(
            fabric_refusal(&[("c.jar", &client_only)], "SERVER", None),
            None
        );
        assert_eq!(
            fabric_refusal(&[("c.jar", &client_only)], "CLIENT", None).as_deref(),
            Some("c requires sodium")
        );
        // A client-only mod answers nobody on the server, either.
        let user = parsed(r#"{"schemaVersion":1,"id":"u","version":"1","depends":{"c":"*"}}"#);
        assert_eq!(
            fabric_refusal(&[("u.jar", &user), ("c.jar", &client_only)], "SERVER", None).as_deref(),
            Some("u requires c")
        );
        // On the client `c` loads and answers `u`, and is itself refused for `sodium`.
        assert_eq!(
            fabric_refusal(&[("u.jar", &user), ("c.jar", &client_only)], "CLIENT", None).as_deref(),
            Some("c requires sodium")
        );
    }

    #[test]
    fn recommends_suggests_and_conflicts_never_refuse() {
        let mod_a = parsed(
            r#"{"schemaVersion":1,"id":"a","version":"1","recommends":{"x":"*"},"suggests":{"y":"*"},"conflicts":{"z":"*"}}"#,
        );
        let z = parsed(r#"{"schemaVersion":1,"id":"z","version":"1"}"#);
        assert_eq!(
            fabric_refusal(&[("a.jar", &mod_a), ("z.jar", &z)], "SERVER", None),
            None
        );
    }

    #[test]
    fn a_provable_version_mismatch_and_a_breaks_match_refuse() {
        let lib = parsed(r#"{"schemaVersion":1,"id":"lib","version":"1.0.0"}"#);
        let needs_two =
            parsed(r#"{"schemaVersion":1,"id":"n","version":"1","depends":{"lib":">=2.0.0"}}"#);
        let needs_one =
            parsed(r#"{"schemaVersion":1,"id":"n","version":"1","depends":{"lib":">=1.0.0"}}"#);
        let breaks =
            parsed(r#"{"schemaVersion":1,"id":"n","version":"1","breaks":{"lib":"<2.0.0"}}"#);
        assert!(
            fabric_refusal(&[("n.jar", &needs_two), ("lib.jar", &lib)], "SERVER", None)
                .unwrap()
                .starts_with("n requires lib >=2.0.0 but lib is 1.0.0")
        );
        assert_eq!(
            fabric_refusal(&[("n.jar", &needs_one), ("lib.jar", &lib)], "SERVER", None),
            None
        );
        assert!(
            fabric_refusal(&[("n.jar", &breaks), ("lib.jar", &lib)], "SERVER", None)
                .unwrap()
                .starts_with("n breaks lib <2.0.0")
        );
        assert_eq!(fabric_refusal(&[("n.jar", &breaks)], "SERVER", None), None);
    }

    /// The refusal for a mod `n` whose only declaration is `relation`, beside
    /// one selected `lib` at `version`.
    fn range_refusal(version: &str, relation: &str) -> Option<String> {
        let lib = parsed(&format!(
            r#"{{"schemaVersion":1,"id":"lib","version":"{version}"}}"#
        ));
        let user = parsed(&format!(
            r#"{{"schemaVersion":1,"id":"n","version":"1",{relation}}}"#
        ));
        fabric_refusal(&[("n.jar", &user), ("lib.jar", &lib)], "SERVER", None)
    }

    /// Fabric Loader's `VersionPredicateParser` forms, each against
    /// `SemanticVersion` ordering (checked row by row against the JDK 25
    /// oracle in `nested_jars_predicate_java25.txt`): `true` is a mod the
    /// predicate lets through.
    #[test]
    fn every_predicate_form_decides_as_fabric_does() {
        let cases: &[(&str, &str, bool)] = &[
            ("1.2.3", "*", true),
            ("1.2.3", "1.2.3", true),
            ("1.2.3", "=1.2.3", true),
            ("1.2.3", "=1.2.4", false),
            ("1.2.3", ">=1.2.3", true),
            ("1.2.3", ">=1.2.4", false),
            ("1.2.3", "<=1.2.3", true),
            ("1.2.3", "<=1.2.2", false),
            ("1.2.3", ">1.2.3", false),
            ("1.2.3", ">1.2.2", true),
            ("1.2.3", "<1.2.3", false),
            ("1.2.3", "<1.3", true),
            ("1.2.3", "~1.2.0", true),
            ("1.3.0", "~1.2.0", false),
            ("1.9.0", "^1.2.0", true),
            ("2.0.0", "^1.2.0", false),
            ("1.2.3", "1.x", true),
            ("2.0.0", "1.x", false),
            ("1.2.3", "1.2.x", true),
            ("1.3.0", "1.2.x", false),
            // Space-separated predicates are an AND.
            ("1.5.0", ">=1.0.0 <2.0.0", true),
            ("2.5.0", ">=1.0.0 <2.0.0", false),
            // Pre-release sorts before its release; build metadata is ignored.
            ("1.2.3-beta.1", "<1.2.3", true),
            ("1.2.3-beta.1", ">=1.2.3", false),
            ("1.2.3-beta.2", ">1.2.3-beta.1", true),
            ("1.2.3+build.9", "=1.2.3", true),
            ("1.2.3", "=1.2.3+other", true),
            ("1.2.3+build.9", ">1.2.3", false),
        ];
        for (version, range, passes) in cases {
            let refusal = range_refusal(version, &format!(r#""depends":{{"lib":"{range}"}}"#));
            assert_eq!(
                refusal.is_none(),
                *passes,
                "{version} against {range}: {refusal:?}"
            );
            // `breaks` is the same predicate with the answer inverted.
            let refusal = range_refusal(version, &format!(r#""breaks":{{"lib":"{range}"}}"#));
            assert_eq!(
                refusal.is_some(),
                *passes,
                "breaks {version} against {range}: {refusal:?}"
            );
        }
        // An array is an OR of its predicates.
        for (version, passes) in [("0.5.0", true), ("1.5.0", false), ("2.5.0", true)] {
            let refusal = range_refusal(version, r#""depends":{"lib":["<1.0.0",">=2.0.0"]}"#);
            assert_eq!(
                refusal.is_none(),
                passes,
                "{version} against an OR: {refusal:?}"
            );
        }
    }

    #[test]
    fn a_range_decaf_cannot_evaluate_refuses_even_for_a_suggestion() {
        for relation in [
            r#""depends":{"lib":">foo"}"#,
            r#""breaks":{"lib":"<bar"}"#,
            r#""suggests":{"other":">baz"}"#,
            r#""depends":{"lib":5}"#,
        ] {
            let refusal = range_refusal("1.0.0", relation).unwrap_or_default();
            assert!(
                refusal.starts_with("n declares a version range Decaf cannot evaluate: "),
                "{relation}: {refusal}"
            );
        }
        assert_eq!(
            range_refusal("1.0.0", r#""depends":{"lib":">foo"}"#).as_deref(),
            Some("n declares a version range Decaf cannot evaluate: lib >foo")
        );
    }

    /// The versions the host answers for its own ids are the ones a range is
    /// held against (`fabric_mods::host_provided_version`).
    #[test]
    fn host_provided_ids_are_range_checked_at_the_versions_the_host_answers() {
        let refusal = |depends: &str, game: Option<&str>| {
            let jar = parsed(&format!(
                r#"{{"schemaVersion":1,"id":"n","version":"1","depends":{depends}}}"#
            ));
            fabric_refusal(&[("n.jar", &jar)], "SERVER", game)
        };
        // minecraft 26.3 (seeded or the target default), fabricloader 0.19.5
        // (`LOADER_METADATA`), java 25, fabric-api 0.165.0+26.3.
        assert_eq!(
            refusal(
                r#"{"minecraft":">=26.3","fabricloader":">=0.14","java":">=21","fabric-api":">=0.100.0"}"#,
                None
            ),
            None
        );
        assert_eq!(
            refusal(r#"{"minecraft":">=27"}"#, None).as_deref(),
            Some("n requires minecraft >=27 but minecraft is 26.3")
        );
        assert_eq!(refusal(r#"{"minecraft":">=27"}"#, Some("27.1")), None);
        assert!(
            refusal(r#"{"fabricloader":">=0.21"}"#, None)
                .unwrap()
                .starts_with("n requires fabricloader >=0.21 but fabricloader is ")
        );
        assert_eq!(
            refusal(r#"{"java":">=26"}"#, None).as_deref(),
            Some("n requires java >=26 but java is 25")
        );
        assert_eq!(
            refusal(r#"{"fabric-api":">=0.200.0"}"#, None).as_deref(),
            Some("n requires fabric-api >=0.200.0 but fabric-api is 0.165.0+26.3")
        );
        // A Fabric API module is held to its own version, not the umbrella's.
        assert!(
            refusal(r#"{"fabric-resource-loader-v0":">=9.0.0"}"#, None)
                .unwrap()
                .contains("fabric-resource-loader-v0 is 3.3.27")
        );
        assert_eq!(
            refusal(r#"{"fabric-resource-loader-v0":">=3.0.0"}"#, None),
            None
        );
        // `breaks` on a host id applies the same way.
        assert!(refusal(r#"{}"#, None).is_none());
        let breaks =
            parsed(r#"{"schemaVersion":1,"id":"b","version":"1","breaks":{"minecraft":"<27"}}"#);
        assert_eq!(
            fabric_refusal(&[("b.jar", &breaks)], "SERVER", None).as_deref(),
            Some("b breaks minecraft <27 but minecraft is 26.3")
        );
    }

    #[test]
    fn an_id_with_no_known_version_refuses_a_constraining_range_only() {
        let refusal = |range: &str| {
            let jar = parsed(&format!(
                r#"{{"schemaVersion":1,"id":"n","version":"1","depends":{{"neoforge":"{range}"}}}}"#
            ));
            fabric_refusal(&[("n.jar", &jar)], "SERVER", None)
        };
        assert_eq!(refusal("*"), None);
        assert_eq!(
            refusal(">=21.0").as_deref(),
            Some("n requires neoforge >=21.0 but Decaf has no version for neoforge")
        );
    }

    #[test]
    fn a_nested_jar_is_held_to_its_own_version() {
        let nested = fabric_jar(r#"{"schemaVersion":1,"id":"inner","version":"1.0.0"}"#, &[]);
        let outer = |range: &str| {
            let jar = NativeJar::from_bytes(&fabric_jar(
                &format!(
                    r#"{{"schemaVersion":1,"id":"outer","version":"1","depends":{{"inner":"{range}"}},"jars":[{{"file":"META-INF/jars/inner.jar"}}]}}"#
                ),
                &[("META-INF/jars/inner.jar", nested.clone())],
            ))
            .unwrap();
            fabric_refusal(&[("outer.jar", &jar)], "SERVER", None)
        };
        assert_eq!(outer(">=1.0.0"), None);
        assert_eq!(
            outer(">=2.0.0").as_deref(),
            Some("outer requires inner >=2.0.0 but inner is 1.0.0")
        );
    }
}
