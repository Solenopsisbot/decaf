//! Assemble one shared Fabric class path from Decaf's checked resolver. A selected JiJ
//! archive is both a class path entry and an entrypoint provider.
use horizon_native_java::{
    BootstrapUnit, Entrypoint, ExecutionBudget, Host, MethodRef, MixinSide, NativeJar, StdHost,
    dependencies, run_bootstrap_injectors,
};
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// URLClassLoader needs real URLs for ServiceLoader and resource streams. Keep the private
/// copies alive through the last callback and never use a ZIP member name as a disk path.
struct Archives(PathBuf);

impl Archives {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("decaf-fabric-{}-{n}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("create {}: {e}", path.display())),
            }
        }
    }
}

impl Drop for Archives {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Plan {
    pub paths: Vec<String>,
    pub entries: Vec<(String, Entrypoint)>,
    pub configs: Vec<Value>,
    refused_classes: Vec<String>,
    pub bootstrap_failures: Vec<String>,
    pub entry_failures: BTreeMap<usize, String>,
    _archives: Archives,
}

impl Plan {
    pub fn open(&self, env: &mut JNIEnv, facts: &JObject) -> Result<(), String> {
        let jars = crate::jstrings(env, &self.paths)?;
        let refused = crate::jstrings(env, &self.refused_classes)?;
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)V",
            &[
                JValue::Object(&jars),
                JValue::Object(facts),
                JValue::Object(&refused),
            ],
        )
        .map_err(|_| crate::java_error(env))?;
        Ok(())
    }
}

pub fn stages(kind: &str) -> (bool, Vec<&str>) {
    let (kind, client_role) = match kind {
        "fabric-client" => ("fabric", true),
        "neoforge-client" => ("neoforge", true),
        "main-client" => ("main", true),
        other => (other, false),
    };
    let client = client_role || kind.split(',').any(|k| k == "client");
    if kind == "fabric" {
        return (
            client,
            vec!["main", if client { "client" } else { "server" }],
        );
    }
    (client, kind.split(',').collect())
}

