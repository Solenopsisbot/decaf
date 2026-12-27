//! The Mixins on `Vec3`, `Util` and `UUIDUtil` that leave some entity builder calls alone.
//!
//! Read with `javap -c -p` from `server-26.3.jar`. `EntityType$Builder.<init>` builds the default
//! dimensions, and with them a full `EntityAttachments`. That path runs `Util.makeEnumMap` and
//! the initializers of `Vec3` and `Util`, reads `Vec3.ZERO` and calls `new Vec3(DDD)`. It calls no
//! other method of either class and reads no coordinate. The same holds for the calls that make
//! dimensions or an attachment point from floats ([`helper_call`]).
//!
//! A cold `MobCategory`, the argument of both factories, runs `UUIDUtil.<clinit>` by way of
//! `ExtraCodecs`. That is only asked about when `MobCategory` has a Mixin itself.
//!
//! `Util.<clinit>` makes three executors and starts no thread. It also runs `Mth.clamp` with
//! `Mth.<clinit>`, and the constructor of `TracingExecutor`. The pack has Mixins on those two
//! classes as well, so the proof for `Util` covers them.
//!
//! [`PINS`] lists every Mixin the proof knows, by the SHA-256 of its file. Each was read, and all
//! 32 sets of the ones on `Vec3` and `Util` were woven by sponge-mixin 0.17.5 and run, with and
//! without the ones on `TracingExecutor` and `Mth`. Both factories left the same builder as
//! vanilla in each. So a config plugin's vote does not matter here: a class may have any part of
//! the listed Mixins. It may not have another one, and the launch has to know every Mixin that
//! can be there ([`StdHost::possible_mixins`]).
//!
//! This proves no other answer. Cicada's `fromVector3d` writes the coordinates of the vector it
//! is called on, which may be `Vec3.ZERO`, so whatever reads a coordinate still counts.
use crate::runtime::entity_builder::{
    ENTITY_BUILDER, ENTITY_DIMENSIONS, UTIL, VEC3, boxed_factory, entity_companions,
};
use crate::runtime::graph_mixins::digest;
use crate::runtime::mixin_handlers::MixinSummary;
use crate::runtime::{GameMixins, MethodRef, Selection, StdHost};
use std::sync::Arc;

const TRACING_EXECUTOR: &str = "net/minecraft/TracingExecutor";
const MTH: &str = "net/minecraft/util/Mth";
const UUID_UTIL: &str = "net/minecraft/core/UUIDUtil";

/// The calls beside the two factories that use `Vec3` and `Util` in the same way: they make
/// dimensions with default attachments, or one point from floats. The overloads that take a
/// `Vec3`, `EntityDimensions.scale` and `withAttachments` can read a coordinate later or depend
/// on what the caller made, and `build` needs far more classes. Those have no proof.
fn float_call(r: &MethodRef) -> bool {
    let Some((params, result)) = r.descriptor.split_once(')') else {
        return false;
    };
    result
        .strip_prefix('L')
        .and_then(|name| name.strip_suffix(';'))
        == Some(r.owner.as_str())
        && match r.owner.as_str() {
            ENTITY_BUILDER => matches!(
                (r.name.as_str(), params),
                ("sized", "(FF")
                    | ("ridingOffset" | "nameTagOffset", "(F")
                    | ("passengerAttachments", "([F")
                    | (
                        "attach",
                        "(Lnet/minecraft/world/entity/EntityAttachment;FFF"
                    )
            ),
            ENTITY_DIMENSIONS => matches!((r.name.as_str(), params), ("scalable" | "fixed", "(FF")),
            _ => false,
        }
}

/// Whether a proof for `owner` can clear it for `r`.
fn helper_call(r: &MethodRef, owner: &str) -> bool {
    if owner == UUID_UTIL {
        return boxed_factory(r);
    }
    (boxed_factory(r) || float_call(r)) && entity_companions(r).contains(&owner)
}

/// Each class this proof can clear, with the classes whose Mixins it has to know: its own,
/// and those its initializer runs that the pack also edits.
const COVERED: &[(&str, &[&str])] = &[
    (VEC3, &[VEC3]),
    (UTIL, &[UTIL, TRACING_EXECUTOR, MTH]),
    (UUID_UTIL, &[UUID_UTIL]),
];

/// What else each initializer runs. No Mixin or class tweak may reach these.
const INITIALIZED: &[(&str, &[&str])] = &[
    (
        VEC3,
        &[
            "net/minecraft/core/Position",
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
            "com/mojang/serialization/Codec",
            "com/mojang/serialization/codecs/PrimitiveCodec",
        ],
    ),
    (
        UTIL,
        &[
            "net/minecraft/util/Util$1",
            "net/minecraft/util/TimeSource",
            "net/minecraft/util/TimeSource$NanoTimeSource",
            "com/mojang/logging/LogUtils",
        ],
    ),
    (
        UUID_UTIL,
        &[
            "net/minecraft/core/UUIDUtil$1",
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/StreamEncoder",
            "net/minecraft/network/codec/StreamDecoder",
            "com/mojang/serialization/Codec",
            "com/mojang/serialization/codecs/PrimitiveCodec",
        ],
    ),
];

