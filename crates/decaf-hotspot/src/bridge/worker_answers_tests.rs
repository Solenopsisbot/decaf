//! The answers off the dispatch thread, over a stand-in `FabricLoader` shim.
use super::*;
use decaf_hotspot::vm::{Vm, VmConfig};
use horizon_native_java::FabricExactMod;
use std::process::Command;

const LOADER_SHIM: &str = r#"package net.fabricmc.loader.api;
import decaf.rt.Bridge;
public interface FabricLoader {
    static FabricLoader getInstance() {
        int route = decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.route"));
        return (FabricLoader) Bridge.call(route, null, new Object[0]);
    }
    boolean isModLoaded(String id);
    java.util.Optional<Object> getModContainer(String id);
    boolean isDevelopmentEnvironment();
}
"#;

/// The classes a mod's objects cross as, with the generated stubs' calls.
const MOD_SHIMS: [(&str, &str); 8] = [
    (
        "net/fabricmc/loader/impl/FabricLoaderImpl",
        r#"public final class FabricLoaderImpl implements net.fabricmc.loader.api.FabricLoader {
    private FabricLoaderImpl() {}
    private Object call(String route, Object... args) {
        return decaf.rt.Bridge.call(decaf.rt.SymbolicCall.route(Integer.getInteger("fixture." + route)), decaf.rt.Bridge.arg(this), args);
    }
    public boolean isModLoaded(String id) { return decaf.rt.Bridge.unZ(call("loaded", id)); }
    @SuppressWarnings("unchecked")
    public java.util.Optional<Object> getModContainer(String id) { return (java.util.Optional<Object>) call("container", id); }
    public boolean isDevelopmentEnvironment() { return decaf.rt.Bridge.unZ(call("development")); }
}"#,
    ),
    (
        "net/minecraft/resources/Identifier",
        r#"public final class Identifier implements Comparable<Identifier> {
    private Identifier() {}
    private static Object call(String route, Object receiver, Object... args) {
        return decaf.rt.Bridge.call(decaf.rt.SymbolicCall.route(Integer.getInteger("fixture." + route)), receiver, args);
    }
    public static Identifier fromNamespaceAndPath(String namespace, String path) {
        return (Identifier) call("pair", null, namespace, path);
    }
    public static Identifier withDefaultNamespace(String path) { return (Identifier) call("path", null, path); }
    public static Identifier tryParse(String text) { return (Identifier) call("parse", null, text); }
    public String toString() { return (String) call("string", decaf.rt.Bridge.arg(this)); }
    public int compareTo(Identifier other) { throw new AssertionError(); }
}"#,
    ),
    (
        "net/fabricmc/loader/api/ModContainer",
        "public interface ModContainer { net.fabricmc.loader.api.metadata.ModMetadata getMetadata(); }",
    ),
    (
        "net/fabricmc/loader/api/metadata/ModMetadata",
        "public interface ModMetadata { net.fabricmc.loader.api.Version getVersion(); String getId(); }",
    ),
    (
        "net/fabricmc/loader/api/Version",
        "public interface Version { String getFriendlyString(); }",
    ),
    (
        "net/fabricmc/loader/impl/ModContainerImpl",
        r#"public class ModContainerImpl implements net.fabricmc.loader.api.ModContainer {
    public net.fabricmc.loader.api.metadata.ModMetadata getMetadata() {
        return (net.fabricmc.loader.api.metadata.ModMetadata) decaf.rt.Bridge.call(
            decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.metadata")), decaf.rt.Bridge.arg(this), new Object[0]);
    }
}"#,
    ),
    (
        "net/fabricmc/loader/impl/metadata/V1ModMetadata",
        r#"public class V1ModMetadata implements net.fabricmc.loader.api.metadata.ModMetadata {
    public net.fabricmc.loader.api.Version getVersion() {
        return (net.fabricmc.loader.api.Version) decaf.rt.Bridge.call(
            decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.version")), decaf.rt.Bridge.arg(this), new Object[0]);
    }
    public String getId() {
        return (String) decaf.rt.Bridge.call(
            decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.id")), decaf.rt.Bridge.arg(this), new Object[0]);
    }
}"#,
    ),
    (
        "net/fabricmc/loader/impl/util/version/SemanticVersionImpl",
        r#"public class SemanticVersionImpl implements net.fabricmc.loader.api.Version {
    public String getFriendlyString() {
        return (String) decaf.rt.Bridge.call(
            decaf.rt.SymbolicCall.route(Integer.getInteger("fixture.text")), decaf.rt.Bridge.arg(this), new Object[0]);
    }
}"#,
    ),
];