pub fn prepare(paths: &[String], kind: &str) -> Result<(NativeJar, StdHost, Plan), String> {
    let (client, stages) = stages(kind);
    let side = if client { "CLIENT" } else { "SERVER" };
    let mut roots = Vec::new();
    for path in paths {
        let jar = NativeJar::from_path(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
        if !jar.has_fabric_metadata() {
            return Err(format!("{path}: no fabric.mod.json"));
        }
        if client || !jar.client_side_only {
            roots.push((path.as_str(), jar));
        }
    }
    let refs: Vec<_> = roots.iter().map(|(path, jar)| (*path, jar)).collect();
    let (_, primary) = *refs.first().ok_or("no Fabric mod for this side")?;
    let archives = Archives::new()?;
    let mut urls = Vec::new();
    let mut providers = Vec::new();
    let mut shared = BTreeMap::new();
    for &(path, root) in &refs {
        urls.push(path.to_owned());
        providers.push(Cow::Borrowed(root));
        for (jar, bytes) in root.selected_nested_archives(side)? {
            let Some(id) = &jar.fabric_id else { continue };
            if let Some(existing) = shared.get(id)
                && fs::read(existing).map_err(|e| format!("read selected {id}: {e}"))? == bytes
            {
                continue;
            }
            let file = archives.0.join(format!("{}.jar", urls.len()));
            fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
            urls.push(file.to_string_lossy().into_owned());
            shared.insert(id.clone(), file);
            providers.push(Cow::Owned(jar));
        }
    }
    let mut nodes = providers
        .iter()
        .enumerate()
        .map(|(url, jar)| {
            jar.fabric_dependency_node()
                .map(|node| (url, node))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    // ModResolver sorts selected providers by id. Apply Decaf's dependency-first plan
    // with that tie break. A universal archive contributes only its Fabric identity.
    nodes.sort_by(|(_, a), (_, b)| a.fabric_id.cmp(&b.fabric_id));
    let graph = dependencies::plan(
        &nodes
            .iter()
            .map(|(i, node)| (urls[*i].as_str(), node))
            .collect::<Vec<_>>(),
    );
    if !graph.resolution_errors.is_empty() {
        return Err(graph.resolution_errors.join("; "));
    }
    if let Some((&index, missing)) = graph.missing.first_key_value() {
        return Err(format!(
            "{} requires {}",
            nodes[index].1.fabric_id.as_deref().unwrap_or("jar"),
            missing.join(", ")
        ));
    }
    let mut host =
        primary.try_seed_host(StdHost::with_counted_history().with_environment_type(side))?;
    for &(path, jar) in refs.iter().skip(1) {
        host.link_jar(path, jar).map_err(|e| e.to_string())?;
    }
    let mut refused_classes = BTreeSet::new();
    let mut configs = Vec::new();
    for &node in &graph.order {
        let url = nodes[node].0;
        let provider = &providers[url];
        refused_classes.extend(
            provider
                .fabric_refused_classes(&mut host)
                .map_err(|e| e.to_string())?,
        );
        let declared = provider.mixin_configs();
        if !declared.is_empty() {
            // Until H7 supplies transformed classes, loading an original target would
            // silently run the wrong bytecode. Only guard a load if Decaf selected a
            // weave for that target on this side. Bootstrap game callbacks run below.
            let side = if client {
                MixinSide::Client
            } else {
                MixinSide::Server
            };
            let weave = provider.plan_load_time_weave(side);
            refused_classes.extend(
                weave
                    .classes
                    .classes
                    .into_keys()
                    .chain(weave.accessors.into_iter().map(|p| p.accessor.owner))
                    .map(|name| name.replace('/', ".")),
            );
        }
        for config in declared {
            configs.push(json!({"provider": provider.fabric_id, "config": config.path, "classpath_index": url}));
        }
    }
    let mut declarations = Vec::new();
    for stage in stages {
        for &node in &graph.order {
            let provider = &providers[nodes[node].0];
            declarations.extend(
                provider
                    .discover_entrypoints_on(stage, side)
                    .into_iter()
                    .map(|entry| (provider, stage, entry)),
            );
        }
    }
    if declarations.is_empty() {
        return Err(format!("no {kind} entrypoint"));
    }
    let bootstrap_failures = run_bootstrap_injectors(
        &mut [BootstrapUnit {
            runner: primary,
            host: &mut host,
            sources: refs.iter().map(|(_, jar)| *jar).collect(),
        }],
        &ExecutionBudget::UNBOUNDED,
    );
    let mut entries = Vec::new();
    let mut entry_failures = BTreeMap::new();
    // Evaluate Decaf's config plugins and load decisions on the declaring jar, on the
    // Rust launcher stack. Once the JVM is attached it owns this thread's guard pages.
    for (provider, stage, entry) in declarations {
        if bootstrap_failures.is_empty()
            && entry.adapter.is_none()
            && let Err(failure) = provider.check_fabric_entrypoint(stage, &entry.class, &mut host)
        {
            entry_failures.insert(entries.len(), failure.to_string());
        }
        entries.push((stage.to_owned(), entry));
    }
    Ok((
        roots.swap_remove(0).1,
        host,
        Plan {
            paths: urls,
            entries,
            configs,
            refused_classes: refused_classes.into_iter().collect(),
            bootstrap_failures,
            entry_failures,
            _archives: archives,
        },
    ))
}

/// Class resolution can re-enter Java while the bridge has the host borrowed. Read the
/// loader's counters once, outside any JNI callback.
pub fn record_refused_loads(env: &mut JNIEnv, plan: &Plan) -> Result<(), String> {
    if plan.refused_classes.is_empty() {
        return Ok(());
    }
    let array = env
        .call_static_method("decaf/rt/fabric/Entrypoints", "refusedCounts", "()[I", &[])
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let mut counts = vec![0; plan.refused_classes.len()];
    env.get_int_array_region(jni::objects::JIntArray::from(array), 0, &mut counts)
        .map_err(|e| e.to_string())?;
    crate::bridge::with(|s| {
        for (class, count) in plan.refused_classes.iter().zip(counts) {
            let call = MethodRef {
                owner: class.replace('.', "/"),
                name: "<load>".into(),
                descriptor: "()V".into(),
            };
            for _ in 0..count {
                s.host
                    .unknown_operand_call(&call)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
}

pub fn invoke<'l>(
    env: &mut JNIEnv<'l>,
    class: &JObject,
    entry: &Entrypoint,
    kind: &str,
) -> Result<jni::objects::JValueOwned<'l>, String> {
    let method = match (entry.method.as_deref(), kind) {
        (Some(method), _) => method,
        (None, "main") => "onInitialize",
        (None, "client") => "onInitializeClient",
        (None, "server") => "onInitializeServer",
        (None, _) => return Err(format!("no invocation method for entrypoint kind {kind}")),
    };
    let method = env.new_string(method).map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/fabric/Entrypoints",
        "invoke",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        &[JValue::Object(class), JValue::Object(&method)],
    )
    .map_err(|_| crate::java_error(env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn archive(metadata: Value, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", opts).unwrap();
        zip.write_all(metadata.to_string().as_bytes()).unwrap();
        for (path, data) in files {
            zip.start_file(*path, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn recursive_selection_preserves_bytes_stage_order_and_alias_dependencies() {
        let dir = Archives::new().unwrap();
        let leaf = archive(
            json!({"id":"leaf","version":"1","provides":["compat"],
            "entrypoints":{"main":[{"value":"x.Leaf::one","adapter":"default"},"x.Leaf::two"]}}),
            &[],
        );
        let client = archive(
            json!({"id":"clientlib","version":"1","environment":"client",
            "entrypoints":{"client":["x.Client"]}}),
            &[],
        );
        let mid = archive(
            json!({"id":"middle","version":"1","jars":[{"file":"else/lib.jar"}]}),
            &[("else/lib.jar", &leaf)],
        );
        let root = archive(
            json!({"id":"aaa","version":"1","depends":{"compat":"*"},
            "jars":[{"file":"inside/lib.jar"},{"file":"client/lib.jar"}],
            "entrypoints":{"main":["x.Root"], "server":["x.Server"], "custom-client":["x.Root::custom"]}}),
            &[
                ("inside/lib.jar", &mid),
                ("client/lib.jar", &client),
                ("META-INF/jars/unlisted.jar", &client),
            ],
        );
        let file = dir.0.join("root.jar");
        fs::write(&file, root).unwrap();
        let files = [file.to_string_lossy().into_owned()];
        let (_, _, plan) = prepare(&files, "fabric").unwrap();
        assert_eq!(plan.paths.len(), 3);
        assert_eq!(fs::read(&plan.paths[1]).unwrap(), mid);
        assert_eq!(fs::read(&plan.paths[2]).unwrap(), leaf);
        assert_eq!(
            plan.entries
                .iter()
                .map(|(k, e)| (k.as_str(), e.class.as_str(), e.method.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("main", "x.Leaf", Some("one")),
                ("main", "x.Leaf", Some("two")),
                ("main", "x.Root", None),
                ("server", "x.Server", None)
            ]
        );
        let (_, _, client_plan) = prepare(&files, "fabric-client").unwrap();
        assert_eq!(client_plan.paths.len(), 4);
        assert_eq!(client_plan.entries.last().unwrap().1.class, "x.Client");
        let (_, _, custom) = prepare(&files, "custom-client").unwrap();
        assert_eq!(custom.entries[0].1.method.as_deref(), Some("custom"));
    }

    #[test]
    fn alias_collisions_and_missing_dependencies_refuse_before_vm_creation() {
        let dir = Archives::new().unwrap();
        let a = dir.0.join("a.jar").to_string_lossy().into_owned();
        let b = dir.0.join("b.jar").to_string_lossy().into_owned();
        fs::write(
            &a,
            archive(json!({"id":"a","version":"1","provides":["b"]}), &[]),
        )
        .unwrap();
        fs::write(&b, archive(json!({"id":"b","version":"1"}), &[])).unwrap();
        assert_eq!(
            prepare(&[a.clone(), b], "fabric").err().unwrap(),
            "duplicate mod b"
        );
        fs::write(
            &a,
            archive(json!({"id":"a","version":"1","depends":{"nope":"*"}}), &[]),
        )
        .unwrap();
        assert_eq!(prepare(&[a], "fabric").err().unwrap(), "a requires nope");
    }
}