/// A file by its name and SHA-256.
type Pinned = (&'static str, &'static str);

/// One Mixin the proof knows.
#[derive(Debug)]
pub struct Pin {
    /// Internal names.
    pub target: &'static str,
    pub mixin: &'static str,
    pub sha256: &'static str,
    /// The interfaces it adds. None may have a parent, or an initializer that a default method
    /// makes the target run.
    declared: &'static [&'static str],
    /// The mod classes that its code on this path runs, or that its config plugin's hooks run.
    used: &'static [Pinned],
    /// The refmap of its config. `None`: the config maps no name.
    pub refmap: Option<Pinned>,
    /// A field that needs a mod's access widener, or the initializer throws.
    opened: Option<&'static str>,
}

/// `getMixins` and `getRefMapperConfig` answer null and the hooks only return. Both C2ME plugins
/// below inherit that.
const C2ME_PLUGIN: Pinned = (
    "com/ishland/c2me/base/common/ModuleMixinPlugin",
    "d4c8f31d4fba90a52962fb0e570e0eb585eebd4cc6ad1da5d2913943d687b585",
);

/// `ModernFixMixinPlugin.postApply` hands every target to the platform's `applyASMTransformers`.
/// The one for Fabric only returns.
const MODERNFIX_HOOKS: [Pinned; 3] = [
    (
        "org/embeddedt/modernfix/platform/ModernFixPlatformHooks",
        "36d906c36bb18541d78be8edf91e888fe8a65dd678aee7506e3be993db5e7eec",
    ),
    (
        "org/embeddedt/modernfix/platform/PlatformHookLoader",
        "5eba522e5c0f3f95af4e70a51202f28a5610576fd293f8024062c129500c8a9e",
    ),
    (
        "org/embeddedt/modernfix/platform/fabric/ModernFixPlatformHooksImpl",
        "4f1549a5d597c552ee1f9add097ed90bf8f220f81fb224d4b5e212b254656275",
    ),
];

/// It maps `forName` of the Mixin on `TracingExecutor` to the same method, and names nothing of
/// the one on `Util`.
const DISTANT_HORIZONS_REFMAP: Pinned = (
    "DistantHorizons.fabric.mixins-refmap.json",
    "f4b996acdfa3d0fd6221526be63a78ebe9667dd6d41c2b5a1592691559124f75",
);

