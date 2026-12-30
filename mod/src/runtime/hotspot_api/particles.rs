//! `FabricParticleTypes.simple()` and `simple(boolean)`, on either side.
//!
//! In Fabric API 0.168.0 both are `new FabricParticleTypes$1(overrideLimiter)`, an anonymous
//! subclass of `SimpleParticleType` whose constructor only calls its super. In 26.3
//! `SimpleParticleType(boolean)` calls `ParticleType(boolean)`, which stores the flag, and makes two
//! unit codecs over the new object. Nothing else runs, so the answer is a new object of that class.
//!
//! It is given only when no Mixin of the launch can run in those constructors and none targets the
//! two Fabric classes. An `@Invoker` or `@Accessor` on `SimpleParticleType`, which Bookshelf and
//! Lootr have, runs in neither.
use super::HostContext;
use crate::runtime::client_surface::simple_particle;
use crate::runtime::host_ref::{FABRIC_SIMPLE_PARTICLE_TYPE, PARTICLE_TYPE, SIMPLE_PARTICLE_TYPE};
use crate::runtime::{GameMixins, HostKind, HostRef, MethodRef, StdHost, Value};

const FACTORY: &str = "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes";
/// The class of the object `simple` makes.
pub const FABRIC_SIMPLE_PARTICLE: &str = FABRIC_SIMPLE_PARTICLE_TYPE;

/// Whether `handle` is an object `simple` made.
pub fn fabric_simple_particle(handle: &HostRef) -> bool {
    handle.kind() == HostKind::ParticleType && handle.key().starts_with("simple/")
}

/// The flag a call of `simple` passes on, or `None` for another member.
fn limiter(r: &MethodRef, args: &[Value]) -> Option<bool> {
    if r.owner != FACTORY || r.name != "simple" {
        return None;
    }
    match (r.descriptor.as_str(), args) {
        ("()Lnet/minecraft/core/particles/SimpleParticleType;", []) => Some(false),
        ("(Z)Lnet/minecraft/core/particles/SimpleParticleType;", [Value::Int(flag)]) => {
            Some(*flag != 0)
        }
        _ => None,
    }
}

impl HostContext<'_, '_> {
    /// The new object that `FabricParticleTypes.simple` makes. `None` leaves the call to its route.
    pub fn new_fabric_simple_particle(&mut self, r: &MethodRef, args: &[Value]) -> Option<Value> {
        let limiter = limiter(r, args)?;
        let open = open(self.runtime.host, &|class| {
            self.runtime.proof_mixins_targeting(class).is_empty()
        });
        open.then(|| simple_particle(&mut self.runtime.host.client.registrations, limiter))
    }
}

/// Game methods checked by [`open`] (verified against 26.3 bytecode).
#[cfg(test)]
pub(crate) const GATE_METHODS: &[(&str, &str, &str)] = &[
    (PARTICLE_TYPE, "<init>", "(Z)V"),
    (PARTICLE_TYPE, "getOverrideLimiter", "()Z"),
    (
        PARTICLE_TYPE,
        "codec",
        "()Lcom/mojang/serialization/MapCodec;",
    ),
    (
        PARTICLE_TYPE,
        "streamCodec",
        "()Lnet/minecraft/network/codec/StreamCodec;",
    ),
    (SIMPLE_PARTICLE_TYPE, "<init>", "(Z)V"),
    (
        SIMPLE_PARTICLE_TYPE,
        "codec",
        "()Lcom/mojang/serialization/MapCodec;",
    ),
    (
        SIMPLE_PARTICLE_TYPE,
        "streamCodec",
        "()Lnet/minecraft/network/codec/StreamCodec;",
    ),
    (
        SIMPLE_PARTICLE_TYPE,
        "getType",
        "()Lnet/minecraft/core/particles/SimpleParticleType;",
    ),
    (
        SIMPLE_PARTICLE_TYPE,
        "getType",
        "()Lnet/minecraft/core/particles/ParticleType;",
    ),
];

/// Game fields checked by [`open`] (verified against 26.3 bytecode).
pub(crate) const GATE_FIELDS: &[(&str, &str, &str)] = &[
    (PARTICLE_TYPE, "overrideLimiter", "Z"),
    (
        SIMPLE_PARTICLE_TYPE,
        "codec",
        "Lcom/mojang/serialization/MapCodec;",
    ),
    (
        SIMPLE_PARTICLE_TYPE,
        "streamCodec",
        "Lnet/minecraft/network/codec/StreamCodec;",
    ),
];

