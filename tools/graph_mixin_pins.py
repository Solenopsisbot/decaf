#!/usr/bin/env python3
"""Write or check the pins of the state-graph and shape Mixins Decaf recognises (lane E1).

``crates/horizon-native-java/src/graph_mixins.rs`` lets ``Block`` state graphs stay answered under a
few Mixins that were shown, on the real game, to change no answer, and ``voxel_shape_gate.rs`` does
the same for the shape calls it lists. They recognise the Mixins by the SHA-256 of every class their
code runs. This tool computes those hashes from the mods' own jars and checks
the facts the proof takes from their bytecode, so the table can be regenerated and audited. The
table holds names and hashes only, never mod or game code.

    python3 tools/graph_mixin_pins.py --jars DIR            # write the table
    python3 tools/graph_mixin_pins.py --jars DIR --check    # compare it with the committed one
    python3 tools/graph_mixin_pins.py --jars DIR --check --pack JAR...   # and look for outsiders

``DIR`` holds the jars ``GROUPS`` names (each jar's own SHA-256 is checked first). What it checks:

* **closure**: every class of the same jar that a pinned Mixin or helper refers to is pinned too, or
  listed in ``stop`` with the reason it does not matter;
* **refmaps**: a pinned refmap has no entry for a Mixin the group recognises, so Mixin uses that
  Mixin's selectors as written;
* **plugins**: a pinned plugin's ``preApply`` and ``postApply`` are what ``GROUPS`` says;
* **nested**: a library jar inside the mod's is the exact one that was read, and every class of it
  that the pinned ones refer to is pinned too;
* **outsiders** (``--pack``, nested jars included): which other classes name a group's private types.
  Each must be a ``reader`` below, with the reason it is harmless.

A new version of one of these mods needs the oracle run again (``docs/hotspot/mixin.md``, "State
graph Mixins that change no answer", "Shape Mixins that change no answered call" and "The version
Mixin that changes no answer") before its hashes go in here.
"""
import argparse
import hashlib
import io
import json
import pathlib
import re
import struct
import sys
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
TABLE = ROOT / "crates/horizon-native-java/src/graph_mixins_26_3.tsv"
STATE = "net/minecraft/world/level/block/state/"
SHAPES = "net/minecraft/world/phys/shapes/"
FC = "malte0811/ferritecore/"
MF = "org/embeddedt/modernfix/"
LI = "net/caffeinemc/mods/lithium/"
CC = "team/creative/creativecore/"
DH = "com/seibel/distanthorizons/"
DH_JAR = "DistantHorizons-3.4.0-26.3-fabric-neoforge.jar"
MC = "ca/fxco/moreculling/"
CM = "me/fallenbreath/conditionalmixin/"
MTH = "net/minecraft/util/Mth"