const PINS: &[Pin] = &[
    // Cicada 0.15.3. Removes `final` from the coordinates and adds two methods. Its interface
    // has two default methods and no initializer.
    Pin {
        target: VEC3,
        mixin: "nl/enjarai/cicada/mixin/Vec3dMixin",
        sha256: "ca9533dc260b7ca54fc1043cabb7acfb59f3d8e1414916306c17e84b8e7effb5",
        declared: &["nl/enjarai/cicada/util/duck/ConvertibleVec3d"],
        used: &[(
            "nl/enjarai/cicada/util/duck/ConvertibleVec3d",
            "54faa217fc92168e7e08ba7d866fbfd16565849d9cf7e7ba28bd04e239be2edb",
        )],
        refmap: None,
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. Replaces `sequence`, `sequenceFailFast` and
    // `sequenceFailFastAndCancel`.
    Pin {
        target: UTIL,
        mixin: "com/ishland/c2me/opts/allocs/mixin/MixinUtil",
        sha256: "24487741201b0a35775bba6fdcaae72fb91b68db79ca4d14fdbbc69a45a1d396",
        declared: &[],
        used: &[C2ME_PLUGIN],
        refmap: None,
        opened: None,
    },
    // Distant Horizons 3.4.0. Empty.
    Pin {
        target: UTIL,
        mixin: "com/seibel/distanthorizons/fabric/mixins/server/MixinUtilBackgroundThread",
        sha256: "8d6e49c1243fc71db1a0bb28b19e4e9ef8077e4b34a61780199d1dbd4952ed7b",
        declared: &[],
        used: &[],
        refmap: Some(DISTANT_HORIZONS_REFMAP),
        opened: None,
    },
    // ModernFix 5.27.21, off by default. The initializer ends by storing another executor. Its
    // constructor makes a single thread pool, which starts no thread before the first task.
    Pin {
        target: UTIL,
        mixin: "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin",
        sha256: "567095dcbcd97d169db7059ce1e192c086ca5c11b8cbc50842fbb2764c00220b",
        declared: &[],
        used: &[
            (
                "org/embeddedt/modernfix/util/SingleThreadedWorkerService",
                "2c3c7d85e9d61259c7e32a296019f0ad07a2a81f763a87f5edb9f79c6890ce4b",
            ),
            MODERNFIX_HOOKS[0],
            MODERNFIX_HOOKS[1],
            MODERNFIX_HOOKS[2],
        ],
        refmap: None,
        opened: None,
    },
    // ModernFix 5.27.21. Wraps the thread factory given to `ForkJoinPool`. The wrapper runs when
    // the pool makes a thread.
    Pin {
        target: UTIL,
        mixin: "org/embeddedt/modernfix/common/mixin/perf/thread_priorities/UtilMixin",
        sha256: "bd1d6deb78ed53bcc59253dee0faacfa6883ede62ff388e702c3f7db7dba6f85",
        declared: &[],
        used: &MODERNFIX_HOOKS,
        refmap: None,
        opened: None,
    },
    // Distant Horizons 3.4.0. A hook on `forName`, which the initializer does not call.
    Pin {
        target: TRACING_EXECUTOR,
        mixin: "com/seibel/distanthorizons/fabric/mixins/server/MixinTracingExecutor",
        sha256: "175ec53847cbd6bd92c2325af4c7a7dd37a051d5641eb490840790897820c76d",
        declared: &[],
        used: &[],
        refmap: Some(DISTANT_HORIZONS_REFMAP),
        opened: None,
    },
    // C2ME 0.4.2-alpha.0.126. An interface with one static `@Invoker`.
    Pin {
        target: TRACING_EXECUTOR,
        mixin: "com/ishland/c2me/base/mixin/access/INameableExecutor",
        sha256: "8be5e83bce6e6b4c2ee3b7ba7454b972e0f2910262e2e6b030550fa63889959c",
        declared: &[],
        used: &[C2ME_PLUGIN],
        refmap: None,
        opened: None,
    },
    // Lithium 0.26.5. Replaces `sin` and `cos`. `Mth.<clinit>` ends by running
    // `CompactSineLUT.<clinit>`, which reads the private `Mth.SIN` and throws an
    // `IllegalAccessError` unless `lithium.accesswidener` opened it.
    Pin {
        target: MTH,
        mixin: "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin",
        sha256: "89b2f92aef78dabf906e5638845c12724978d2486840e13b143c513dc4a5da65",
        declared: &[],
        used: &[(
            "net/caffeinemc/mods/lithium/common/util/math/CompactSineLUT",
            "4a04cba5577ff05dad4e367909ae6032d95b6192d8ff8f22251295449ddef619",
        )],
        refmap: None,
        opened: Some("net/minecraft/util/Mth#SIN:[F"),
    },
    // mcwifipnp 2.1.4. A cancellable hook on `createOfflinePlayerUUID`, which the initializer
    // does not call.
    Pin {
        target: UUID_UTIL,
        mixin: "io/github/satxm/mcwifipnp/mixin/MixinUUIDUtil",
        sha256: "cf055b2f4b6ccf04d2205def3e570fc821cc4fcd8118c29caf3fd131830b19f4",
        declared: &[],
        used: &[],
        refmap: None,
        opened: None,
    },
];

/// Evidence for one class that a call of [`helper_call`] runs. The bridge must also check the live
/// configs, plugins, refmaps, widened fields and loader bytes before dispatching.
#[derive(Debug)]
pub struct HelperEdit {
    generation: u64,
    selection: Arc<Selection>,
    owner: &'static str,
    /// Each covered class with every Mixin that may be on it.
    edited: Vec<(&'static str, Vec<&'static Pin>)>,
    /// The covered classes with none.
    untouched: Vec<&'static str>,
}

impl HelperEdit {
    /// The class this clears.
    pub fn owner(&self) -> &'static str {
        self.owner
    }

    pub fn edited(&self) -> impl Iterator<Item = (&'static str, &[&'static Pin])> {
        self.edited
            .iter()
            .map(|(target, pins)| (*target, pins.as_slice()))
    }

    fn pins(&self) -> impl Iterator<Item = &'static Pin> {
        self.edited.iter().flat_map(|(_, pins)| pins).copied()
    }

    /// Classes that no Mixin or class tweak may reach.
    pub fn dependencies(&self) -> impl Iterator<Item = &'static str> {
        INITIALIZED
            .iter()
            .filter(move |(owner, _)| *owner == self.owner)
            .flat_map(|(_, classes)| *classes)
            .chain(&self.untouched)
            .copied()
            .chain(self.used().map(|(class, _)| class))
    }

    /// The mod classes the proof read, by internal name, with their SHA-256.
    pub fn used(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        self.pins().flat_map(|pin| pin.used).copied()
    }

    /// Fields an access widener has to open, as `owner#name:descriptor`.
    pub fn opened(&self) -> impl Iterator<Item = &'static str> {
        self.pins().filter_map(|pin| pin.opened)
    }

    /// Whether the launch still has the Mixins this was made from.
    pub(crate) fn current(&self, host: &StdHost, r: &MethodRef) -> bool {
        helper_call(r, self.owner)
            && self.generation == host.launch_mixin_generation()
            && matches!(host.game_mixins(), GameMixins::Selected(s)
                if Arc::ptr_eq(s, &self.selection))
            && self.edited.iter().all(|(target, pins)| {
                host.possible_mixins(target)
                    .is_some_and(|edits| edits.len() == pins.len())
            })
            && self
                .untouched
                .iter()
                .all(|target| !host.entity_owner_hooked(target))
    }
}