/// `unmixed` is the runtime's own index, which is all there is when no launch handed a selection
/// over.
fn open(host: &StdHost, unmixed: &dyn Fn(&str) -> bool) -> bool {
    const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
    const MAP_CODEC: &str = "com/mojang/serialization/MapCodec";
    let untouched = [FACTORY, FABRIC_SIMPLE_PARTICLE, STREAM_CODEC, MAP_CODEC];
    let built = [PARTICLE_TYPE, SIMPLE_PARTICLE_TYPE];
    // `None` while the selection is pending, incomplete for the class, or no longer the one read.
    if !untouched
        .iter()
        .all(|class| host.possible_mixins(class).is_some_and(<[_]>::is_empty))
    {
        return false;
    }
    if !matches!(host.game_mixins(), GameMixins::Selected(_)) {
        return untouched.iter().chain(&built).all(|class| unmixed(class));
    }
    let none = |_: &str| false;
    built.iter().all(|class| {
        host.target_unedited(class)
            && host.game_method_untouched(class, "<init>", "(Z)V", &none)
            && host.game_method_untouched(class, "getOverrideLimiter", "()Z", &none)
            && host.game_method_untouched(
                class,
                "codec",
                "()Lcom/mojang/serialization/MapCodec;",
                &none,
            )
            && host.game_method_untouched(
                class,
                "streamCodec",
                "()Lnet/minecraft/network/codec/StreamCodec;",
                &none,
            )
            && host.game_method_untouched(
                class,
                "getType",
                "()Lnet/minecraft/core/particles/SimpleParticleType;",
                &none,
            )
            && host.game_method_untouched(
                class,
                "getType",
                "()Lnet/minecraft/core/particles/ParticleType;",
                &none,
            )
            && host.possible_mixins(class).is_some_and(|mixins| {
                mixins.iter().all(|m| {
                    m.summary.opaque.is_none()
                        && m.summary.interfaces.is_empty()
                        && m.initializers
                            .instance
                            .as_ref()
                            .is_some_and(|stores| stores.is_empty())
                        && m.initializers
                            .class
                            .as_ref()
                            .is_some_and(|stores| stores.is_empty())
                })
            })
    }) && GATE_FIELDS
        .iter()
        .all(|&(owner, name, descriptor)| host.game_field_untouched(owner, name, descriptor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, LaunchMixinDecisions, SelectedRow, Selection, Supplied};
    use std::collections::{BTreeMap, BTreeSet};

    fn simple(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: FACTORY.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    const NONE: &str = "()Lnet/minecraft/core/particles/SimpleParticleType;";
    const FLAG: &str = "(Z)Lnet/minecraft/core/particles/SimpleParticleType;";

    #[test]
    fn each_object_is_its_own_and_of_fabrics_class() {
        let mut state = Default::default();
        let made: Vec<_> = [false, false, true]
            .into_iter()
            .map(|limiter| match simple_particle(&mut state, limiter) {
                Value::Host(handle) => handle,
                other => panic!("{other:?}"),
            })
            .collect();
        for (i, handle) in made.iter().enumerate() {
            assert!(fabric_simple_particle(handle));
            assert_eq!(handle.class(), Some(FABRIC_SIMPLE_PARTICLE));
            for (j, other) in made.iter().enumerate() {
                assert_eq!(handle.same_object(other), Some(i == j));
            }
        }
    }

    #[test]
    fn only_the_two_overloads_are_read() {
        assert_eq!(limiter(&simple("simple", NONE), &[]), Some(false));
        for (flag, set) in [(0, false), (1, true)] {
            let r = simple("simple", FLAG);
            assert_eq!(limiter(&r, &[Value::Int(flag)]), Some(set));
        }
        for (name, descriptor, args) in [
            ("complex", NONE, vec![]),
            ("simple", NONE, vec![Value::Int(0)]),
            ("simple", FLAG, vec![]),
            ("simple", FLAG, vec![Value::Ref(None)]),
            ("simple", "()V", vec![]),
        ] {
            assert_eq!(
                limiter(&simple(name, descriptor), &args),
                None,
                "{name}{descriptor}"
            );
        }
        let mut other = simple("simple", NONE);
        other.owner = "demo/FabricParticleTypes".into();
        assert_eq!(limiter(&other, &[]), None);
    }

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/core/particles/ParticleType.java",
            "package net.minecraft.core.particles; public class ParticleType { protected ParticleType(boolean b) {} }",
        ),
        (
            "net/minecraft/core/particles/SimpleParticleType.java",
            "package net.minecraft.core.particles; public class SimpleParticleType extends ParticleType { protected SimpleParticleType(boolean b) { super(b); } }",
        ),
        (
            "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes.java",
            r#"package net.fabricmc.fabric.api.particle.v1;
            public class FabricParticleTypes {
                static Object simple() { return new net.minecraft.core.particles.SimpleParticleType(false) {}; }
            }"#,
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.core.particles.*;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.gen.Invoker;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
            @Mixin(SimpleParticleType.class) interface Opens {
                @Invoker("<init>") static SimpleParticleType make(boolean b) { throw new AssertionError(); }
            }
            @Mixin(SimpleParticleType.class) class Builds {
                @Inject(method = "<init>", at = @At("RETURN")) private void built(boolean b, CallbackInfo ci) {}
            }
            @Mixin(ParticleType.class) class BuildsBase {
                @Inject(method = "<init>", at = @At("RETURN")) private void built(boolean b, CallbackInfo ci) {}
            }
            @Mixin(net.fabricmc.fabric.api.particle.v1.FabricParticleTypes.class) class OnFactory {}
            @Mixin(targets = "net.fabricmc.fabric.api.particle.v1.FabricParticleTypes$1") class OnMade {}"#,
        ),
    ];

    /// A launch that supplies `files` and applied each `(mixin, target)`.
    fn launch(files: &BTreeMap<String, Vec<u8>>, selected: &[(&str, &str)]) -> StdHost {
        let mods: BTreeMap<String, ClassFile> = files
            .iter()
            .filter(|(name, _)| name.starts_with("demo/"))
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let mut by_mixin = BTreeMap::<String, BTreeSet<String>>::new();
        for &(mixin, target) in selected {
            by_mixin
                .entry(mixin.into())
                .or_default()
                .insert(target.into());
        }
        let listed = by_mixin
            .iter()
            .map(|(mixin, targets)| SelectedRow {
                mod_id: "demo".into(),
                mixin: mixin.clone(),
                targets: targets.iter().cloned().collect(),
            })
            .collect();
        let rows: Vec<_> = selected
            .iter()
            .map(|(mixin, target)| format!("{mixin}\t1\t{target}"))
            .collect();
        let lookup = |name: &str| mods.get(name);
        let mut selection = Selection::build(&by_mixin, listed, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    #[test]
    fn a_mixin_that_may_run_in_the_constructors_closes_it() {
        let Some(files) = javac("fabric-particles", SOURCES) else {
            return;
        };
        let asked = |_: &str| -> bool { panic!("a selection was handed over") };
        let opens = ("demo/Opens", SIMPLE_PARTICLE_TYPE);
        assert!(open(&launch(&files, &[]), &asked));
        assert!(open(&launch(&files, &[opens]), &asked));
        for bad in [
            ("demo/Builds", SIMPLE_PARTICLE_TYPE),
            ("demo/BuildsBase", PARTICLE_TYPE),
            ("demo/OnFactory", FACTORY),
            ("demo/OnMade", FABRIC_SIMPLE_PARTICLE),
        ] {
            assert!(!open(&launch(&files, &[opens, bad]), &asked), "{bad:?}");
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!open(&pending, &asked));
    }

    #[test]
    fn without_a_selection_the_runtimes_index_decides() {
        let host = StdHost::new();
        assert!(open(&host, &|_| true));
        for class in [
            FACTORY,
            FABRIC_SIMPLE_PARTICLE,
            PARTICLE_TYPE,
            SIMPLE_PARTICLE_TYPE,
        ] {
            assert!(!open(&host, &|asked| asked != class), "{class}");
        }
    }

    #[test]
    fn b7_fabric_simple_particle_refuses_mixin_initializers_and_codec_overrides() {
        const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
        const MAP_CODEC: &str = "com/mojang/serialization/MapCodec";
        let extra = [(
            "demo/B7Mixins.java",
            r#"package demo;
                import net.minecraft.core.particles.*;
                import org.spongepowered.asm.mixin.Mixin;
                import org.spongepowered.asm.mixin.injection.*;
                import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
                class SideEffect { static Object ping() { return null; } }
                @Mixin(ParticleType.class) class FieldInit {
                    private final Object demo$x = SideEffect.ping();
                }
                @Mixin(SimpleParticleType.class) class StaticInit {
                    private static final Object demo$s = SideEffect.ping();
                }
                @Mixin(ParticleType.class) class OverrideLimiter {
                    public boolean getOverrideLimiter() { return true; }
                }
                @Mixin(targets = "net.minecraft.network.codec.StreamCodec") class StreamEdit {
                    @Inject(method = "unit", at = @At("HEAD")) private static void h(CallbackInfo ci) {}
                }
                @Mixin(targets = "com.mojang.serialization.MapCodec") class MapEdit {
                    @Inject(method = "unit", at = @At("HEAD")) private static void h(CallbackInfo ci) {}
                }"#,
        )];
        let mut all = SOURCES.to_vec();
        all.extend(extra);
        let Some(files) = javac("fabric-particles-b7", &all) else {
            return;
        };
        let asked = |_: &str| -> bool { panic!("selection handed over") };
        let opens = ("demo/Opens", SIMPLE_PARTICLE_TYPE);
        // Negative twin: pure @Invoker on SimpleParticleType keeps open() == true.
        assert!(open(&launch(&files, &[opens]), &asked));
        // Offending cases: non-inert field initializer, non-inert static initializer,
        // overrideLimiter override, and StreamCodec/MapCodec Mixins must close open().
        for bad in [
            ("demo/FieldInit", PARTICLE_TYPE),
            ("demo/StaticInit", SIMPLE_PARTICLE_TYPE),
            ("demo/OverrideLimiter", PARTICLE_TYPE),
            ("demo/StreamEdit", STREAM_CODEC),
            ("demo/MapEdit", MAP_CODEC),
        ] {
            assert!(!open(&launch(&files, &[opens, bad]), &asked), "{bad:?}");
        }
    }

    #[test]
    fn bf1_fabric_simple_particle_refuses_get_override_limiter_and_field_mutations() {
        let extra = [
            (
                "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
                "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> { public void setReturnValue(R value) {} }",
            ),
            (
                "demo/Bf1Mixins.java",
                r#"package demo;
                import net.minecraft.core.particles.*;
                import org.spongepowered.asm.mixin.Mixin;
                import org.spongepowered.asm.mixin.Mutable;
                import org.spongepowered.asm.mixin.gen.Accessor;
                import org.spongepowered.asm.mixin.injection.*;
                import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
                @Mixin(ParticleType.class) class OverrideGetLimiter {
                    public boolean getOverrideLimiter() { return true; }
                }
                @Mixin(ParticleType.class) class InjectGetLimiter {
                    @Inject(method = "getOverrideLimiter", at = @At("HEAD"), cancellable = true)
                    private void h(CallbackInfoReturnable<Boolean> cir) { cir.setReturnValue(true); }
                }
                @Mixin(ParticleType.class) interface MutateLimiterField {
                    @Mutable @Accessor("overrideLimiter") void setOverrideLimiter(boolean b);
                }"#,
            ),
        ];
        let mut all = SOURCES.to_vec();
        all.extend(extra);
        let Some(files) = javac("fabric-particles-bf1", &all) else {
            return;
        };
        let asked = |_: &str| -> bool { panic!("selection handed over") };
        let opens = ("demo/Opens", SIMPLE_PARTICLE_TYPE);
        assert!(open(&launch(&files, &[opens]), &asked));
        for bad in [
            ("demo/OverrideGetLimiter", PARTICLE_TYPE),
            ("demo/InjectGetLimiter", PARTICLE_TYPE),
            ("demo/MutateLimiterField", PARTICLE_TYPE),
        ] {
            assert!(!open(&launch(&files, &[opens, bad]), &asked), "{bad:?}");
        }
    }
}