GROUPS = [
    {
        "name": "ferritecore-9.0.0-fastmap",
        "jar": "ferritecore-9.0.0-fabric.jar",
        "sha256": "213966c72ed967acc7392beb28a866fba301ff56b9976c2e7801c2db7de6bf22",
        "recognise": [
            (STATE + "StateHolder", FC + "mixin/fastmap/FastMapStateHolderMixin"),
            (STATE + "StateDefinition", FC + "mixin/fastmap/StateDefinitionMixin"),
        ],
        # Each of the two is only right with the other, and both read the property keys through the
        # accessor (which `array_alias` judges: it hands out the array itself).
        "with": [
            (STATE + "StateHolder", FC + "mixin/fastmap/FastMapStateHolderMixin"),
            (STATE + "StateDefinition", FC + "mixin/fastmap/StateDefinitionMixin"),
            (STATE + "StateHolder", FC + "mixin/accessors/StateHolderAccess"),
        ],
        "classes": [
            FC + "mixin/fastmap/FastMapStateHolderMixin",
            FC + "mixin/fastmap/StateDefinitionMixin",
            FC + "mixin/accessors/StateHolderAccess",
            FC + "ducks/FastMapStateHolder",
            FC + "impl/FastMapStateHolderImpl",
            FC + "fastmap/FastMap",
            FC + "fastmap/FastMap$PropertyValueGetter",
            FC + "fastmap/FastMapKey",
            FC + "fastmap/BinaryFastMapKey",
            FC + "fastmap/CompactFastMapKey",
            FC + "mixin/config/FerriteConfig",
            # The graph code dereferences the returned options. Testing both
            # boolean values does not establish that the builder returns one.
            FC + "mixin/config/FerriteConfig$ConfigBuilder",
            FC + "mixin/config/FerriteConfig$Option",
            FC + "mixin/config/IPlatformConfigHooks",
            FC + "mixin/config/IPlatformConfigHooks$OverrideCallback",
            # IPlatformConfigHooks.loadHooks loads the Fabric provider by name.
            FC + "mixin/platform/ConfigFileHandler",
            FC + "util/Constants",
            FC + "IPlatformHooks",
            # Constants also loads the concrete platform hooks by name.
            FC + "PlatformHooks",
        ],
        "token": "ferritecore",
        "private": [
            FC + "fastmap/",
            FC + "ducks/FastMapStateHolder",
            FC + "impl/FastMapStateHolderImpl",
            "ferritecore_",
        ],
        "readers": {
            # Nothing calls it, and it looks up `FastMap.toKeyIndex`, which 9.0.0 does not have:
            # its static initializer catches that and turns it off.
            MF + "blockstate/FerriteCorePostProcess": "modernfix-5.27.21-build.1.jar",
        },
        # BinaryFastMapKey sizes its bit fields with these. log2 calls ceillog2, which reads the table.
        "keep-method": [
            (MTH, "isPowerOfTwo"),
            (MTH, "smallestEncompassingPowerOfTwo"),
            (MTH, "log2"),
            (MTH, "ceillog2"),
        ],
        "keep-field": [(MTH, "MULTIPLY_DE_BRUIJN_BIT_POSITION")],
    },
    {
        # MthMixin.onClassInit calls CompactSineLUT.init, then clears Mth.SIN.
        # The helper's <clinit> writes a fresh SINE_TABLE_INT and a fresh Object[]
        # for a diagnostic. Neither can alias Mth.MULTIPLY_DE_BRUIJN_BIT_POSITION.
        "name": "lithium-0.26.5-sine",
        "jar": "lithium-fabric-0.26.5+mc26.3.jar",
        "sha256": "167966ffe889a89c6d6a80fdf81db3d2ef515b201c5135e74c182a0b1feffe4d",
        "array-cache": [(MTH, LI + "mixin/math/sine_lut/MthMixin")],
        "classes": [
            LI + "mixin/math/sine_lut/MthMixin",
            LI + "common/util/math/CompactSineLUT",
        ],
        "token": "lithium",
    },
    {
        # The shape groups prove the calls `voxel_shape_gate.rs` lists, not state-graph answers.
        # Real sponge-mixin 0.8.7 wove each of the 512 subsets of these eight Mixins and
        # CreativeCore's one into the real 26.3 classes, and `ShapeMixinOracle.java` printed
        # vanilla's text for every subset. So no Mixin here needs another (no "with" row). Each
        # subset ran both with and without FerriteCore's and CreativeCore's shape accessors.
        #
        # The answers that do differ are not on that list: `move` (offsets are added in another
        # order), a runtime class, a box with an infinite side, and a box so thin that its voxels
        # are empty (vanilla gives no box, `VoxelShapeSimpleCube.forAllBoxes` gives one).
        "name": "lithium-0.26.5-shapes",
        "jar": "lithium-fabric-0.26.5+mc26.3.jar",
        "sha256": "167966ffe889a89c6d6a80fdf81db3d2ef515b201c5135e74c182a0b1feffe4d",
        "recognise": [
            (SHAPES + "Shapes", LI + "mixin/shapes/specialized_shapes/ShapesMixin"),
            (SHAPES + "Shapes", LI + "mixin/shapes/shape_merging/ShapesMixin"),
            (SHAPES + "Shapes", LI + "mixin/shapes/optimized_matching/ShapesMixin"),
            (SHAPES + "VoxelShape", LI + "mixin/shapes/specialized_shapes/VoxelShapeMixin"),
            (SHAPES + "VoxelShape", LI + "mixin/block/moving_block_shapes/VoxelShapeMixin"),
            (
                SHAPES + "CubePointRange",
                LI + "mixin/shapes/precompute_shape_arrays/CubePointRangeMixin",
            ),
            (
                SHAPES + "CubeVoxelShape",
                LI + "mixin/shapes/precompute_shape_arrays/CubeVoxelShapeMixin",
            ),
            ("net/minecraft/world/phys/AABB", LI + "mixin/math/fast_util/AABBMixin"),
        ],
        "classes": [
            LI + "mixin/shapes/specialized_shapes/ShapesMixin",
            LI + "mixin/shapes/shape_merging/ShapesMixin",
            LI + "mixin/shapes/optimized_matching/ShapesMixin",
            LI + "mixin/shapes/specialized_shapes/VoxelShapeMixin",
            LI + "mixin/block/moving_block_shapes/VoxelShapeMixin",
            LI + "mixin/shapes/precompute_shape_arrays/CubePointRangeMixin",
            LI + "mixin/shapes/precompute_shape_arrays/CubeVoxelShapeMixin",
            LI + "mixin/math/fast_util/AABBMixin",
            LI + "common/shapes/VoxelShapeSimpleCube",
            LI + "common/shapes/VoxelShapeSimpleCube$1",
            LI + "common/shapes/VoxelShapeAlignedCuboid",
            LI + "common/shapes/VoxelShapeAlignedCuboid$1",
            LI + "common/shapes/VoxelShapeAlignedCuboidOffset",
            LI + "common/shapes/VoxelShapeAlignedCuboidOffset$1",
            LI + "common/shapes/VoxelShapeEmpty",
            LI + "common/shapes/VoxelShapeCaster",
            LI + "common/shapes/VoxelShapeMatchesAnywhere",
            LI + "common/shapes/CuboidVoxelSet",
            LI + "common/shapes/OffsetVoxelShapeCache",
            LI + "common/shapes/pairs/LithiumDoublePairList",
            LI + "common/shapes/lists/OffsetFractionalDoubleList",
        ],
        "token": "lithium",
        "readers": {
            # Hooks `PistonMovingBlockEntity.getCollisionShape`. Of the pinned types it uses only
            # `OffsetVoxelShapeCache`, a field on each shape that no answered call reads.
            LI + "mixin/block/moving_block_shapes/PistonMovingBlockEntityMixin": (
                "lithium-fabric-0.26.5+mc26.3.jar"
            ),
        },
    },
    {
        "name": "creativecore-2.14.25-shapes",
        "jar": "CreativeCore_FABRIC_v2.14.25_mc26.3.jar",
        "sha256": "65d3dbfd869d884c3952970f9162363afcd81f7d265b1190c4bdf603a4442179",
        "recognise": [
            (SHAPES + "Shapes", CC + "mixin/ShapesMixin"),
            (SHAPES + "VoxelShape", CC + "mixin/VoxelShapeAccessor"),
        ],
        "classes": [CC + "mixin/ShapesMixin", CC + "mixin/VoxelShapeAccessor"],
        # Each of its two handlers first returns unless an operand is a `BoxesVoxelShape`. The host
        # makes none, and 26.3's shape code makes none, so nothing past that test runs.
        "stop": dict.fromkeys(
            [
                CC + "CreativeCore",
                CC + "common/util/math/box/ABB",
                CC + "common/util/math/box/ABBs",
                CC + "common/util/math/box/BoxesVoxelShape",
                CC + "common/util/type/list/MarkIterator",
                CC + "common/util/type/list/MarkList",
            ],
            "only reached with a BoxesVoxelShape operand",
        ),
        "token": "creativecore",
        # A setter for `VoxelShape.shape`, which every answer reads.
        "private": [CC + "mixin/VoxelShapeAccessor"],
        "readers": {
            # `create` sets the field of the `BoxesVoxelShape` it has just allocated.
            CC + "common/util/math/box/BoxesVoxelShape": "CreativeCore_FABRIC_v2.14.25_mc26.3.jar",
        },
    },
    {
        # MoreCulling's plugin inherits both hooks from conditional-mixin's
        # `RestrictiveMixinConfigPlugin`, which hands the node to `AnnotationCleanerImpl` and
        # nothing else. javap 0.6.3, all it does with the node:
        #   onPreApply:  previous = Annotations.getVisible(node, Restriction.class)
        #   onPostApply: list = node.visibleAnnotations; pos = the first `@Restriction` in it;
        #                previous == null && pos != -1 ? list.remove(pos)
        #                                              : previous != null ? list.set(pos, previous)
        # So only a `@Restriction` on the target can go or come back. Its cleaner is a private
        # final field the constructor makes. The rest of the library decides which Mixins apply
        # (`shouldApplyMixin`) and never gets the node; it is pinned because the plugin's
        # constructor and that decision run it.
        "name": "moreculling-1.9.2-plugin",
        "jar": "moreculling-fabric-26.3-1.9.2.jar",
        "sha256": "6e5cd977c5c588e26535bc03d898c5d2ebd3c204c8b45e2677ffd40b98d8eb3b",
        "plugin": MC + "config/MixinConfigPlugin",
        "classes": [
            MC + "config/MixinConfigPlugin",
            CM + "ConditionalMixinMod",
            CM + "api/annotation/Condition",
            CM + "api/annotation/Condition$Type",
            CM + "api/annotation/Restriction",
            CM + "api/checker/RestrictionChecker",
            CM + "api/checker/RestrictionCheckers",
            CM + "api/mixin/AnnotationCleaner",
            CM + "api/mixin/ConditionTester",
            CM + "api/mixin/RestrictionCheckFailureCallback",
            CM + "api/mixin/RestrictiveMixinConfigPlugin",
            CM + "api/util/VersionChecker",
            CM + "api/util/fabric/VersionCheckerImpl",
            CM + "impl/AnnotationCleanerImpl",
            CM + "impl/MemorizedRestrictionChecker",
            CM + "impl/SimpleRestrictionChecker",
            CM + "impl/SimpleRestrictionChecker$1",
            CM + "impl/SimpleRestrictionChecker$Result",
        ],
        "nested": (
            "META-INF/jars/conditional-mixin-fabric-0.6.3.jar",
            "a47f6d77707f95243345b6e10086f83b4bcc329f66686904ea3c8ad1c3393f94",
        ),
        "token": "moreculling",
    },
    {
        # The shape accessors `BlockStateCacheImpl` works with, two of them with setters. While a
        # block state's cache is built it gives the block's `ArrayVoxelShape` the coordinate lists,
        # voxels and faces of another one that `ArrayVoxelShapeHash` calls equal. `ShapeMixinOracle`
        # runs that code on its shapes, with equal lists of every class, in half of the matrix.
        #
        # Equal there means `==` on each coordinate, which does not tell 0.0 from -0.0, so the host
        # does not hand out a shape with a side at -0.0. None of vanilla's block shapes has one.
        "name": "ferritecore-9.0.0-shapes",
        "jar": "ferritecore-9.0.0-fabric.jar",
        "sha256": "213966c72ed967acc7392beb28a866fba301ff56b9976c2e7801c2db7de6bf22",
        "recognise": [
            (SHAPES + "ArrayVoxelShape", FC + "mixin/accessors/ArrayVSAccess"),
            (SHAPES + "BitSetDiscreteVoxelShape", FC + "mixin/accessors/BitSetDVSAccess"),
            (SHAPES + "DiscreteVoxelShape", FC + "mixin/accessors/DiscreteVSAccess"),
            (SHAPES + "SliceShape", FC + "mixin/accessors/SliceShapeAccess"),
            (SHAPES + "SubShape", FC + "mixin/accessors/SubShapeAccess"),
            (SHAPES + "VoxelShape", FC + "mixin/accessors/VoxelShapeAccess"),
        ],
        "classes": [
            FC + "mixin/blockstatecache/BlockStateBaseMixin",
            FC + "mixin/blockstatecache/BlockStateCacheMixin",
            FC + "impl/BlockStateCacheImpl",
            FC + "ducks/BlockStateCacheAccess",
            FC + "util/Constants",
            FC + "IPlatformHooks",
            FC + "PlatformHooks",
            FC + "hash/ArrayVoxelShapeHash",
            FC + "hash/DiscreteVSHash",
            FC + "hash/SliceShapeHash",
            FC + "hash/VoxelShapeHash",
            FC + "mixin/accessors/ArrayVSAccess",
            FC + "mixin/accessors/BitSetDVSAccess",
            FC + "mixin/accessors/DiscreteVSAccess",
            FC + "mixin/accessors/SliceShapeAccess",
            FC + "mixin/accessors/SubShapeAccess",
            FC + "mixin/accessors/VoxelShapeAccess",
        ],
        "token": "ferritecore",
        # The setters, and the public `BlockStateCacheImpl.replaceInternals` that calls them.
        "private": [
            FC + "mixin/accessors/ArrayVSAccess",
            FC + "mixin/accessors/VoxelShapeAccess",
            FC + "impl/BlockStateCacheImpl",
        ],
    },
    {
        "name": "ferritecore-9.0.0-blockstatecache",
        "jar": "ferritecore-9.0.0-fabric.jar",
        "sha256": "213966c72ed967acc7392beb28a866fba301ff56b9976c2e7801c2db7de6bf22",
        # Hooks `BlockStateBase.initCache` HEAD/TAIL to deduplicate `cache.collisionShape` and
        # `cache.faceSturdy` (plus `ArrayVoxelShape` internal lists). Uses reflection only once in
        # `BlockStateCacheImpl.<clinit>` (`unreflectGetter` on `BlockStateBase.cache`) and never
        # mutates any state-graph field or method.
        "recognise": [
            (
                STATE + "BlockBehaviour$BlockStateBase",
                FC + "mixin/blockstatecache/BlockStateBaseMixin",
            ),
        ],
        # BlockStateCacheImpl and the shape hashers cast to interfaces supplied by these
        # Mixins. Having their bytes in the jar alone does not make those casts valid.
        "with": [
            (
                STATE + "BlockBehaviour$BlockStateBase$Cache",
                FC + "mixin/blockstatecache/BlockStateCacheMixin",
            ),
            (SHAPES + "ArrayVoxelShape", FC + "mixin/accessors/ArrayVSAccess"),
            (SHAPES + "BitSetDiscreteVoxelShape", FC + "mixin/accessors/BitSetDVSAccess"),
            (SHAPES + "DiscreteVoxelShape", FC + "mixin/accessors/DiscreteVSAccess"),
            (SHAPES + "SliceShape", FC + "mixin/accessors/SliceShapeAccess"),
            (SHAPES + "SubShape", FC + "mixin/accessors/SubShapeAccess"),
            (SHAPES + "VoxelShape", FC + "mixin/accessors/VoxelShapeAccess"),
        ],
        "classes": [
            FC + "mixin/blockstatecache/BlockStateBaseMixin",
            FC + "mixin/blockstatecache/BlockStateCacheMixin",
            FC + "impl/BlockStateCacheImpl",
            FC + "ducks/BlockStateCacheAccess",
            FC + "util/Constants",
            FC + "IPlatformHooks",
            FC + "PlatformHooks",
            FC + "hash/ArrayVoxelShapeHash",
            FC + "hash/DiscreteVSHash",
            FC + "hash/SliceShapeHash",
            FC + "hash/VoxelShapeHash",
            FC + "mixin/accessors/ArrayVSAccess",
            FC + "mixin/accessors/BitSetDVSAccess",
            FC + "mixin/accessors/DiscreteVSAccess",
            FC + "mixin/accessors/SliceShapeAccess",
            FC + "mixin/accessors/SubShapeAccess",
            FC + "mixin/accessors/VoxelShapeAccess",
        ],
        "token": "ferritecore",
        "private": [
            FC + "impl/BlockStateCacheImpl",
            FC + "ducks/BlockStateCacheAccess",
        ],
    },
    {
        "name": "modernfix-5.27.21-state-definition",
        "jar": "modernfix-5.27.21-build.1.jar",
        "sha256": "b9c2f7d7a7dfa48c37fc2178b37d8bd91e749b4d8b0339ffbf70d0ffe6d448b6",
        "recognise": [
            (
                STATE + "StateDefinition",
                MF + "common/mixin/perf/state_definition_construct/StateDefinitionMixin",
            ),
        ],
        "classes": [
            MF + "common/mixin/perf/state_definition_construct/StateDefinitionMixin",
            MF + "blockstate/FakeStateMap",
            MF + "blockstate/FakeStateMap$1",
            MF + "blockstate/FakeStateMap$2",
            MF + "blockstate/FakeStateMap$2$1",
        ],
        # `@RequiresMod` only decides whether the Mixin applies.
        "stop": {MF + "annotation/RequiresMod": "read by modernfix's plugin, which the launch runs"},
        "token": "modernfix",
        "private": [MF + "blockstate/FakeStateMap"],
    },
    {
        # Interns the name in `Property`'s only constructor and makes `equals` compare the class and
        # the name with `==`. Every live Property then holds the canonical String of its name, so `==`
        # is `String.equals`, and `Class.equals` is `==` already. `hashCode` is untouched, and
        # EnumProperty and IntegerProperty still compare their values after `super.equals`. Vanilla's
        # `StateHolder.valueIndex` compares properties with `==` and never asks `equals`.
        #
        # It names no class of the mod and adds one private method, so nothing is `private`.
        # What does differ is no graph answer: a null name now throws in the constructor, `getName`
        # returns the interned String, and `equals` calls the other property's `getName` and
        # `getValueClass`, which a mod's subclass could override (docs/hotspot/mixin.md).
        "name": "modernfix-5.27.21-property",
        "jar": "modernfix-5.27.21-build.1.jar",
        "sha256": "b9c2f7d7a7dfa48c37fc2178b37d8bd91e749b4d8b0339ffbf70d0ffe6d448b6",
        "recognise": [
            (
                STATE + "properties/Property",
                MF + "common/mixin/perf/model_optimizations/PropertyMixin",
            ),
        ],
        "classes": [MF + "common/mixin/perf/model_optimizations/PropertyMixin"],
        "token": "modernfix",
    },
    {
        "name": "modernfix-5.27.21-plugin",
        "jar": "modernfix-5.27.21-build.1.jar",
        "sha256": "b9c2f7d7a7dfa48c37fc2178b37d8bd91e749b4d8b0339ffbf70d0ffe6d448b6",
        "plugin": MF + "core/ModernFixMixinPlugin",
        # `postApply` edits BlockStateBase after one Mixin this version does not ship, then calls
        # `ModernFixPlatformHooks.INSTANCE.applyASMTransformers`, whose Fabric body is empty.
        # `PlatformHookLoader` tries the NeoForge implementation first.
        "classes": [
            MF + "core/ModernFixMixinPlugin",
            MF + "platform/ModernFixPlatformHooks",
            MF + "platform/PlatformHookLoader",
            MF + "platform/fabric/ModernFixPlatformHooksImpl",
        ],
        "empty": [
            (MF + "core/ModernFixMixinPlugin", "preApply"),
            (MF + "platform/fabric/ModernFixPlatformHooksImpl", "applyASMTransformers"),
        ],
        "token": "modernfix",
        "absent": [
            MF + "common/mixin/perf/reduce_blockstate_cache_rebuilds/BlockStateBaseMixin",
            MF + "platform/neoforge/ModernFixPlatformHooksImpl",
        ],
    },
    {
        # Proves the two answers of `StdHost::exact_version_query` and nothing else: the built-in
        # version's name and the detected version's data format. The Mixin adds a logger and, at the
        # end of `<clinit>`, sets `IS_RUNNING_IN_IDE` and logs one line. No class below names
        # `DetectedVersion`, `WorldVersion`, `DataVersion` or a version method of `SharedConstants`,
        # or uses reflection past two `loadClass` calls (see `absent`).
        #
        # Nothing is `private`: a mod that uses the public logger, or changes its state, still
        # reaches neither answer.
        "name": "distanthorizons-3.4.0-version",
        "jar": DH_JAR,
        "sha256": "7da6d9e7c1847bac113d9cf3fb94abbc1957fee03f8b26b74a50f6667be64462",
        "recognise": [
            ("net/minecraft/SharedConstants", DH + "fabric/mixins/client/MixinSharedConstants"),
        ],
        "classes": [
            DH + "fabric/mixins/client/MixinSharedConstants",
            DH + "core/logging/DhLoggerBuilder",
            DH + "core/logging/DhLogger",
            DH + "api/enums/config/EDhApiLoggerLevel",
            DH + "core/util/ThreadUtil",
            DH + "core/util/threading/DhThreadFactory",
            DH + "coreapi/ModInfo",
            # DhLogger implements it. It has default methods, so making a logger initializes it.
            DH + "core/config/listeners/IConfigListener",
        ],
        "stop": dict.fromkeys(
            [
                DH + "core/config/Config",
                DH + "core/config/Config$Common",
                DH + "core/config/Config$Common$Logging",
                DH + "core/config/types/ConfigEntry",
            ],
            "a level left null, or read by runDelayedConfigSetup, which nothing here calls",
        )
        | dict.fromkeys(
            [
                DH + "core/dependencyInjection/SingletonInjector",
                DH + "core/wrapperInterfaces/minecraft/IMinecraftClientWrapper",
                DH + "coreapi/interfaces/dependencyInjection/IBindable",
            ],
            "only reached to write to the chat, which is off while the chat level is null",
        ),
        "token": "distanthorizons",
        # Each only makes and uses a logger of its own (the NeoForge one is not selected on Fabric).
        "readers": dict.fromkeys(
            [
                DH + "fabric/mixins/client/MixinLevelRenderer",
                DH + "fabric/mixins/client/MixinMinecraft",
                DH + "neoforge/mixins/client/MixinLevelRenderer",
                DH + "neoforge/mixins/client/MixinSharedConstants",
            ],
            DH_JAR,
        ),
        # The two classes the handler asks the mod's class loader for. Either would run its loading.
        "absent": ["net/irisshaders/iris/api/v0/IrisApi", "net/frozenblock/wilderwild/WilderWild"],
        "refmap": "DistantHorizons.fabric.mixins-refmap.json",
    },
]