/// Their rows, which the small checked-in fact file leaves out.
const MOD_FACTS: &str = "\
C 0x31 net/fabricmc/loader/impl/FabricLoaderImpl java/lang/Object net/fabricmc/loader/api/FabricLoader known
M 0x1 net/fabricmc/loader/impl/FabricLoaderImpl isModLoaded (Ljava/lang/String;)Z known
M 0x1 net/fabricmc/loader/impl/FabricLoaderImpl getModContainer (Ljava/lang/String;)Ljava/util/Optional; known
M 0x1 net/fabricmc/loader/impl/FabricLoaderImpl isDevelopmentEnvironment ()Z known
C 0x21 net/fabricmc/loader/impl/ModContainerImpl java/lang/Object net/fabricmc/loader/api/ModContainer known
M 0x1041 net/fabricmc/loader/impl/ModContainerImpl getMetadata ()Lnet/fabricmc/loader/api/metadata/ModMetadata; known
C 0x30 net/fabricmc/loader/impl/metadata/V1ModMetadata java/lang/Object net/fabricmc/loader/api/metadata/ModMetadata known
M 0x1 net/fabricmc/loader/impl/metadata/V1ModMetadata getId ()Ljava/lang/String; known
M 0x1 net/fabricmc/loader/impl/metadata/V1ModMetadata getVersion ()Lnet/fabricmc/loader/api/Version; known
C 0x601 net/fabricmc/loader/api/Version java/lang/Object - known
M 0x401 net/fabricmc/loader/api/Version getFriendlyString ()Ljava/lang/String; known
C 0x21 net/fabricmc/loader/impl/util/version/SemanticVersionImpl java/lang/Object net/fabricmc/loader/api/Version known
M 0x1 net/fabricmc/loader/impl/util/version/SemanticVersionImpl getFriendlyString ()Ljava/lang/String; known
";

const PROBE: &str = r#"package decaf.rt;
import decaf.rt.sandbox.ModThreads;
import java.util.concurrent.CompletableFuture;
import java.util.function.Supplier;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.resources.Identifier;

public final class WorkerAnswersProbe {
    static Object onWorker(Supplier<Object> body, String stage) throws Exception {
        Object[] result = new Object[1];
        ModThreads.pushDispatchOrigin("fixture", stage);
        try {
            Thread t = ModThreads.startForTest(() -> {
                try { result[0] = body.get(); } catch (Throwable e) { result[0] = e; }
            }, "asker", null);
            ModThreads.joinForTest(t);
        } finally { ModThreads.popDispatchOrigin(); }
        return result[0];
    }
    static void refused(Object answer) {
        if (!(answer instanceof Refused e) || !"bridge call from mod thread".equals(e.getMessage()))
            throw new AssertionError("not refused: " + answer);
    }
    static void same(Object expected, Object answer) {
        if (answer instanceof Throwable t) throw new AssertionError("failed", t);
        if (expected instanceof Boolean ? !expected.equals(answer) : expected != answer)
            throw new AssertionError(expected + " != " + answer);
    }

    /** Without the loader's real selection `readyLoader` makes nothing. */
    public static void inexact() throws Exception {
        WorkerAnswers.readyLoader();
        notReady();
    }

    /** No answer without `readyLoader`, although dispatch has the object by now. */
    public static void notReady() throws Exception {
        if (FabricLoader.getInstance() == null) throw new AssertionError();
        refused(onWorker(FabricLoader::getInstance, "main"));
        FabricLoader loader = FabricLoader.getInstance();
        refused(onWorker(() -> loader.isModLoaded("fixture"), "main"));
    }

