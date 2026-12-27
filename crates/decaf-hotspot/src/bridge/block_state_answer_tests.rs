//! P3 follow-up: a pack Mixin that changes `BlockState.getBlock`, `isAir` or
//! `Block.defaultBlockState` makes the bridge count the call, on the handles
//! the host answers from a block id. No JVM: the calls go through the bridge's own dispatch.
use super::{Fail, HostKind, HostRef, MethodRef, RouteKind, RouteSpec, State, Value};
use crate::facts::Facts;
use horizon_native_java::{NativeJar, StdHost};
use std::io::Write as _;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use zip::{ZipWriter, write::SimpleFileOptions};

const STUBS: &[(&str, &str)] = &[
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; public @interface Mixin { Class<?>[] value(); }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/At.java",
        "package org.spongepowered.asm.mixin.injection; public @interface At { String value(); }",
    ),
    // RUNTIME: Mixin's member annotations are, and the reader reads visible ones.
    (
        "org/spongepowered/asm/mixin/injection/Inject.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Inject { String[] method(); At[] at(); boolean cancellable() default false; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
        "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> { public void setReturnValue(R r) {} }",
    ),
    (
        "net/minecraft/world/level/block/state/BlockBehaviour.java",
        "package net.minecraft.world.level.block.state; public class BlockBehaviour { public static class BlockStateBase {} }",
    ),
    (
        "net/minecraft/world/level/block/Block.java",
        "package net.minecraft.world.level.block; public class Block {}",
    ),
];

/// A mod jar with one Mixin on `target`, whose cancellable handler on `method`
/// returns null or false.
fn mixin_jar(dir: &Path, target: &str, method: &str) -> NativeJar {
    let probe = format!(
        "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
         import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable; \
         @Mixin(net.minecraft.world.level.block.{target}.class) \
         public abstract class Probe {{ \
           @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) \
           private void h(CallbackInfoReturnable<Object> cir) {{ cir.setReturnValue(null); }} }}"
    );
    let mut command = Command::new("javac");
    command.args(["--release", "17", "-d"]).arg(dir.join("out"));
    for (path, text) in STUBS.iter().copied().chain([("demo/Probe.java", &*probe)]) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        command.arg(path);
    }
    assert!(command.status().unwrap().success());
    let class = std::fs::read(dir.join("out/demo/Probe.class")).unwrap();
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in [
        ("demo/Probe.class", &class[..]),
        (
            "demo.mixins.json",
            br#"{"package":"demo","mixins":["Probe"]}"#,
        ),
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
        ),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn a_mixin_on_a_block_state_answer_counts_it() {
    let block = "Lnet/minecraft/world/level/block/Block;";
    for (hooked, count_block, count_air) in [
        ("getBlock", true, false),
        ("isAir", false, true),
        // A Mixin on the same class that changes neither answer.
        ("getMapColor", false, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut host = StdHost::with_counted_history();
        host.link_jar(
            "demo",
            &mixin_jar(dir.path(), "state.BlockBehaviour.BlockStateBase", hooked),
        )
        .unwrap();
        let spec = |name: &str, descriptor: String| RouteSpec {
            kind: RouteKind::Virtual,
            member: MethodRef {
                owner: "net/minecraft/world/level/block/state/BlockState".into(),
                name: name.into(),
                descriptor,
            },
        };
        let mut state = State::new(host, Facts::default())
            .with_routes([
                spec("getBlock", format!("(){block}")),
                spec("isAir", "()Z".into()),
            ])
            .unwrap();
        state.ensure_models_bound().unwrap();
        for prefix in ["game/block-state/", "game/default-block-state/"] {
            let receiver = Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                format!("{prefix}minecraft:stone"),
            ));
            for (id, counts, answer) in [
                (
                    0,
                    count_block,
                    Value::Host(HostRef::new(
                        HostKind::GameRegistryObject,
                        "game/block/minecraft:stone",
                    )),
                ),
                (1, count_air, Value::Int(0)),
            ] {
                let route = Arc::clone(state.route(id).unwrap());
                let before = state.host().unknown_host_call_count();
                let got = state.backend.dispatch(&route, Some(&receiver), &[], &[]);
                let counted = state.host().unknown_host_call_count() - before;
                let site = format!("{hooked}: {} on {prefix}", route.member.name);
                if counts {
                    assert!(matches!(got, Err(Fail::Counted)), "{site}: {got:?}");
                    assert_eq!(counted, 1, "{site}");
                } else {
                    assert_eq!(got.unwrap(), answer, "{site}");
                    assert_eq!(counted, 0, "{site}");
                }
            }
        }
    }
}