/// The pin for the Mixin of `summary` on `target`, if the launch supplies exactly that file.
fn pinned(
    pins: &'static [Pin],
    selection: &Selection,
    target: &str,
    summary: &MixinSummary,
) -> Option<&'static Pin> {
    let pin = pins
        .iter()
        .find(|pin| pin.target == target && pin.mixin == summary.mixin)?;
    let classes = selection.launch_classes.as_ref()?;
    let (sha256, edges) = classes.mixins.get(pin.mixin)?;
    let leaves = pin.declared.iter().all(|&name| {
        !classes.unresolved.contains(name)
            && classes
                .interfaces
                .get(name)
                .is_some_and(|facts| !facts.default_initializer && facts.parents.is_empty())
    });
    (digest(pin.sha256) == Some(*sha256)
        && !classes.unresolved.contains(pin.mixin)
        && edges.soft.is_empty()
        && edges.declared == pin.declared
        && leaves
        && summary.targets == [target]
        && selection.plugin_edits_harmless(target, pin.mixin)
        && selection
            .rows()
            .any(|row| row.mixin == pin.mixin && row.targets == [target]))
    .then_some(pin)
}

impl StdHost {
    /// Clear `owner` for the call `r` when every Mixin that may be on it, and on the
    /// classes its initializer needs, is one of [`PINS`]. `None` for a class without a Mixin,
    /// which needs no proof.
    pub(crate) fn helper_edit(&self, r: &MethodRef, owner: &str) -> Option<HelperEdit> {
        self.helper_edit_from(PINS, r, owner)
    }

