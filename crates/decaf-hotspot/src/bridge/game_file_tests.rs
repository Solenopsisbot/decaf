use super::*;
use crate::game_file_effects::Proofs;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn fixture() -> Proofs {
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
}"#,
    )
    .unwrap();
    let jar = root.join("game.jar");
    let classes = root.join("classes");
    fs::create_dir(&classes).unwrap();
    for (tool, args) in [
        (
            "javac",
            vec!["--release", "25", "-d", "classes", "Probe.java"],
        ),
        ("jar", vec!["cf", "game.jar", "-C", "classes", "."]),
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
        .args(["--server", "game.jar", "--out", "proofs"])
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
    Proofs::parse(&fs::read(file).unwrap(), &sha).unwrap()
}

#[test]
fn game_file_effects_follow_dispatch_and_keep_the_count() {
    let proofs = fixture();
    for host_only in [false, true] {
        for (name, change, marks) in [
            ("virtualWrite", "", true),
            ("interfaceWrite", "", true),
            ("viaLambda", "", true),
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
        ] {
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
            state.backend.game_effects = proofs.activate(
                &if change.is_empty() {
                    vec![]
                } else {
                    vec![change.into()]
                },
                crate::game_file_effects::selection(),
            );
            // w1220 P5 re-check (R-P1-2): the call enters through the route-entry note first,
            // as every boxed, scalar and fast call does. An active proof leaves it to the
            // counted rule (revert: dropping `permits` there marks `clean`).
            state.backend.note_hooked_route_entry(route);
            state.backend.dispatch(route, None, &[], &[]).unwrap();
            assert_eq!(state.host().unknown_host_call_count(), 1, "{name}");
            assert_eq!(
                state.model_context().file_epoch().0,
                marks,
                "{name}, veto={change}, host_only={host_only}"
            );
            // A following unproven call cannot inherit the previous scope.
            state.backend.game_effects = Default::default();
            state.backend.dispatch(route, None, &[], &[]).unwrap();
            assert!(state.model_context().file_epoch().0);
        }
    }
    let selection = crate::game_file_effects::selection();
    let stale = proofs.activate(&[], selection.wrapping_sub(1));
    assert_eq!(stale.len(), 0);
    let mut config = crate::fabric_config::FabricConfig::default();
    let old = config.cache_key();
    config.game_effects = Some(proofs);
    assert_ne!(old, config.cache_key());
}