class Class:
    """A class file's constant pool and methods: enough for the checks above."""

    def __init__(self, data):
        self.pool = pool = {}
        count = struct.unpack_from(">H", data, 8)[0]
        at, index = 10, 1
        while index < count:
            tag = data[at]
            if tag == 1:
                size = struct.unpack_from(">H", data, at + 1)[0]
                pool[index] = (tag, data[at + 3 : at + 3 + size].decode("utf-8", "replace"))
                at += 3 + size
            elif tag in (7, 8, 16, 19, 20):
                pool[index] = (tag, struct.unpack_from(">H", data, at + 1)[0])
                at += 3
            elif tag == 15:
                at += 4
            else:
                at += 9 if tag in (5, 6) else 5
                index += tag in (5, 6)
            index += 1
        self.data = data
        self.at = at

    def text(self, index):
        return self.pool[index][1]

    def named(self):
        """Every class the pool names, in a class entry or a descriptor."""
        out = set()
        for entry in self.pool.values():
            if entry[0] == 7:
                out.add(self.text(entry[1]).lstrip("[").removeprefix("L").removesuffix(";"))
            elif entry[0] == 1 and ";" in entry[1]:
                out.update(re.findall(r"L([\w/$]+);", entry[1]))
        return out

    def codes(self, name):
        """The bytecode of each method `name`."""
        u2 = lambda at: struct.unpack_from(">H", self.data, at)[0]
        at = self.at + 6
        at += 2 + 2 * u2(at)
        out = []
        for methods in (False, True):
            count = u2(at)
            at += 2
            for _ in range(count):
                member, attributes = self.text(u2(at + 2)), u2(at + 6)
                at += 8
                for _ in range(attributes):
                    size = struct.unpack_from(">I", self.data, at + 2)[0]
                    if methods and member == name and self.text(u2(at)) == "Code":
                        length = struct.unpack_from(">I", self.data, at + 10)[0]
                        out.append(self.data[at + 14 : at + 14 + length])
                    at += 6 + size
        return out