    fn helper_edit_from(
        &self,
        pins: &'static [Pin],
        r: &MethodRef,
        owner: &str,
    ) -> Option<HelperEdit> {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return None;
        };
        let &(owner, covered) = COVERED.iter().find(|(name, _)| *name == owner)?;
        if !helper_call(r, owner) || self.possible_mixins(owner)?.is_empty() {
            return None;
        }
        let mut edited = Vec::new();
        let mut untouched = Vec::new();
        for &target in covered {
            let edits = self.possible_mixins(target)?;
            if edits.is_empty() {
                untouched.push(target);
                continue;
            }
            let found = edits
                .iter()
                .map(|edit| pinned(pins, selection, target, &edit.summary))
                .collect::<Option<Vec<_>>>()?;
            edited.push((target, found));
        }
        Some(HelperEdit {
            generation: self.launch_mixin_generation(),
            selection: selection.clone(),
            owner,
            edited,
            untouched,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::entity_builder::FactoryEdits;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, Host, LaunchMixinDecisions, NativeError, SelectedRow, Supplied, Value};
    use std::collections::{BTreeMap, BTreeSet};

    type Files = BTreeMap<String, Vec<u8>>;

    const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/util/Util.java",
            "package net.minecraft.util; public class Util {}",
        ),
        (
            "net/minecraft/util/Mth.java",
            "package net.minecraft.util; public class Mth {}",
        ),
        (
            "net/minecraft/TracingExecutor.java",
            "package net.minecraft; public class TracingExecutor {}",
        ),
        (
            "net/minecraft/world/phys/Vec3.java",
            "package net.minecraft.world.phys; public class Vec3 {}",
        ),
        (
            "net/minecraft/core/UUIDUtil.java",
            "package net.minecraft.core; public class UUIDUtil {}",
        ),
        (
            "net/minecraft/world/entity/MobCategory.java",
            "package net.minecraft.world.entity; public enum MobCategory { MONSTER }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R value) {} }",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.TracingExecutor;
            import net.minecraft.core.UUIDUtil;
            import net.minecraft.util.*;
            import net.minecraft.world.entity.MobCategory;
            import net.minecraft.world.phys.Vec3;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
            interface Leaf { default void leaf() {} }
            interface Busy { Object MADE = new Object(); default void busy() {} }
            interface Child extends Leaf {}
            @Mixin(Vec3.class) class Vector implements Leaf {}
            @Mixin(Vec3.class) class BusyVector implements Busy {}
            @Mixin(Vec3.class) class ChildVector implements Child {}
            @Mixin(Util.class) class First {}
            @Mixin(Util.class) class Second {}
            @Mixin(Util.class) class Unknown {}
            @Mixin({Util.class, Mth.class}) class Both {}
            @Mixin(TracingExecutor.class) class Tracing {}
            @Mixin(TracingExecutor.class) class UnknownTracing {}
            @Mixin(Mth.class) class UnknownMth {}
            @Mixin(UUIDUtil.class) class Offline {}
            @Mixin(UUIDUtil.class) class UnknownOffline {}
            @Mixin(MobCategory.class) class Capacity {
                @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
                private void capacity(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(1); }
            }"#,
        ),
    ];

    fn call(name: &str) -> MethodRef {
        let factory = if name == "of" {
            "Lnet/minecraft/world/entity/EntityType$EntityFactory;"
        } else {
            ""
        };
        MethodRef {
            owner: BUILDER.into(),
            name: name.into(),
            descriptor: format!("({factory}Lnet/minecraft/world/entity/MobCategory;)L{BUILDER};"),
        }
    }

    fn builder(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: BUILDER.into(),
            name: name.into(),
            descriptor: format!("({params})L{BUILDER};"),
        }
    }

    fn dimensions(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: ENTITY_DIMENSIONS.into(),
            name: name.into(),
            descriptor: format!("({params})L{ENTITY_DIMENSIONS};"),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        crate::runtime::hotspot_api::blocks::sha256::sha256(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Pins for the fixture's own Mixins.
    fn pins(files: &Files) -> &'static [Pin] {
        let listed: [(_, _, &'static [&'static str]); 9] = [
            (VEC3, "demo/Vector", &["demo/Leaf"]),
            (VEC3, "demo/BusyVector", &["demo/Busy"]),
            (VEC3, "demo/ChildVector", &["demo/Child"]),
            (UTIL, "demo/First", &[]),
            (UTIL, "demo/Second", &[]),
            (UTIL, "demo/Both", &[]),
            (MTH, "demo/Both", &[]),
            (TRACING_EXECUTOR, "demo/Tracing", &[]),
            (UUID_UTIL, "demo/Offline", &[]),
        ];
        let listed = listed.into_iter().map(|(target, mixin, declared)| Pin {
            target,
            mixin,
            sha256: hex(&files[mixin]).leak(),
            declared,
            used: &[],
            refmap: None,
            opened: None,
        });
        listed.collect::<Vec<_>>().leak()
    }

    /// A launch that supplies `files` and selects each `(mixin, target)`. `rows` are its
    /// decisions about them.
    fn launch(files: &Files, selected: &[(&str, &str)], rows: &[String]) -> StdHost {
        let mods: BTreeMap<String, ClassFile> = files
            .iter()
            .filter(|(name, _)| !name.starts_with("net/minecraft/"))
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
        let lookup = |name: &str| mods.get(name);
        let mut selection = Selection::build(&by_mixin, listed, &lookup);
        selection
            .resolve_graph_classes(&lookup, &|name| files.get(name).cloned().map(Supplied::Mod));
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    fn row(vote: &str, (mixin, target): (&str, &str)) -> String {
        match vote {
            "early" => format!("{mixin}\tearly\t{target}\t{target}"),
            _ => format!("{mixin}\t{vote}\t{target}"),
        }
    }

    fn voted(files: &Files, vote: &str, selected: &[(&str, &str)]) -> StdHost {
        let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
        launch(files, selected, &rows)
    }

    /// Both factories with a null category, which the host answers by itself.
    fn answered(
        host: &mut StdHost,
        prove: impl Fn(&StdHost, &MethodRef) -> Vec<HelperEdit>,
    ) -> bool {
        let mut next = 0;
        let answers = ["of", "createNothing"].map(|name| {
            let r = call(name);
            let mut args = vec![Value::Ref(None)];
            if name == "of" {
                args.insert(0, crate::runtime::callback_marker::test_token("factory"));
            }
            let edits = FactoryEdits {
                category: None,
                helpers: prove(host, &r),
            };
            match host.dispatch_audited_entity_builder(&r, None, &args, &mut next, edits) {
                Some(Ok(Value::Host(_))) => true,
                Some(Err(NativeError::UnknownHostCall(_))) => false,
                other => panic!("{name}: {other:?}"),
            }
        });
        assert_eq!(answers[0], answers[1]);
        answers[0]
    }

    #[test]
    fn listed_mixins_are_accepted_whatever_their_plugins_voted() {
        let Some(files) = javac("helper-votes", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        for vote in ["1", "0", "early"] {
            for selected in [
                &[("demo/First", UTIL)][..],
                &[("demo/First", UTIL), ("demo/Second", UTIL)],
                &[("demo/Second", UTIL), ("demo/Tracing", TRACING_EXECUTOR)],
            ] {
                let mut host = voted(&files, vote, selected);
                assert!(host.entity_owner_hooked(UTIL));
                let proof = host.helper_edit_from(pins, &call("of"), UTIL).unwrap();
                assert_eq!(proof.pins().count(), selected.len());
                let traced = selected.len() == 2 && selected[1].1 == TRACING_EXECUTOR;
                let dependencies: Vec<_> = proof.dependencies().collect();
                assert_eq!(dependencies.contains(&TRACING_EXECUTOR), !traced);
                assert!(dependencies.contains(&MTH));
                assert!(dependencies.contains(&"net/minecraft/util/Util$1"));
                assert!(answered(&mut host, |host, r| {
                    vec![host.helper_edit_from(pins, r, UTIL).unwrap()]
                }));
                // The class still counts for everything that brings no proof.
                assert!(!answered(&mut host, |_, _| Vec::new()));
            }
            let mut host = voted(&files, vote, &[("demo/Vector", VEC3)]);
            assert!(answered(&mut host, |host, r| {
                vec![host.helper_edit_from(pins, r, VEC3).unwrap()]
            }));
        }
    }

    #[test]
    fn anything_but_a_complete_list_of_listed_files_is_refused() {
        let Some(files) = javac("helper-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let refused =
            |host: &StdHost, owner: &str| host.helper_edit_from(pins, &call("of"), owner).is_none();
        let first = ("demo/First", UTIL);
        assert!(!refused(&voted(&files, "0", &[first]), UTIL));
        for vote in ["1", "0", "early"] {
            for other in [
                ("demo/Unknown", UTIL),
                ("demo/UnknownTracing", TRACING_EXECUTOR),
                ("demo/UnknownMth", MTH),
            ] {
                assert!(
                    refused(&voted(&files, vote, &[first, other]), UTIL),
                    "{other:?}"
                );
            }
            // An interface with an initializer, and one with a parent.
            for mixin in ["demo/BusyVector", "demo/ChildVector"] {
                assert!(
                    refused(&voted(&files, vote, &[(mixin, VEC3)]), VEC3),
                    "{mixin}"
                );
            }
        }
        // One Mixin with two targets is not the one that was read, whichever it applies to.
        let both = launch(
            &files,
            &[("demo/Both", UTIL), ("demo/Both", MTH)],
            &[format!("demo/Both\t0\t{UTIL},{MTH}")],
        );
        assert!(refused(&both, UTIL));
        // Another file under a listed name, and a file the launch cannot supply.
        for supplied in [true, false] {
            let mut changed = files.clone();
            if supplied {
                // Only the SourceFile text differs.
                let bytes = changed.get_mut("demo/First").unwrap();
                let at = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[at + 1] = b'J';
            } else {
                changed.remove("demo/First");
            }
            assert!(refused(&voted(&changed, "1", &[first]), UTIL));
        }
        // A target the launch cannot vouch for, on the class itself or on one it runs.
        for unknown in [UTIL, TRACING_EXECUTOR, MTH] {
            let rows = [row("1", first), format!("?\t{unknown}")];
            assert!(refused(&launch(&files, &[first], &rows), UTIL), "{unknown}");
        }
        let rows = [row("0", first), "*\tglobal".into()];
        assert!(refused(&launch(&files, &[first], &rows), UTIL));
        // A Mixin the launch names and the selection does not have.
        let rows = [row("1", first), row("0", ("demo/Second", UTIL))];
        assert!(refused(&launch(&files, &[first], &rows), UTIL));
        let mut late = voted(&files, "1", &[first]);
        late.note_late_selection();
        assert!(refused(&late, UTIL));
        // No Mixin needs no proof, and no other class or member has one.
        let host = voted(&files, "1", &[first]);
        assert!(refused(&host, VEC3));
        assert!(refused(&host, TRACING_EXECUTOR));
        for (owner, name, descriptor) in [
            (BUILDER, "sized", format!("(DD)L{BUILDER};")),
            (BUILDER, "sized", format!("(FF)L{ENTITY_DIMENSIONS};")),
            (BUILDER, "of", format!("()L{BUILDER};")),
            (UTIL, "of", call("of").descriptor),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor,
            };
            assert!(host.helper_edit_from(pins, &r, UTIL).is_none(), "{name}");
        }
    }

    #[test]
    fn a_proof_covers_one_class_of_one_selection() {
        let Some(files) = javac("helper-scope", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [("demo/Vector", VEC3), ("demo/First", UTIL)];
        let mut host = voted(&files, "0", &selected);
        let prove = |owners: &'static [&'static str]| {
            move |host: &StdHost, r: &MethodRef| {
                owners
                    .iter()
                    .map(|owner| host.helper_edit_from(pins, r, owner).unwrap())
                    .collect::<Vec<_>>()
            }
        };
        assert!(!answered(&mut host, prove(&[VEC3])));
        assert!(!answered(&mut host, prove(&[UTIL])));
        assert!(answered(&mut host, prove(&[VEC3, UTIL])));
        // The same Mixins selected again are another selection.
        let other = voted(&files, "0", &selected);
        assert!(!answered(&mut host, |_, r| prove(&[VEC3, UTIL])(&other, r)));
        let stale = [VEC3, UTIL].map(|owner| host.helper_edit_from(pins, &call("of"), owner));
        host.note_late_selection();
        for proof in stale {
            assert!(!proof.unwrap().current(&host, &call("of")));
        }
    }

    #[test]
    fn calls_that_take_floats_are_cleared_and_no_others() {
        const ATTACHMENT: &str = "Lnet/minecraft/world/entity/EntityAttachment;";
        const POINT: &str = "Lnet/minecraft/world/phys/Vec3;";
        let Some(files) = javac("helper-floats", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [("demo/Vector", VEC3), ("demo/First", UTIL)];
        let mut host = voted(&files, "0", &selected);
        let prove = |host: &StdHost, r: &MethodRef| -> Vec<_> {
            [VEC3, UTIL]
                .into_iter()
                .filter_map(|owner| host.helper_edit_from(pins, r, owner))
                .collect()
        };
        let owners =
            |r: &MethodRef| -> Vec<_> { prove(&host, r).iter().map(HelperEdit::owner).collect() };
        for r in [
            builder("sized", "FF"),
            dimensions("scalable", "FF"),
            dimensions("fixed", "FF"),
        ] {
            assert_eq!(owners(&r), [VEC3, UTIL], "{r:?}");
        }
        // One point from floats does not run `Util`.
        for r in [
            builder("ridingOffset", "F"),
            builder("nameTagOffset", "F"),
            builder("passengerAttachments", "[F"),
            builder("attach", &format!("{ATTACHMENT}FFF")),
        ] {
            assert_eq!(owners(&r), [VEC3], "{r:?}");
        }
        let build = MethodRef {
            descriptor:
                "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
                    .into(),
            ..builder("build", "")
        };
        let constant = MethodRef {
            owner: "net/minecraft/world/entity/EntityAttachment".into(),
            name: "PASSENGER".into(),
            descriptor: ATTACHMENT.into(),
        };
        for r in [
            build,
            constant,
            builder("passengerAttachments", &format!("[{POINT}")),
            builder("vehicleAttachment", POINT),
            builder("attach", &format!("{ATTACHMENT}{POINT}")),
            dimensions("scale", "F"),
            dimensions("scale", "FF"),
            dimensions(
                "withAttachments",
                "Lnet/minecraft/world/entity/EntityAttachments$Builder;",
            ),
        ] {
            assert!(entity_companions(&r).contains(&VEC3), "{r:?}");
            assert_eq!(owners(&r), [""; 0], "{r:?}");
        }

        let mut next = 0;
        let of = call("createNothing");
        let edits = FactoryEdits {
            category: None,
            helpers: prove(&host, &of),
        };
        let made = host
            .dispatch_audited_entity_builder(&of, None, &[Value::Ref(None)], &mut next, edits)
            .unwrap()
            .unwrap();
        // Each call needs its own proofs, and the host asks for all of them.
        for (r, args) in [
            (builder("sized", "FF"), &[1.5, 2.0][..]),
            (builder("ridingOffset", "F"), &[0.25]),
            (builder("nameTagOffset", "F"), &[0.5]),
        ] {
            let args: Vec<_> = args.iter().map(|&value| Value::Float(value)).collect();
            let mut dispatch = |host: &mut StdHost, helpers| {
                let edits = FactoryEdits {
                    category: None,
                    helpers,
                };
                host.dispatch_audited_entity_builder(&r, Some(&made), &args, &mut next, edits)
                    .unwrap()
            };
            let proofs = prove(&host, &r);
            assert_eq!(dispatch(&mut host, proofs).unwrap(), made, "{r:?}");
            let mut proofs = prove(&host, &r);
            proofs.pop();
            assert!(
                matches!(
                    dispatch(&mut host, proofs),
                    Err(NativeError::UnknownHostCall(_))
                ),
                "{r:?}"
            );
        }
        // Without a proof, as from a lane or the interpreter, the setter still counts.
        let answer = host.invoke_instance(
            &builder("sized", "FF"),
            &made,
            &[Value::Float(1.0), Value::Float(1.0)],
        );
        assert!(
            !matches!(answer, Ok(ref value) if *value == made),
            "{answer:?}"
        );
    }

    #[test]
    fn a_category_proof_needs_the_one_for_its_edited_dependency() {
        const CATEGORY: &str = crate::runtime::entity_builder::MOB_CATEGORY;
        let Some(files) = javac("helper-category", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let capacity = ClassFile::parse(&files["demo/Capacity"]).unwrap();
        // Whether both factories answer with the category's proof and `helper`.
        let answers = |host: &mut StdHost, helper: bool| {
            let mut next = 0;
            ["of", "createNothing"].map(|name| {
                let r = call(name);
                let mut args = vec![Value::Ref(None)];
                if name == "of" {
                    args.insert(0, crate::runtime::callback_marker::test_token("factory"));
                }
                let category = host.category_capacity_edit(&r, &[&capacity]);
                assert!(category.is_some(), "{name}");
                let helpers = helper
                    .then(|| host.helper_edit_from(pins, &r, UUID_UTIL))
                    .flatten();
                let edits = FactoryEdits {
                    category,
                    helpers: helpers.into_iter().collect(),
                };
                match host.dispatch_audited_entity_builder(&r, None, &args, &mut next, edits) {
                    Some(Ok(Value::Host(_))) => true,
                    Some(Err(NativeError::UnknownHostCall(_))) => false,
                    other => panic!("{name}: {other:?}"),
                }
            })
        };
        let capacity_edit = ("demo/Capacity", CATEGORY);
        let offline = ("demo/Offline", UUID_UTIL);
        let mut alone = voted(&files, "1", &[capacity_edit]);
        assert_eq!(answers(&mut alone, false), [true; 2]);
        for vote in ["1", "0", "early"] {
            let selected = [capacity_edit, offline];
            let rows = [row("1", capacity_edit), row(vote, offline)];
            let mut host = launch(&files, &selected, &rows);
            assert_eq!(answers(&mut host, false), [false; 2], "{vote}");
            assert_eq!(answers(&mut host, true), [true; 2], "{vote}");
            // Only a call that takes a category can run `UUIDUtil`.
            let sized = builder("sized", "FF");
            assert!(host.helper_edit_from(pins, &sized, UUID_UTIL).is_none());

            let other = ("demo/UnknownOffline", UUID_UTIL);
            let selected = [capacity_edit, offline, other];
            let rows = [row("1", capacity_edit), row("1", offline), row(vote, other)];
            let mut host = launch(&files, &selected, &rows);
            assert_eq!(answers(&mut host, true), [false; 2], "{vote}");
        }
        // Without a Mixin on the enum, nothing asks about `UUIDUtil`.
        let mut plain = voted(&files, "0", &[offline]);
        assert!(answered(&mut plain, |_, _| Vec::new()));
    }

    #[test]
    fn every_pin_is_well_formed() {
        let hashes = PINS
            .iter()
            .flat_map(|pin| {
                std::iter::once(pin.sha256).chain(pin.used.iter().chain(&pin.refmap).map(|f| f.1))
            })
            .collect::<Vec<_>>();
        assert!(hashes.iter().all(|hash| digest(hash).is_some()));
        for (at, pin) in PINS.iter().enumerate() {
            assert!(
                COVERED
                    .iter()
                    .any(|(_, covered)| covered.contains(&pin.target))
            );
            assert!(PINS[..at].iter().all(|other| other.mixin != pin.mixin));
        }
    }

    /// The Fabric 198 pack's own files, in every set a config plugin could leave.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_files_are_the_listed_ones_in_every_set() {
        use std::io::{Cursor, Read};
        fn read(jar: Vec<u8>, wanted: &BTreeSet<String>, files: &mut Files) {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            for index in 0..zip.len() {
                let mut entry = zip.by_index(index).unwrap();
                let name = entry.name().unwrap().trim_end_matches(".class").to_owned();
                let nested = name.ends_with(".jar");
                if !nested && !wanted.contains(&name) {
                    continue;
                }
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if nested {
                    read(bytes, wanted, files);
                } else {
                    assert!(files.insert(name.clone(), bytes).is_none(), "{name} twice");
                }
            }
        }
        let known: BTreeMap<String, &str> = PINS
            .iter()
            .flat_map(|pin| {
                std::iter::once((pin.mixin, pin.sha256))
                    .chain(pin.used.iter().chain(&pin.refmap).copied())
            })
            .map(|(name, sha256)| (name.to_owned(), sha256))
            .collect();
        let wanted = known.keys().cloned().collect();
        let root = std::env::var_os("DECAF_FACTORY_HELPER_JARS").unwrap();
        let mut files = Files::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "jar") {
                read(std::fs::read(path).unwrap(), &wanted, &mut files);
            }
        }
        for (name, sha256) in &known {
            assert_eq!(hex(&files[name]), *sha256, "{name}");
        }
        files.retain(|name, _| !name.ends_with(".json"));
        for set in 1_usize..1 << PINS.len() {
            let selected: Vec<_> = PINS
                .iter()
                .enumerate()
                .filter(|(at, _)| (set >> at) & 1 == 1)
                .map(|(_, pin)| (pin.mixin, pin.target))
                .collect();
            let host = voted(&files, "0", &selected);
            for owner in [VEC3, UTIL, UUID_UTIL] {
                let hooked = selected.iter().any(|(_, target)| *target == owner);
                let proof = host.helper_edit(&call("createNothing"), owner);
                assert_eq!(proof.is_some(), hooked, "{owner} {selected:?}");
            }
        }
    }
}
