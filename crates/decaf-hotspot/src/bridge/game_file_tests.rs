use super::*;
use crate::game_file_effects::Proofs;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, path::Path, process::Command};

/// The fixture's proofs and the class pins its data carries (w1220 P5 stage 2: the game jar is
/// served in a bundle with one library, `lib/Pure`, and the generator reads three JDK classes,
/// extracted from the test JDK's modules image).
struct Fixture {
    proofs: Proofs,
    pins: HashMap<String, String>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("Probe.java");
    fs::write(
        &src,
        r#"
package net.minecraft;
import java.nio.file.*;
import java.lang.invoke.MethodHandle;
public final class Probe {
    static Path path;
    static MethodHandle handle;
    static class Init {
        static { try { Files.write(path, new byte[0]); } catch (Exception ignored) {} }
        static int value;
    }
    static final class Leaf {
        void write() throws Exception { Files.write(path, new byte[0]); }
        void clean() {}
    }
    static final class Middle {
        void write() throws Exception { new Leaf().write(); }
        void clean() { new Leaf().clean(); }
    }
    interface Hook { void fire() throws Exception; }
    static final class Implementation implements Hook {
        public void fire() throws Exception { new Leaf().write(); }
    }
    static Hook hook;
    static Runnable deferred;
    public static void virtualWrite() throws Exception { new Middle().write(); }
    public static void interfaceWrite() throws Exception { hook.fire(); }
    public static void clean() { new Middle().clean(); }
    public static void viaLambda() {
        deferred = () -> { try { Files.write(path, new byte[0]); } catch (Exception ignored) {} };
    }
    public static void viaHandle() throws Throwable { handle.invokeExact(); }
    public static void viaInit() { Init.value = 42; }
    public static native void viaNative();
    public static void viaReflection() throws Exception { Class.forName("demo.Writer"); }
    // w1220 P5 stage 2: a class whose initializer writes a file. Its instance method runs
    // only on a receiver, so after the initializer; its static method and its `new` run it.
    static final class Lazy {
        static { try { Files.write(path, new byte[0]); } catch (Exception ignored) {} }
        void touch() {}
        static void poke() {}
    }
    static Lazy lazy;
    public static void viaInstance() { lazy.touch(); }
    public static void viaStatic() { Lazy.poke(); }
    public static void viaNew() { new Lazy(); }
    // A final method a subclass inherits: `invokevirtual Derived.inherited` resolves to Base's.
    static class Base { final void inherited() {} }
    static final class Derived extends Base {}
    static Derived derived;
    public static void viaInherited() { derived.inherited(); }
    // w1220 P5 stage 2, exact selections. `super.m()` runs Sup's own body (JVMS 6.5).
    static class Sup {
        void m() {}
        void w() throws Exception { Files.write(path, new byte[0]); }
    }
    static final class Sub extends Sup {
        void m() { super.m(); }
        void w() throws Exception { super.w(); }
    }
    static Sub sub;
    public static void viaSuper() { sub.m(); }
    public static void viaSuperWrite() throws Exception { sub.w(); }
    // Concatenating primitives and strings calls no toString; an object's would.
    static String text;
    static int number;
    static Object thing;
    public static void viaConcat() { text = "n=" + number + text; }
    public static void viaConcatObject() { text = "o=" + thing; }
    // Making a lambda runs no body; running it is interface dispatch.
    public static void runLambda() { deferred.run(); }
    // A finalizer runs later; its class depends on its body.
    @SuppressWarnings("removal")
    static final class Quiet { protected void finalize() {} }
    @SuppressWarnings("removal")
    static final class Loud { protected void finalize() throws Exception { Files.write(path, new byte[0]); } }
    public static void viaQuiet() { new Quiet(); }
    public static void viaLoud() { new Loud(); }
    // A library class from the bundle, pinned by its bytes.
    public static void viaLibrary() { number = lib.Pure.one(); }
}"#,
    )
    .unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(
        root.join("lib/Pure.java"),
        "package lib; public final class Pure { public static int one() { return 1; } }",
    )
    .unwrap();
    let jar = root.join("game.jar");
    let classes = root.join("classes");
    fs::create_dir(&classes).unwrap();
    let modules = Path::new(&std::env::var("JAVA_HOME").expect("JAVA_HOME"))
        .join("lib/modules")
        .display()
        .to_string();
    for (tool, args) in [
        (
            "javac",
            vec![
                "--release",
                "25",
                "-d",
                "classes",
                "Probe.java",
                "lib/Pure.java",
            ],
        ),
        ("jar", vec!["cf", "game.jar", "-C", "classes", "net"]),
        ("jar", vec!["cf", "lib.jar", "-C", "classes", "lib"]),
        (
            "mkdir",
            vec![
                "-p",
                "bundle/META-INF/versions/1",
                "bundle/META-INF/libraries/lib",
            ],
        ),
        ("cp", vec!["game.jar", "bundle/META-INF/versions/1/"]),
        ("cp", vec!["lib.jar", "bundle/META-INF/libraries/lib/"]),
        ("jar", vec!["cf", "bundle.jar", "-C", "bundle", "."]),
        (
            "jimage",
            vec![
                "extract",
                "--dir",
                "jdk",
                "--include",
                "regex:/java.base/java/lang/(Runnable|invoke/LambdaMetafactory|invoke/StringConcatFactory)\\.class",
                &modules,
            ],
        ),
    ] {
        let out = Command::new(tool)
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/game_file_effects.py");
    let out = Command::new("python3")
        .arg("-B")
        .arg(tool)
        .current_dir(root)
        .args(["--server", "bundle.jar", "--jdk", "jdk", "--out", "proofs"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let file = root.join("proofs");
    assert!(
        Proofs::read(file.to_str().unwrap()).is_err(),
        "production must reject foreign bytes"
    );
    let sha = format!("{:x}", Sha256::digest(fs::read(jar).unwrap()));
    let text = fs::read_to_string(&file).unwrap();
    let pins: HashMap<_, _> = text
        .lines()
        .filter_map(|row| row.strip_prefix('!')?.split_once('\t'))
        .map(|(class, sha)| (class.to_owned(), sha.to_owned()))
        .collect();
    let proofs = Proofs::parse(text.as_bytes(), &sha).unwrap();
    Fixture { proofs, pins }
}

/// Dispatches `Probe#name()V` on a fresh bridge whose proofs were activated under `changed`
/// and `digests`, and answers whether the file root is unknown afterwards. The count is
/// always kept, and a following unproven call cannot inherit the previous scope.
fn marks(
    proofs: &Proofs,
    name: &str,
    changed: &[&str],
    digests: &HashMap<String, String>,
    host_only: bool,
) -> bool {
    let member = MethodRef {
        owner: "net/minecraft/Probe".into(),
        name: name.into(),
        descriptor: "()V".into(),
    };
    let routes = Routes::from_table([RouteSpec {
        kind: RouteKind::Static,
        member,
    }])
    .unwrap();
    let route = routes.get(0).unwrap();
    let mut state = State::try_new(StdHost::new(), Facts::default()).unwrap();
    state.backend.host_only = host_only;
    let changed: Vec<String> = changed.iter().map(|s| s.to_string()).collect();
    state.backend.game_effects =
        proofs.activate(&changed, crate::game_file_effects::selection(), digests);
    // w1220 P5 re-check (R-P1-2): the call enters through the route-entry note first, as
    // every boxed, scalar and fast call does. An active proof leaves it to the counted rule
    // (revert: dropping `permits` there marks `clean`).
    state.backend.note_hooked_route_entry(route);
    state.backend.dispatch(route, None, &[], &[]).unwrap();
    assert_eq!(state.host().unknown_host_call_count(), 1, "{name}");
    let marked = state.model_context().file_epoch().0;
    state.backend.game_effects = Default::default();
    state.backend.dispatch(route, None, &[], &[]).unwrap();
    assert!(state.model_context().file_epoch().0);
    marked
}

#[test]
fn game_file_effects_follow_dispatch_and_keep_the_count() {
    let Fixture { proofs, pins } = fixture();
    for host_only in [false, true] {
        for (name, change, expected) in [
            ("virtualWrite", "", true),
            ("interfaceWrite", "", true),
            // w1220 P5 stage 2: making the lambda runs none of its body (revert: blocking
            // every invokedynamic makes this mark); running it is interface dispatch.
            ("viaLambda", "", false),
            ("viaLambda", "java/lang/Runnable", true),
            ("runLambda", "", true),
            ("viaHandle", "", true),
            ("viaInit", "", true),
            ("viaNative", "", true),
            ("viaReflection", "", true),
            ("clean", "", false),
            ("clean", "net/minecraft/Probe$Leaf", true),
            ("clean", "net/minecraft/Probe#clean()V", true),
            ("clean", "net/minecraft/Probe$Leaf#clean", true),
            ("clean", "net/minecraft/Probe$Leaf#clean()V", true),
            ("clean", "net/minecraft/Probe$Leaf#clean(I)V", false),
            ("clean", "net/minecraft/Probe$Leaf#write()V", false),
            ("clean", "net/minecraft/Probe$Leaf#<clinit>()V", true),
            ("clean", "net/minecraft/Probe$Leaf#<init>", true),
            ("clean", "?", true),
            // w1220 P5 stage 2. Revert proofs: giving instance methods their class's
            // initializer again makes `viaInstance` mark; dropping JVMS resolution makes
            // `viaInherited` mark ("unresolved inherited member").
            ("viaInstance", "", false),
            ("viaInstance", "net/minecraft/Probe$Lazy#touch()V", true),
            ("viaStatic", "", true),
            ("viaNew", "", true),
            ("viaInherited", "", false),
            (
                "viaInherited",
                "net/minecraft/Probe$Base#inherited()V",
                true,
            ),
            // Revert proofs, each on its own: leaving super calls unresolved makes `viaSuper`
            // mark; selecting from the symbolic class instead would not change it, but a super
            // body that writes still marks. Blocking every string concatenation makes
            // `viaConcat` mark. `viaConcatObject` marks through `String.valueOf`, which javac
            // 19 and later emits for each object operand before the `invokedynamic`, so the
            // indy's own argument check (no object types) is not reached by any javac-built
            // fixture or by the 26.3 server: it guards older bytecode and has no revert proof
            // here. Blocking every finalizer makes `viaQuiet` mark; ignoring finalizers unmarks
            // `viaLoud`.
            ("viaSuper", "", false),
            ("viaSuper", "net/minecraft/Probe$Sup#m()V", true),
            ("viaSuperWrite", "", true),
            ("viaConcat", "", false),
            ("viaConcatObject", "", true),
            ("viaQuiet", "", false),
            ("viaQuiet", "net/minecraft/Probe$Quiet#finalize()V", true),
            ("viaLoud", "", true),
            ("viaLibrary", "", false),
            ("viaLibrary", "lib/Pure", true),
        ] {
            let changed: Vec<&str> = [change].into_iter().filter(|c| !c.is_empty()).collect();
            assert_eq!(
                marks(&proofs, name, &changed, &pins, host_only),
                expected,
                "{name}, veto={change}, host_only={host_only}"
            );
        }
    }
    // The pins the rows above depend on. Checked after them, so a generator revert that stops
    // pinning a JDK class (blocking every lambda or concatenation) fails on its own row first.
    for class in [
        "lib/Pure",
        "java/lang/Runnable",
        "java/lang/invoke/LambdaMetafactory",
        "java/lang/invoke/StringConcatFactory",
    ] {
        assert!(pins.contains_key(class), "{class} is pinned");
    }
    // A pinned class whose bytes the launch does not have, or has two different copies of
    // (GameClassPins answers ""), vetoes every member that runs it. Revert: ignoring the
    // digests unmarks both.
    let zeros = "0".repeat(64);
    for digest in ["", zeros.as_str()] {
        let mut digests = pins.clone();
        digests.insert("lib/Pure".into(), digest.into());
        assert!(
            marks(&proofs, "viaLibrary", &[], &digests, false),
            "{digest:?}"
        );
        assert!(
            !marks(&proofs, "clean", &[], &digests, false),
            "unrelated members stay"
        );
    }
    let mut digests = pins.clone();
    digests.remove("java/lang/invoke/LambdaMetafactory");
    assert!(marks(&proofs, "viaLambda", &[], &digests, false));
    let selection = crate::game_file_effects::selection();
    let stale = proofs.activate(&[], selection.wrapping_sub(1), &pins);
    assert_eq!(stale.len(), 0);
    let mut config = crate::fabric_config::FabricConfig::default();
    let old = config.cache_key();
    config.game_effects = Some(proofs);
    assert_ne!(old, config.cache_key());
}