def fail(why):
    sys.exit(f"graph_mixin_pins: {why}")


def open_jar(jars, name, sha256=None):
    path = jars / name
    if not path.is_file():
        fail(f"{path} is missing")
    data = path.read_bytes()
    if sha256 and hashlib.sha256(data).hexdigest() != sha256:
        fail(f"{path} is another file than the one the oracle ran")
    return zipfile.ZipFile(io.BytesIO(data))


def open_nested(group, jar):
    """The library jar a group also pins classes of, or None."""
    if "nested" not in group:
        return None
    path, sha256 = group["nested"]
    data = jar.read(path)
    if hashlib.sha256(data).hexdigest() != sha256:
        fail(f"{group['name']}: {path} is another file than the one that was read")
    return zipfile.ZipFile(io.BytesIO(data))


def check_nested(group, jar, nested):
    own, library = set(jar.namelist()), set(nested.namelist())
    for name in group["classes"]:
        entry = name + ".class"
        if (entry in own) == (entry in library):
            fail(f"{group['name']}: {name} is not in exactly one of the two jars")
        for other in Class((jar if entry in own else nested).read(entry)).named():
            if other + ".class" in library and other not in group["classes"]:
                fail(f"{group['name']}: {name} uses {other}, which is not pinned")


def check_group(group, jar):
    names = set(jar.namelist())
    read = lambda name: Class(jar.read(name + ".class"))
    if group.get("recognise") or group.get("array-cache"):
        for name in group["classes"]:
            for other in read(name).named():
                if other + ".class" in names and other not in group["classes"]:
                    if other not in group.get("stop", {}):
                        fail(f"{group['name']}: {name} uses {other}, which is not pinned")
    for name, method in group.get("empty", []):
        if [code for code in read(name).codes(method) if code != b"\xb1"] or not read(name).codes(method):
            fail(f"{group['name']}: {name}.{method} is not a bare return")
    for name in group.get("absent", []):
        if name + ".class" in names:
            fail(f"{group['name']}: {name} is there")
    if "refmap" in group:
        refmap = json.loads(jar.read(group["refmap"]))
        for maps in [refmap.get("mappings", {}), *refmap.get("data", {}).values()]:
            for _, mixin in group["recognise"] + group.get("with", []):
                if {mixin, mixin.replace("/", ".")} & maps.keys():
                    fail(f"{group['name']}: {group['refmap']} maps names of {mixin}")