#[test]
fn a_mixin_on_a_blocks_default_state_counts_it() {
    let state_desc = "()Lnet/minecraft/world/level/block/state/BlockState;";
    for (hooked, counts) in [("defaultBlockState", true), ("playerDestroy", false)] {
        let dir = tempfile::tempdir().unwrap();
        let mut host = StdHost::with_counted_history();
        host.link_jar("demo", &mixin_jar(dir.path(), "Block", hooked))
            .unwrap();
        let mut state = State::new(host, Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::Virtual,
                member: MethodRef {
                    owner: "net/minecraft/world/level/block/Block".into(),
                    name: "defaultBlockState".into(),
                    descriptor: state_desc.into(),
                },
            }])
            .unwrap();
        state.ensure_models_bound().unwrap();
        let block = Value::Host(HostRef::new(
            HostKind::GameRegistryObject,
            "game/block/minecraft:white_wool",
        ));
        let route = Arc::clone(state.route(0).unwrap());
        let before = state.host().unknown_host_call_count();
        let got = state.backend.dispatch(&route, Some(&block), &[], &[]);
        let counted = state.host().unknown_host_call_count() - before;
        assert_eq!(counted, usize::from(counts), "{hooked}");
        if counts {
            assert!(matches!(got, Err(Fail::Counted)), "{hooked}: {got:?}");
        } else {
            let default = Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                "game/default-block-state/minecraft:white_wool",
            ));
            assert_eq!(got.unwrap(), default, "{hooked}");
        }
    }
}

/// LostCities sets a side of a vine's default state. The answer crosses as the `BlockState`
/// it is, although `setValue` declares `Object`. Without the pinned release's facts, or on a
/// block whose states are not known, the call keeps its counted route.
#[test]
fn a_vine_side_crosses_as_a_block_state() {
    let set = "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)Ljava/lang/Object;";
    let mut state = State::new(StdHost::with_counted_history(), Facts::default())
        .with_routes([RouteSpec {
            kind: RouteKind::Virtual,
            member: MethodRef {
                owner: "net/minecraft/world/level/block/state/BlockState".into(),
                name: "setValue".into(),
                descriptor: set.into(),
            },
        }])
        .unwrap();
    state.ensure_models_bound().unwrap();
    let object = |key: &str| Value::Host(HostRef::new(HostKind::GameRegistryObject, key));
    let vine = object("game/default-block-state/minecraft:vine");
    let args = [
        Value::Host(HostRef::new(HostKind::BlockStateProperty, "WEST")),
        Value::Boxed(horizon_native_java::Boxed::Boolean(true)),
    ];
    let route = Arc::clone(state.route(0).unwrap());
    let calls = state.backend.host_calls;
    assert_eq!(state.vanilla_state_set(&route, &vine, &args), None);
    let stone = object("game/default-block-state/minecraft:stone");
    assert_eq!(
        state
            .backend
            .vanilla_state_set(&route.member, &stone, &args),
        None
    );
    assert_eq!(state.backend.host_calls, calls);
    let (answer, ty) = state
        .backend
        .vanilla_state_set(&route.member, &vine, &args)
        .unwrap();
    assert_eq!(
        answer,
        object(
            "game/block-state/minecraft:vine[east=false,north=false,south=false,up=false,west=true]"
        )
    );
    assert_eq!(&*ty, "Lnet/minecraft/world/level/block/state/BlockState;");
    assert_eq!(state.backend.host_calls, calls + 1);
    assert_eq!(state.host().unknown_host_call_count(), 0);
}