    public static void ready() throws Exception {
        WorkerAnswers.readyLoader();
        Object early = onWorker(FabricLoader::getInstance, "mixin-plugin:onLoad");
        FabricLoader loader = FabricLoader.getInstance();
        same(loader, early);
        same(loader, onWorker(FabricLoader::getInstance, "main"));
        same(true, onWorker(() -> FabricLoader.getInstance().isModLoaded("fixture"), "main"));
        same(false, onWorker(() -> FabricLoader.getInstance().isModLoaded("absent"), "main"));
        same(false, onWorker(() -> FabricLoader.getInstance().isModLoaded(null), "main"));
        same(true, loader.isModLoaded("fixture"));
        // A window on the dispatch thread is off dispatch too.
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            var window = ModThreads.thenApplyForTest(CompletableFuture.completedFuture(""),
                    x -> FabricLoader.getInstance().isModLoaded("fixture") ? FabricLoader.getInstance() : null, null);
            same(loader, ModThreads.cfJoinForTest(window));
        } finally { ModThreads.popDispatchOrigin(); }
    }

    /** A mod's container, metadata and version are the objects dispatch gets. */
    public static void container() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        Object[] theirs = (Object[]) onWorker(() -> {
            var container = ((net.fabricmc.loader.api.ModContainer) loader.getModContainer("fixture").get());
            var version = container.getMetadata().getVersion();
            return new Object[] {container, container.getMetadata(), version, version.getFriendlyString()};
        }, "main");
        var container = ((net.fabricmc.loader.api.ModContainer) loader.getModContainer("fixture").get());
        same(container, theirs[0]);
        same(container.getMetadata(), theirs[1]);
        same(container.getMetadata().getVersion(), theirs[2]);
        if (!"1.0.0".equals(theirs[3])) throw new AssertionError(theirs[3]);
        same(true, onWorker(() -> loader.getModContainer("absent").isEmpty(), "main"));
        same(true, onWorker(() -> loader.getModContainer(null).isEmpty(), "main"));
        // Another getter on the same object keeps its refusal.
        refused(onWorker(() -> container.getMetadata().getId(), "main"));
    }

    /** A new identifier is one object per call, and dispatch reads its text afterwards. */
    public static void identifiers() throws Exception {
        var made = onWorker(() -> Identifier.fromNamespaceAndPath("fixture", "a/b"), "main");
        var again = onWorker(() -> Identifier.fromNamespaceAndPath("fixture", "a/b"), "main");
        if (made == again) throw new AssertionError("one object for two calls");
        texts("fixture:a/b", made);
        texts("fixture:a/b", again);
        texts("minecraft:a", onWorker(() -> Identifier.withDefaultNamespace("a"), "main"));
        texts("minecraft:a", onWorker(() -> Identifier.tryParse("a"), "main"));
        texts("fixture:a/b", Identifier.fromNamespaceAndPath("fixture", "a/b"));
        // Many threads at once, with the dispatch thread making its own.
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            var threads = new Thread[4];
            var each = new Identifier[threads.length][50];
            for (int t = 0; t < threads.length; t++) {
                int at = t;
                threads[t] = ModThreads.startForTest(() -> {
                    for (int i = 0; i < 50; i++) each[at][i] = Identifier.fromNamespaceAndPath("t" + at, "p" + i);
                }, "asker" + t, null);
            }
            for (int i = 0; i < 50; i++) texts("main:p" + i, Identifier.fromNamespaceAndPath("main", "p" + i));
            for (Thread thread : threads) ModThreads.joinForTest(thread);
            for (int t = 0; t < threads.length; t++)
                for (int i = 0; i < 50; i++) texts("t" + t + ":p" + i, each[t][i]);
        } finally { ModThreads.popDispatchOrigin(); }
    }

    private static void texts(String expected, Object identifier) {
        if (identifier instanceof Throwable t) throw new AssertionError("failed", t);
        if (!expected.equals(identifier.toString())) throw new AssertionError(expected + " != " + identifier);
    }

    /** Text the factory throws or answers null for, and a member of the object. */
    public static void identifiersRefused() throws Exception {
        refused(onWorker(() -> Identifier.fromNamespaceAndPath("Fixture", "a"), "main"));
        refused(onWorker(() -> Identifier.fromNamespaceAndPath("fixture", null), "main"));
        refused(onWorker(() -> Identifier.tryParse("a b"), "main"));
        var made = (Identifier) onWorker(() -> Identifier.withDefaultNamespace("a"), "main");
        refused(onWorker(made::toString, "main"));
    }

    /** What is not a launch constant, or not this launch's loader, keeps its refusal. */
    public static void others() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        refused(onWorker(loader::isDevelopmentEnvironment, "main"));
        String owner = "net/fabricmc/loader/api/FabricLoader", desc = "(Ljava/lang/String;)Z";
        refused(onWorker(() -> Bridge.callNamed(owner, "isModLoaded", desc, new Object(), new Object[]{"fixture"}), "main"));
        refused(onWorker(() -> Bridge.callNamed(owner, "isModLoaded", "()Z", loader, new Object[0]), "main"));
        int loaded = SymbolicCall.route(Integer.getInteger("fixture.loaded"));
        refused(onWorker(() -> Bridge.call(loaded, new Object(), new Object[]{"fixture"}), "main"));
        same(true, onWorker(() -> Bridge.call(loaded, loader, new Object[]{"fixture"}), "main"));
        same(true, onWorker(() -> Bridge.callNamed(owner, "isModLoaded", desc, loader, new Object[]{"fixture"}), "main"));
    }

    /**
     * The mod loader sends an interface call through `SymbolicCall`. A worker may be the first to
     * reach the site: naming the declaring class itself asks the bridge nothing.
     */
    public static void links() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        same(true, onWorker(() -> linked(loader, "net/fabricmc/loader/api/FabricLoader", "linked"), "main"));
    }

    /** Another owner needs an alias of the route table: the refused lookup stays an event. */
    public static void linksInherited() throws Exception {
        FabricLoader loader = FabricLoader.getInstance();
        same(true, onWorker(() -> linked(loader, "fixture/Inherited", "legacy: "), "main"));
    }

    private static Object linked(FabricLoader loader, String owner, String adapter) {
        try {
            var lookup = java.lang.invoke.MethodHandles.lookup();
            var method = java.lang.invoke.MethodType.methodType(boolean.class, String.class);
            var site = SymbolicCall.bootstrap(lookup, "isModLoaded", method.insertParameterTypes(0, FabricLoader.class),
                    lookup.findVirtual(FabricLoader.class, "isModLoaded", method), owner);
            if (!SymbolicCall.lastLink.startsWith(adapter)) throw new AssertionError(SymbolicCall.lastLink);
            return (boolean) site.dynamicInvoker().invokeExact(loader, "fixture");
        } catch (Throwable e) { throw new AssertionError(e); }
    }

    /** B-W1: under GameMixins::Pending, worker Identifier factories must refuse, not answer. */
    public static void identifiersPending() throws Exception {
        refused(onWorker(() -> Identifier.fromNamespaceAndPath("fixture", "a/b"), "main"));
        refused(onWorker(() -> Identifier.withDefaultNamespace("a"), "main"));
        refused(onWorker(() -> Identifier.tryParse("fixture:a"), "main"));
    }

    /** The surface here is not the pinned release's, so its version name is not known. */
    public static void version() throws Exception {
        for (String stage : new String[]{"main", "mixin-plugin:onLoad"}) {
            Object answer = onWorker(() -> Carriers.detectedVersionName(Object.class, Object.class), stage);
            if (answer != null) throw new AssertionError(String.valueOf(answer));
        }
    }
}
"#;

