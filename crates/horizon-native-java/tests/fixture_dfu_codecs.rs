#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
const PROBE: &str = include_str!("fixtures/dfu_codecs/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/dfu_codecs/java25.txt");
fn fixture() -> javac_fixture::Fixture {
    let sources = [
        (
            "com/mojang/datafixers/Products.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/Products.java"),
        ),
        (
            "com/mojang/datafixers/kinds/App.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/kinds/App.java"),
        ),
        (
            "com/mojang/datafixers/util/Either.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/util/Either.java"),
        ),
        (
            "com/mojang/datafixers/util/Function3.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/util/Function3.java"),
        ),
        (
            "com/mojang/datafixers/util/Function8.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/util/Function8.java"),
        ),
        (
            "com/mojang/datafixers/util/Pair.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/datafixers/util/Pair.java"),
        ),
        (
            "com/mojang/serialization/Codec.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/Codec.java"),
        ),
        (
            "com/mojang/serialization/DataResult.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/DataResult.java"),
        ),
        (
            "com/mojang/serialization/DynamicOps.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/DynamicOps.java"),
        ),
        (
            "com/mojang/serialization/Lifecycle.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/Lifecycle.java"),
        ),
        (
            "com/mojang/serialization/MapCodec.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/MapCodec.java"),
        ),
        (
            "com/mojang/serialization/MapLike.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/MapLike.java"),
        ),
        (
            "com/mojang/serialization/RecordBuilder.java",
            include_str!("fixtures/host_codecs/stubs/com/mojang/serialization/RecordBuilder.java"),
        ),
        (
            "com/mojang/serialization/codecs/PrimitiveCodec.java",
            include_str!(
                "fixtures/host_codecs/stubs/com/mojang/serialization/codecs/PrimitiveCodec.java"
            ),
        ),
        (
            "com/mojang/serialization/codecs/RecordCodecBuilder.java",
            include_str!(
                "fixtures/host_codecs/stubs/com/mojang/serialization/codecs/RecordCodecBuilder.java"
            ),
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java",
            include_str!(
                "fixtures/host_codecs/stubs/net/minecraft/network/codec/ByteBufCodecs.java"
            ),
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java",
            include_str!("fixtures/host_codecs/stubs/net/minecraft/network/codec/StreamCodec.java"),
        ),
        (
            "net/minecraft/resources/Identifier.java",
            include_str!("fixtures/host_codecs/stubs/net/minecraft/resources/Identifier.java"),
        ),
        (
            "net/minecraft/util/StringRepresentable.java",
            include_str!("fixtures/host_codecs/stubs/net/minecraft/util/StringRepresentable.java"),
        ),
        ("demo/Probe.java", PROBE),
    ];
    javac_fixture::Fixture::build("dfu_codecs", &sources)
}
#[test]
fn construction_matches_java25() {
    let f = fixture();
    let mut host = f.jar.seed_host(StdHost::new());
    assert_eq!(f.text_on(&mut host, "rows"), JAVA25);
    assert_eq!(host.unknown_host_calls(), vec![]);
}