def table(jars):
    lines = [
        "# Written by tools/graph_mixin_pins.py; see graph_mixins.rs for what each row means.",
    ]
    for group in GROUPS:
        jar = open_jar(jars, group["jar"], group["sha256"])
        check_group(group, jar)
        nested = open_nested(group, jar)
        if nested:
            check_nested(group, jar, nested)
        sha = lambda source, name: hashlib.sha256(source.read(name + ".class")).hexdigest()
        holder = lambda name: nested if nested and name + ".class" in nested.namelist() else jar
        lines.append(f"group\t{group['name']}")
        for kind in ("recognise", "with", "array-cache"):
            lines += [f"{kind}\t{target}\t{mixin}" for target, mixin in group.get(kind, [])]
        if "plugin" in group:
            lines.append(f"plugin\t{group['plugin']}")
        lines += [f"class\t{name}\t{sha(holder(name), name)}" for name in group["classes"]]
        lines.append(f"token\t{group['token']}")
        lines += [f"private\t{name}" for name in group.get("private", [])]
        for name, source in group.get("readers", {}).items():
            lines.append(f"reader\t{name}\t{sha(open_jar(jars, source), name)}")
        for kind in ("keep-method", "keep-field"):
            lines += [f"{kind}\t{owner}\t{name}" for owner, name in group.get(kind, [])]
        lines += [f"absent\t{name}" for name in group.get("absent", [])]
        if "refmap" in group:
            digest = hashlib.sha256(jar.read(group["refmap"])).hexdigest()
            lines.append(f"refmap\t{group['refmap']}\t{digest}")
    return "\n".join(lines) + "\n"