fn exact_host() -> StdHost {
    let mut host = StdHost::new().with_mod("fixture", "1.0.0");
    let doc = br#"{"schemaVersion":1,"id":"fixture","version":"1.0.0"}"#;
    let fixture = FabricExactMod::from_bytes("fixture", doc, None).unwrap();
    host.set_exact_fabric_mods([("fixture".to_owned(), fixture)].into());
    host
}

#[test]
fn a_mod_thread_is_answered_only_from_what_the_launch_fixed() {
    const CHILD: &str = "DECAF_WORKER_ANSWERS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let name = "bridge::worker_answers_tests::a_mod_thread_is_answered_only_from_what_the_launch_fixed";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let classes = crate::threads_test_support::compile_runtime_with_probe(
        tmp.path(),
        "net/fabricmc/loader/api/FabricLoader.java",
        LOADER_SHIM,
    );
    let probe = tmp.path().join("WorkerAnswersProbe.java");
    std::fs::write(&probe, PROBE).unwrap();
    let mut sources = vec![probe];
    for (class, body) in MOD_SHIMS {
        let path = tmp.path().join("mods").join(format!("{class}.java"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let package = class.rsplit_once('/').unwrap().0.replace('/', ".");
        std::fs::write(&path, format!("package {package};\n{body}\n")).unwrap();
        sources.push(path);
    }
    let compiled = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .arg("-cp")
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let rows = tmp.path().join("facts.txt");
    let known = std::fs::read_to_string("facts/fabric.txt").unwrap();
    let mut known = format!("{}\n{MOD_FACTS}", known.trim_end());
    for shim in crate::loader::exact::LOADER_EXACT_SHIMS {
        if !known.contains(&format!(" {} ", shim.class)) {
            known += &format!("C 0x30 {} java/lang/Object - known\n", shim.class);
        }
    }
    std::fs::write(&rows, known).unwrap();
    let facts = || Facts::read(rows.to_str().unwrap()).unwrap();
    let state = State::try_new(StdHost::new(), facts()).unwrap();
    let route = |name: &str, owner: &str, member: &str, desc: &str| {
        let owner = match owner {
            "" => "net/minecraft/resources/Identifier".to_owned(),
            owner => format!("net/fabricmc/loader/{owner}"),
        };
        let id = state.routes.declared(&owner, member, desc).unwrap();
        format!("-Dfixture.{name}={id}")
    };
    let routes = [
        route(
            "route",
            "api/FabricLoader",
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        ),
        route(
            "loaded",
            "impl/FabricLoaderImpl",
            "isModLoaded",
            "(Ljava/lang/String;)Z",
        ),
        route(
            "container",
            "impl/FabricLoaderImpl",
            "getModContainer",
            "(Ljava/lang/String;)Ljava/util/Optional;",
        ),
        route(
            "development",
            "impl/FabricLoaderImpl",
            "isDevelopmentEnvironment",
            "()Z",
        ),
        route(
            "metadata",
            "impl/ModContainerImpl",
            "getMetadata",
            "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
        ),
        route(
            "version",
            "impl/metadata/V1ModMetadata",
            "getVersion",
            "()Lnet/fabricmc/loader/api/Version;",
        ),
        route(
            "id",
            "impl/metadata/V1ModMetadata",
            "getId",
            "()Ljava/lang/String;",
        ),
        route(
            "text",
            "impl/util/version/SemanticVersionImpl",
            "getFriendlyString",
            "()Ljava/lang/String;",
        ),
        route(
            "pair",
            "",
            "fromNamespaceAndPath",
            "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        ),
        route(
            "path",
            "",
            "withDefaultNamespace",
            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        ),
        route(
            "parse",
            "",
            "tryParse",
            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        ),
        route("string", "", "toString", "()Ljava/lang/String;"),
    ];
    drop(state);
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.threads.test.hooks=1".into(),
    ]);
    config.options.extend(routes);
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: all JNI references stay within this attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        crate::mixin::register(env)?;
        for (exact, steps) in [
            (
                true,
                &[
                    "notReady",
                    "ready",
                    "container",
                    "identifiers",
                    "identifiersRefused",
                    "others",
                    "links",
                    "linksInherited",
                    "version",
                ][..],
            ),
            (false, &["inexact"]),
        ] {
            let host = if exact { exact_host() } else { StdHost::new() };
            let _session = try_install(State::try_new(host, facts())?)?;
            let sid = active_session_id();
            for step in steps {
                let before = crate::threads_test_support::bridge_events_for(sid).len();
                let (method, refusals) = match *step {
                    "notReady" => ("notReady", 2),
                    "ready" => ("ready", 0),
                    "others" => ("others", 4),
                    "container" => ("container", 1),
                    "identifiers" => ("identifiers", 0),
                    "identifiersRefused" => ("identifiersRefused", 4),
                    "links" => ("links", 0),
                    "linksInherited" => ("linksInherited", 1),
                    "version" => ("version", 0),
                    _ => ("inexact", 2),
                };
                env.call_static_method("decaf/rt/WorkerAnswersProbe", method, "()V", &[])
                    .map_err(|_| format!("{step}: {}", crate::java_error(env)))?;
                // Every refusal is still an event of the mod's.
                let events = crate::threads_test_support::bridge_events_for(sid);
                assert_eq!(events.len() - before, refusals, "{step}: {events:?}");
                assert!(events.iter().all(|e| e.mod_ids == ["fixture"]));
            }
            with(|s| {
                let counted = s.backend.host().unknown_host_calls();
                assert_eq!(counted, [], "exact: {exact}");
            });
            // B-W1: when GameMixins::Pending is installed, worker Identifier factories must refuse.
            if exact {
                with(|s| {
                    s.backend
                        .host()
                        .install_game_mixins(horizon_native_java::GameMixins::Pending)
                });
                let before = crate::threads_test_support::bridge_events_for(sid).len();
                env.call_static_method(
                    "decaf/rt/WorkerAnswersProbe",
                    "identifiersPending",
                    "()V",
                    &[],
                )
                .map_err(|_| format!("identifiersPending: {}", crate::java_error(env)))?;
                let events = crate::threads_test_support::bridge_events_for(sid);
                assert_eq!(events.len() - before, 3, "identifiersPending: {events:?}");
            }
        }
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment has been detached.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}