/// B3 oracle reflection test: `HostKind::OpaqueCodec` (`OPAQUE_CODEC_CLASS_SIDE`) and
/// `HostKind::StreamCodec` (`STREAM_CODEC_CLASS_SIDE`) own every exact DFU/StreamCodec class so
/// `getSuperclass` matches Java 25 (`26.3.jar` + `datafixerupper-10.0.21.jar`, 2026-12-09) with 0
/// counts, and `getSimpleName` / `getCanonicalName` / `isAnonymousClass` / `getInterfaces` are
/// counted instead of falling through to wrong generic answers.
#[test]
fn opaque_and_static_stream_codec_class_sides_match_java25_or_count() {
    let probe = r#"package demo;
import com.mojang.serialization.Codec;
import net.minecraft.core.BlockPos;
import net.minecraft.core.UUIDUtil;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;

public final class ReflectProbe {
    private static Class<?> cls(String which) {
        return switch (which) {
            case "mapCodecCodec" -> BlockPredicate.CODEC.getClass();
            case "enumCodec" -> AttributeModifier.Operation.CODEC.getClass();
            case "recursiveCodec" -> ItemStack.CODEC.getClass();
            case "codec1" -> BlockState.FULL_CODEC.getClass();
            case "codec2" -> BlockState.CODEC.getClass();
            case "bbBool" -> ByteBufCodecs.BOOL.getClass();
            case "bbVec3f" -> ByteBufCodecs.VECTOR3F.getClass();
            case "itemStackSc" -> ItemStack.STREAM_CODEC.getClass();
            case "uuidSc" -> UUIDUtil.STREAM_CODEC.getClass();
            case "blockPosSc" -> BlockPos.STREAM_CODEC.getClass();
            default -> throw new IllegalArgumentException(which);
        };
    }
    public static String superclassOf(String which) {
        Class<?> sup = cls(which).getSuperclass();
        return sup == null ? "null" : sup.getName();
    }
    public static String simpleNameOf(String which) {
        return String.valueOf(cls(which).getSimpleName());
    }
    public static String canonicalNameOf(String which) {
        return String.valueOf(cls(which).getCanonicalName());
    }
    public static String isAnonymousOf(String which) {
        return String.valueOf(cls(which).isAnonymousClass());
    }
    public static String interfacesOf(String which) {
        return String.valueOf(cls(which).getInterfaces().length);
    }
}
"#;
    let sources = [
        (
            "com/mojang/serialization/Codec.java",
            "package com.mojang.serialization; public interface Codec<A> {}",
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java",
            "package net.minecraft.network.codec; public interface StreamCodec<B, V> {}",
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java",
            "package net.minecraft.network.codec; public interface ByteBufCodecs { StreamCodec<Object, Boolean> BOOL = null; StreamCodec<Object, Object> VECTOR3F = null; }",
        ),
        (
            "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate.java",
            "package net.minecraft.world.level.levelgen.blockpredicates; import com.mojang.serialization.Codec; public interface BlockPredicate { Codec<BlockPredicate> CODEC = null; }",
        ),
        (
            "net/minecraft/world/entity/ai/attributes/AttributeModifier.java",
            "package net.minecraft.world.entity.ai.attributes; import com.mojang.serialization.Codec; public final class AttributeModifier { public enum Operation { ADD; public static final Codec<Operation> CODEC = null; } }",
        ),
        (
            "net/minecraft/world/item/ItemStack.java",
            "package net.minecraft.world.item; import com.mojang.serialization.Codec; import net.minecraft.network.codec.StreamCodec; public final class ItemStack { public static final Codec<ItemStack> CODEC = null; public static final StreamCodec<Object, ItemStack> STREAM_CODEC = null; }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockState.java",
            "package net.minecraft.world.level.block.state; import com.mojang.serialization.Codec; public final class BlockState { public static final Codec<BlockState> CODEC = null; public static final Codec<BlockState> FULL_CODEC = null; }",
        ),
        (
            "net/minecraft/core/UUIDUtil.java",
            "package net.minecraft.core; import net.minecraft.network.codec.StreamCodec; public final class UUIDUtil { public static final StreamCodec<Object, java.util.UUID> STREAM_CODEC = null; }",
        ),
        (
            "net/minecraft/core/BlockPos.java",
            "package net.minecraft.core; import net.minecraft.network.codec.StreamCodec; public class BlockPos { public static final StreamCodec<Object, BlockPos> STREAM_CODEC = null; }",
        ),
        ("demo/ReflectProbe.java", probe),
    ];
    let f = javac_fixture::Fixture::build("dfu_codec_class_sides", &sources);

    // Java 25 oracle (`26.3.jar` + `datafixerupper-10.0.21.jar`, 2026-12-09):
    //   MapCodec$MapCodecCodec -> java.lang.Record
    //   StringRepresentable$EnumCodec -> net.minecraft.util.StringRepresentable$StringRepresentableCodec
    //   Codec$RecursiveCodec, Codec$1, Codec$2, ByteBufCodecs$1/$22, ItemStack$2, UUIDUtil$1, BlockPos$1 -> java.lang.Object
    let cases = [
        ("mapCodecCodec", "java.lang.Record"),
        (
            "enumCodec",
            "net.minecraft.util.StringRepresentable$StringRepresentableCodec",
        ),
        ("recursiveCodec", "java.lang.Object"),
        ("codec1", "java.lang.Object"),
        ("codec2", "java.lang.Object"),
        ("bbBool", "java.lang.Object"),
        ("bbVec3f", "java.lang.Object"),
        ("itemStackSc", "java.lang.Object"),
        ("uuidSc", "java.lang.Object"),
        ("blockPosSc", "java.lang.Object"),
    ];
    for (which, expected_super) in cases {
        let mut host = f.jar.seed_host(StdHost::new());
        let arg = horizon_native_java::Value::Ref(Some(which.to_owned()));
        let got = f
            .jar
            .invoke_method_with_args(
                "demo/ReflectProbe",
                "superclassOf",
                "(Ljava/lang/String;)Ljava/lang/String;",
                None,
                std::slice::from_ref(&arg),
                &mut host,
            )
            .unwrap();
        assert_eq!(
            got,
            horizon_native_java::Value::Ref(Some(expected_super.to_owned())),
            "{which}.getSuperclass()"
        );
        assert!(
            host.unknown_host_calls().is_empty(),
            "{which}.getSuperclass() had unknown calls: {:?}",
            host.unknown_host_calls()
        );

        for (method, expected_counted) in [
            (
                "simpleNameOf",
                "java/lang/Class#getSimpleName()Ljava/lang/String;",
            ),
            (
                "canonicalNameOf",
                "java/lang/Class#getCanonicalName()Ljava/lang/String;",
            ),
            ("isAnonymousOf", "java/lang/Class#isAnonymousClass()Z"),
            (
                "interfacesOf",
                "java/lang/Class#getInterfaces()[Ljava/lang/Class;",
            ),
        ] {
            let mut h = f.jar.seed_host(StdHost::new());
            let _ = f.jar.invoke_method_with_args(
                "demo/ReflectProbe",
                method,
                "(Ljava/lang/String;)Ljava/lang/String;",
                None,
                std::slice::from_ref(&arg),
                &mut h,
            );
            assert!(
                h.unknown_host_calls()
                    .iter()
                    .any(|(call, _)| call == expected_counted),
                "{which}.{method} must be counted ({expected_counted}), got {:?}",
                h.unknown_host_calls()
            );
        }
    }
}