def classes(data, label):
    with zipfile.ZipFile(io.BytesIO(data)) as jar:
        for name in jar.namelist():
            if name.endswith(".jar"):
                yield from classes(jar.read(name), name)
            elif name.endswith(".class"):
                yield label, name.removesuffix(".class"), jar.read(name)


def outsiders(pack):
    """The classes `NameScan` would hold against a group: the same two rules."""
    found = 0
    mixin = b"Lorg/spongepowered/asm/mixin/Mixin;"
    spellings = lambda name: (name.encode(), name.replace("/", ".").encode())
    for path in pack:
        for label, name, data in classes(path.read_bytes(), path.name):
            for group in GROUPS:
                if not (group.get("recognise") or group.get("array-cache")) or name in group["classes"]:
                    continue
                if group["token"].encode() not in data or name in group.get("readers", {}):
                    continue
                hits = [n for n in group.get("private", []) if any(s in data for s in spellings(n))]
                if not hits and mixin in data:
                    hits = [n for n in group["classes"] if any(s in data for s in spellings(n))]
                if hits:
                    found += 1
                    print(f"{group['name']}: {label}: {name} names {hits[0]}")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--jars", type=pathlib.Path, required=True)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--pack", type=pathlib.Path, nargs="*", default=[])
    args = parser.parse_args()
    text = table(args.jars)
    if not args.check:
        TABLE.write_text(text)
        print(f"wrote {TABLE}")
    elif TABLE.read_text() != text:
        fail(f"{TABLE} is not what the jars give; run without --check")
    else:
        print("the committed table matches the jars")
    if args.pack:
        found = outsiders(args.pack)
        print(f"{found} classes of the pack name a recognised mixin's own types")
        sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()
