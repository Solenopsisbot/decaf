//! Oracle-backed tests for DFU numeric decoding across `JsonOps` (raw JSON text / Gson
//! `LazilyParsedNumber`), `NbtOps` (`NumericTag`), pre-parsed `serde_json::Value` (counting
//! ambiguous midpoints / float-to-int conversions), and recipe JSON files (N3).
//!
//! Expected values come from running real MC 26.3 + DFU 10.0.21 + Gson 2.14.0 (`server-26.3.jar`)
//! under `unshare -rn`.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{Boxed, DfuCodecResult, Nbt, StdHost, Value};

const STUBS: &[(&str, &str)] = &[
    (
        "com/mojang/serialization/Codec.java",
        r#"package com.mojang.serialization;
import com.mojang.serialization.codecs.PrimitiveCodec;
public interface Codec<A> {
  PrimitiveCodec<Boolean> BOOL = null;
  PrimitiveCodec<Byte> BYTE = null;
  PrimitiveCodec<Short> SHORT = null;
  PrimitiveCodec<Integer> INT = null;
  PrimitiveCodec<Long> LONG = null;
  PrimitiveCodec<Float> FLOAT = null;
  PrimitiveCodec<Double> DOUBLE = null;
  PrimitiveCodec<String> STRING = null;
  MapCodec<A> fieldOf(String name);
}
"#,
    ),
    (
        "com/mojang/serialization/codecs/PrimitiveCodec.java",
        "package com.mojang.serialization.codecs; import com.mojang.serialization.Codec; public interface PrimitiveCodec<A> extends Codec<A> {}",
    ),
    (
        "com/mojang/serialization/MapCodec.java",
        r#"package com.mojang.serialization;
import java.util.function.Function;
import com.mojang.serialization.codecs.RecordCodecBuilder;
public abstract class MapCodec<A> {
  public <O> RecordCodecBuilder<O, A> forGetter(Function<O, A> getter) { throw new AssertionError(); }
  public Codec<A> codec() { throw new AssertionError(); }
}
"#,
    ),
    (
        "com/mojang/datafixers/kinds/App.java",
        "package com.mojang.datafixers.kinds; public interface App<F, Mu> {}",
    ),
    (
        "com/mojang/datafixers/util/Function3.java",
        "package com.mojang.datafixers.util; public interface Function3<T1, T2, T3, R> { R apply(T1 t1, T2 t2, T3 t3); }",
    ),
    (
        "com/mojang/datafixers/Products.java",
        r#"package com.mojang.datafixers;
import com.mojang.datafixers.kinds.App;
import com.mojang.datafixers.util.Function3;
public final class Products {
  public static final class P3<F, T1, T2, T3> {
    public <R> App<F, R> apply(Object instance, Function3<T1, T2, T3, R> function) { throw new AssertionError(); }
  }
}
"#,
    ),
    (
        "com/mojang/serialization/codecs/RecordCodecBuilder.java",
        r#"package com.mojang.serialization.codecs;
import java.util.function.Function;
import com.mojang.datafixers.Products;
import com.mojang.datafixers.kinds.App;
import com.mojang.serialization.MapCodec;
public final class RecordCodecBuilder<O, P> implements App<RecordCodecBuilder.Mu<O>, P> {
  public static final class Mu<O> {}
  public static final class Instance<O> {
    public <T1, T2, T3> Products.P3<Mu<O>, T1, T2, T3> group(App<Mu<O>, T1> t1, App<Mu<O>, T2> t2, App<Mu<O>, T3> t3) { throw new AssertionError(); }
  }
  public static <O> MapCodec<O> mapCodec(Function<Instance<O>, ? extends App<Mu<O>, O>> builder) { throw new AssertionError(); }
}
"#,
    ),
    (
        "net/minecraft/util/ExtraCodecs.java",
        r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
public final class ExtraCodecs {
  public static final Codec<Integer> POSITIVE_INT = null;
  public static final Codec<Integer> NON_NEGATIVE_INT = null;
  public static Codec<Integer> intRange(int min, int max) { throw new AssertionError(); }
}
"#,
    ),
    (
        "net/minecraft/resources/Identifier.java",
        r#"package net.minecraft.resources;
public final class Identifier {
  public static Identifier parse(String s) { throw new AssertionError(); }
  public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
}
"#,
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        r#"package net.minecraft.resources;
public final class ResourceKey<T> {
  public static <T> ResourceKey<T> create(ResourceKey<?> registry, Identifier id) { throw new AssertionError(); }
}
"#,
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        "package net.minecraft.core.registries; import net.minecraft.resources.ResourceKey; public final class Registries { public static final ResourceKey<?> RECIPE = null; }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import net.minecraft.resources.Identifier; public interface Registry<T> { static <V, T extends V> T register(Registry<V> reg, Identifier id, T val) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.core.Registry;
import net.minecraft.world.item.crafting.RecipeSerializer;
import net.minecraft.world.item.crafting.RecipeType;
public final class BuiltInRegistries {
  public static final Registry<RecipeSerializer<?>> RECIPE_SERIALIZER = null;
  public static final Registry<RecipeType<?>> RECIPE_TYPE = null;
}
"#,
    ),
    (
        "net/minecraft/network/codec/StreamCodec.java",
        "package net.minecraft.network.codec; public interface StreamCodec<B, V> {}",
    ),
    (
        "net/minecraft/world/item/crafting/RecipeType.java",
        "package net.minecraft.world.item.crafting; public interface RecipeType<T extends Recipe<?>> {}",
    ),
    (
        "net/minecraft/world/item/crafting/Recipe.java",
        "package net.minecraft.world.item.crafting; public interface Recipe<T> { RecipeType<? extends Recipe<T>> getType(); }",
    ),
    (
        "net/minecraft/world/item/crafting/RecipeHolder.java",
        "package net.minecraft.world.item.crafting; public record RecipeHolder<T extends Recipe<?>>(Object id, T value) {}",
    ),
    (
        "net/minecraft/world/item/crafting/RecipeSerializer.java",
        r#"package net.minecraft.world.item.crafting;
import com.mojang.serialization.MapCodec;
import net.minecraft.network.codec.StreamCodec;
public final class RecipeSerializer<T extends Recipe<?>> {
  public RecipeSerializer(MapCodec<T> codec, StreamCodec<?, T> streamCodec) {}
}
"#,
    ),
    (
        "net/minecraft/world/item/crafting/RecipeManager.java",
        r#"package net.minecraft.world.item.crafting;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public final class RecipeManager {
  public Optional<RecipeHolder<?>> byKey(ResourceKey<?> key) { throw new AssertionError(); }
}
"#,
    ),
    (
        "net/minecraft/server/MinecraftServer.java",
        "package net.minecraft.server; import net.minecraft.world.item.crafting.RecipeManager; public final class MinecraftServer { public RecipeManager getRecipeManager() { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/server/level/ServerLevel.java",
        "package net.minecraft.server.level; import net.minecraft.server.MinecraftServer; public final class ServerLevel { public MinecraftServer getServer() { throw new AssertionError(); } }",
    ),
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "demo/NumberCodecs.java",
        r#"package demo;
import com.mojang.serialization.Codec;
import net.minecraft.util.ExtraCodecs;
public final class NumberCodecs {
  public static Codec<Byte> byteCodec() { return Codec.BYTE; }
  public static Codec<Short> shortCodec() { return Codec.SHORT; }
  public static Codec<Integer> intCodec() { return Codec.INT; }
  public static Codec<Long> longCodec() { return Codec.LONG; }
  public static Codec<Float> floatCodec() { return Codec.FLOAT; }
  public static Codec<Double> doubleCodec() { return Codec.DOUBLE; }
  public static Codec<Integer> positiveIntCodec() { return ExtraCodecs.POSITIVE_INT; }
  public static Codec<Integer> nonNegativeIntCodec() { return ExtraCodecs.NON_NEGATIVE_INT; }
  public static Codec<Integer> range1To99Codec() { return ExtraCodecs.intRange(1, 99); }
}
"#,
    ),
];

fn codec(fixture: &javac_fixture::Fixture, host: &mut StdHost, method: &str) -> Value {
    fixture
        .jar
        .invoke_method_with_args(
            "demo/NumberCodecs",
            method,
            "()Lcom/mojang/serialization/Codec;",
            None,
            &[],
            host,
        )
        .unwrap_or_else(|e| panic!("NumberCodecs.{method}: {e:?}"))
}

#[test]
fn json_str_decode_matches_real_dfu_jsonops_oracle() {
    let fixture = javac_fixture::Fixture::build("dfu_numbers_json_str", STUBS);
    let mut host = fixture.jar.seed_host(StdHost::new());

    let c_byte = codec(&fixture, &mut host, "byteCodec");
    let c_short = codec(&fixture, &mut host, "shortCodec");
    let c_int = codec(&fixture, &mut host, "intCodec");
    let c_long = codec(&fixture, &mut host, "longCodec");
    let c_float = codec(&fixture, &mut host, "floatCodec");
    let c_double = codec(&fixture, &mut host, "doubleCodec");
    let c_pos = codec(&fixture, &mut host, "positiveIntCodec");
    let c_nonneg = codec(&fixture, &mut host, "nonNegativeIntCodec");
    let c_range = codec(&fixture, &mut host, "range1To99Codec");

    // Exact single-rounded Codec.FLOAT cases (oracle: server-26.3.jar DFU 10.0.21 + Gson 2.14.0).
    let float_cases: &[(&str, u32)] = &[
        ("1.00000005960464478", 0x3f80_0001),
        ("3.4028235677973366e38", 0x7f7f_ffff),
        ("3.4028235677973367e38", 0x7f80_0000),
        ("-3.4028235677973366e38", 0xff7f_ffff),
        ("7.006492321624085e-46", 0x0000_0000),
        ("7.006492321624086e-46", 0x0000_0001),
        ("18014399583223809", 0x5a80_0001),
        ("-0", 0x8000_0000),
        ("-0.0", 0x8000_0000),
        ("-1e-10000", 0x8000_0000),
        ("1e10000", 0x7f80_0000),
        ("1e309", 0x7f80_0000),
    ];
    for &(raw, expected_bits) in float_cases {
        let got = fixture
            .jar
            .decode_dfu_codec_json_str(&c_float, raw, &mut host)
            .unwrap();
        assert_eq!(
            got,
            DfuCodecResult::Ok(Value::Boxed(Boxed::Float(expected_bits))),
            "Codec.FLOAT({raw})"
        );
    }

    // Exact Codec.DOUBLE cases.
    let double_cases: &[(&str, u64)] = &[
        ("1.00000005960464478", 0x3ff0_0000_1000_0000),
        ("3.4028235677973366e38", 0x47ef_ffff_f000_0000),
        ("-0", 0x8000_0000_0000_0000),
        ("1e10000", 0x7ff0_0000_0000_0000),
        ("1e309", 0x7ff0_0000_0000_0000),
    ];
    for &(raw, expected_bits) in double_cases {
        let got = fixture
            .jar
            .decode_dfu_codec_json_str(&c_double, raw, &mut host)
            .unwrap();
        match got {
            DfuCodecResult::Ok(Value::Float(v)) => {
                assert_eq!(v.to_bits(), expected_bits, "Codec.DOUBLE({raw})");
            }
            other => panic!("Codec.DOUBLE({raw}): unexpected {other:?}"),
        }
    }

    // Exact LazilyParsedNumber integer cases (BigDecimal low-bits fallback).
    let int_cases: &[(&str, i8, i16, i32, i64)] = &[
        ("1e20", 0, 0, 1_661_992_960, 7_766_279_631_452_241_920),
        ("-1e20", 0, 0, -1_661_992_960, -7_766_279_631_452_241_920),
        (
            "3.4028235677973366e38",
            0,
            0,
            -377_487_360,
            4_220_827_102_007_525_376,
        ),
        ("0.99999999999999999", 0, 0, 0, 0),
        ("-0.99999999999999999", 0, 0, 0, 0),
        ("1.2", 1, 1, 1, 1),
        ("-1.9", -1, -1, -1, -1),
        ("-0", 0, 0, 0, 0),
        ("0.00e10000", 0, 0, 0, 0),
        ("1e309", 0, 0, 0, 0),
        ("9223372036854775808", 0, 0, 0, i64::MIN),
        ("18446744073709551615", -1, -1, -1, -1),
    ];
    for &(raw, b, s, i, l) in int_cases {
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_byte, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Boxed(Boxed::Byte(b))),
            "Codec.BYTE({raw})"
        );
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_short, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Boxed(Boxed::Short(s))),
            "Codec.SHORT({raw})"
        );
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_int, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(i))),
            "Codec.INT({raw})"
        );
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_long, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Long(l)),
            "Codec.LONG({raw})"
        );
    }

    // ExtraCodecs integer range / sign codecs use the exact same integer conversion.
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json_str(&c_pos, "1e20", &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(1_661_992_960)))
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json_str(&c_pos, "0.99999999999999999", &mut host)
            .unwrap(),
        DfuCodecResult::Error {
            message: "Value must be positive: 0".into(),
            partial: None,
        }
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json_str(&c_nonneg, "-0.99999999999999999", &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(0)))
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json_str(&c_range, "1e20", &mut host)
            .unwrap(),
        DfuCodecResult::Error {
            message: "Value must be within range [1;99]: 1661992960".into(),
            partial: None,
        }
    );

    // Exact Gson 2.14.0 `JsonReader.peekNumber()` quirks (Oracle7 & Oracle8):
    // 1. 1024-char buffer limit: len <= 1023 is a number, len >= 1024 becomes an
    //    unquoted string (DataResult::Error("Not a number: ...") in lenient JsonOps).
    // 2. Negated-i64 accumulator wrap to 0 followed by another integer digit
    //    (184467440737095516160, 1 + 65 zeros, etc.) becomes an unquoted string.
    let ones_1022 = "1".repeat(1022);
    let ones_1023 = "1".repeat(1023);
    let ones_1024 = "1".repeat(1024);
    let frac_1023 = format!("1.{}", "0".repeat(1021));
    let frac_1024 = format!("1.{}", "0".repeat(1022));
    let pow63 = format!("1{}", "0".repeat(63));
    let pow64 = format!("1{}", "0".repeat(64));
    let pow65 = format!("1{}", "0".repeat(65));
    let neg_pow65 = format!("-1{}", "0".repeat(65));
    let pow66_frac = format!("1{}.5", "0".repeat(66));
    let pow66_exp = format!("1{}e1", "0".repeat(66));

    for (raw, expected_long, expected_int) in [
        (
            ones_1022.as_str(),
            8_198_552_921_648_689_607_i64,
            -954_437_177_i32,
        ),
        (
            ones_1023.as_str(),
            8_198_552_921_648_689_607_i64,
            -954_437_177_i32,
        ),
        (frac_1023.as_str(), 1_i64, 1_i32),
        (pow63.as_str(), i64::MIN, 0_i32),
        (pow64.as_str(), 0_i64, 0_i32),
        ("18446744073709551616", 0_i64, 0_i32),
    ] {
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_long, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Long(expected_long)),
            "Codec.LONG({raw})"
        );
        assert_eq!(
            fixture
                .jar
                .decode_dfu_codec_json_str(&c_int, raw, &mut host)
                .unwrap(),
            DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(expected_int))),
            "Codec.INT({raw})"
        );
    }

    for rejected in [
        ones_1024.as_str(),
        frac_1024.as_str(),
        pow65.as_str(),
        neg_pow65.as_str(),
        pow66_frac.as_str(),
        pow66_exp.as_str(),
        "184467440737095516160",
        "184467440737095516161",
        "-184467440737095516160",
        "368934881474191032320",
    ] {
        for (label, c) in [
            ("LONG", &c_long),
            ("INT", &c_int),
            ("FLOAT", &c_float),
            ("DOUBLE", &c_double),
        ] {
            let got = fixture
                .jar
                .decode_dfu_codec_json_str(c, rejected, &mut host)
                .unwrap();
            assert!(
                matches!(got, DfuCodecResult::Error { .. }),
                "Gson 2.14 peekNumber rejects {rejected} as unquoted string for Codec.{label}, got {got:?}"
            );
        }
    }

    // Every case above matched real DFU with ZERO counted calls.
    assert!(
        host.unknown_host_calls().is_empty(),
        "unexpected counts: {:?}",
        host.unknown_host_calls()
    );

    // Gson NumberLimits throws NumberFormatException on |scale| >= 10000 for int/long:
    // Decaf must count (Unmodelled) rather than invent a value.
    for raw in ["1e10000", "1e-10000", "1.0e-9999", "-1e-10000"] {
        let before = host.unknown_host_call_count();
        let res = fixture
            .jar
            .decode_dfu_codec_json_str(&c_int, raw, &mut host)
            .unwrap();
        assert!(
            matches!(res, DfuCodecResult::Unmodelled(_)),
            "Codec.INT({raw}) must be Unmodelled, got {res:?}"
        );
        assert_eq!(
            host.unknown_host_call_count(),
            before + 1,
            "Codec.INT({raw}) must count"
        );
    }
}

#[test]
fn serde_value_decode_counts_ambiguous_floats_and_stays_exact_otherwise() {
    let fixture = javac_fixture::Fixture::build("dfu_numbers_serde", STUBS);
    let mut host = fixture.jar.seed_host(StdHost::new());

    let c_int = codec(&fixture, &mut host, "intCodec");
    let c_long = codec(&fixture, &mut host, "longCodec");
    let c_float = codec(&fixture, &mut host, "floatCodec");
    let c_double = codec(&fixture, &mut host, "doubleCodec");

    // Exact integers and non-midpoint floats succeed with 0 counted calls.
    let int_json: serde_json::Value = serde_json::from_str("18014399583223809").unwrap();
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json(&c_float, &int_json, &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0x5a80_0001)))
    );
    let safe_float: serde_json::Value = serde_json::from_str("0.1").unwrap();
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json(&c_float, &safe_float, &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0.1_f32.to_bits())))
    );
    let neg_zero: serde_json::Value = serde_json::from_str("-0.0").unwrap();
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_json(&c_float, &neg_zero, &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0x8000_0000)))
    );
    let mid_for_double: serde_json::Value = serde_json::from_str("1.00000005960464478").unwrap();
    match fixture
        .jar
        .decode_dfu_codec_json(&c_double, &mid_for_double, &mut host)
        .unwrap()
    {
        DfuCodecResult::Ok(Value::Float(v)) => assert_eq!(v.to_bits(), 0x3ff0_0000_1000_0000),
        other => panic!("unexpected Codec.DOUBLE: {other:?}"),
    }
    assert!(host.unknown_host_calls().is_empty());

    // Pre-parsed serde_json floats at f32 midpoints must be counted (never double-rounded).
    for raw in [
        "1.00000005960464478",
        "3.4028235677973366e38",
        "7.006492321624085e-46",
    ] {
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        let before = host.unknown_host_call_count();
        let res = fixture
            .jar
            .decode_dfu_codec_json(&c_float, &v, &mut host)
            .unwrap();
        assert!(
            matches!(res, DfuCodecResult::Unmodelled(_)),
            "serde Codec.FLOAT({raw}) must be Unmodelled, got {res:?}"
        );
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    // Pre-parsed serde_json floats on integer codecs must be counted (never f.trunc() as i64).
    for raw in ["1e20", "0.99999999999999999", "1.0", "1.2"] {
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        for (label, c) in [("INT", &c_int), ("LONG", &c_long)] {
            let before = host.unknown_host_call_count();
            let res = fixture.jar.decode_dfu_codec_json(c, &v, &mut host).unwrap();
            assert!(
                matches!(res, DfuCodecResult::Unmodelled(_)),
                "serde Codec.{label}({raw}) must be Unmodelled, got {res:?}"
            );
            assert_eq!(host.unknown_host_call_count(), before + 1);
        }
    }
}

#[test]
fn nbt_decode_matches_real_mc263_nbtops_oracle() {
    let fixture = javac_fixture::Fixture::build("dfu_numbers_nbt", STUBS);
    let mut host = fixture.jar.seed_host(StdHost::new());

    let c_int = codec(&fixture, &mut host, "intCodec");
    let c_long = codec(&fixture, &mut host, "longCodec");
    let c_float = codec(&fixture, &mut host, "floatCodec");

    // DoubleTag(1e20) -> saturating Java (int)/(long), distinct from JSON LazilyParsedNumber!
    let nbt_1e20 = Nbt::Double(1e20_f64.to_bits());
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(&c_int, &nbt_1e20, &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(i32::MAX)))
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(&c_long, &nbt_1e20, &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Long(i64::MAX))
    );

    // DoubleTag(1.0000000596046448) -> Java (float)d == 1.0f; FloatTag(1.0000001f) -> 1.0000001f.
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(
                &c_float,
                &Nbt::Double(1.0000000596046448_f64.to_bits()),
                &mut host
            )
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0x3f80_0000)))
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(&c_float, &Nbt::Float(0x3f80_0001), &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0x3f80_0001)))
    );

    // FloatTag(NaN) keeps NaN on FLOAT and casts to 0 on INT.
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(&c_float, &Nbt::Float(f32::NAN.to_bits()), &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(f32::NAN.to_bits())))
    );
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(&c_int, &Nbt::Float(f32::NAN.to_bits()), &mut host)
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Integer(0)))
    );

    // LongTag((1L << 54) + (1L << 30) + 1) -> single-rounded Java (float)l == 0x5a800001.
    assert_eq!(
        fixture
            .jar
            .decode_dfu_codec_nbt(
                &c_float,
                &Nbt::Long((1_i64 << 54) + (1_i64 << 30) + 1),
                &mut host
            )
            .unwrap(),
        DfuCodecResult::Ok(Value::Boxed(Boxed::Float(0x5a80_0001)))
    );

    assert!(host.unknown_host_calls().is_empty());
}

#[test]
fn recipe_json_preserves_raw_number_text_and_counts_number_limits_overflow() {
    let mut sources = STUBS.to_vec();
    sources.push((
        "demo/NumRecipe.java",
        r#"package demo;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.item.crafting.Recipe;
import net.minecraft.world.item.crafting.RecipeSerializer;
import net.minecraft.world.item.crafting.RecipeType;

public final class NumRecipe implements Recipe<Object> {
  public static final RecipeType<NumRecipe> TYPE = new RecipeType<NumRecipe>() {};
  public static final MapCodec<NumRecipe> CODEC = RecordCodecBuilder.mapCodec(inst -> inst.group(
      Codec.FLOAT.fieldOf("f1").forGetter(r -> r.f1),
      Codec.FLOAT.fieldOf("f2").forGetter(r -> r.f2),
      Codec.INT.fieldOf("n").forGetter(r -> r.n)
  ).apply(inst, NumRecipe::new));
  public static final RecipeSerializer<NumRecipe> SERIALIZER = new RecipeSerializer<>(CODEC, null);

  public final float f1;
  public final float f2;
  public final int n;

  public NumRecipe(float f1, float f2, int n) {
    this.f1 = f1;
    this.f2 = f2;
    this.n = n;
  }

  @Override
  public RecipeType<? extends Recipe<Object>> getType() { return TYPE; }

  public String describe() {
    return Integer.toHexString(Float.floatToRawIntBits(f1))
        + "|" + Integer.toHexString(Float.floatToRawIntBits(f2))
        + "|" + n;
  }
}
"#,
    ));
    sources.push((
        "demo/Probe.java",
        r#"package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.item.crafting.RecipeHolder;
import net.minecraft.world.item.crafting.RecipeManager;
import java.util.Optional;

public final class Probe implements ModInitializer {
  @Override
  public void onInitialize() {
    Identifier id = Identifier.fromNamespaceAndPath("demo", "num");
    Registry.register(BuiltInRegistries.RECIPE_TYPE, id, NumRecipe.TYPE);
    Registry.register(BuiltInRegistries.RECIPE_SERIALIZER, id, NumRecipe.SERIALIZER);
  }

  public static String read(RecipeManager mgr, String name) {
    Optional<RecipeHolder<?>> found = mgr.byKey(
        ResourceKey.create(Registries.RECIPE, Identifier.fromNamespaceAndPath("demo", name)));
    if (found.isEmpty()) return "EMPTY";
    return ((NumRecipe) found.get().value()).describe();
  }
}
"#,
    ));

    let long1023_json = format!(
        r#"{{"type":"demo:num","f1":1.0,"f2":2.0,"n":{}}}"#,
        "1".repeat(1023)
    );
    let long1024_json = format!(
        r#"{{"type":"demo:num","f1":1.0,"f2":2.0,"n":{}}}"#,
        "1".repeat(1024)
    );
    let bom_json = "\u{feff}{\"type\":\"demo:num\",\"f1\":1.0,\"f2\":2.0,\"n\":42}";
    let extra: &[(&str, &[u8])] = &[
        (
            "data/demo/recipe/exact.json",
            br#"{"type":"demo:num","f1":1.00000005960464478,"f2":3.4028235677973366e38,"n":1e20}"#,
        ),
        (
            "data/demo/recipe/trunc.json",
            br#"{"type":"demo:num","f1":3.4028235677973367e38,"f2":7.006492321624086e-46,"n":0.99999999999999999}"#,
        ),
        (
            "data/demo/recipe/wrap.json",
            br#"{"type":"demo:num","f1":1.0,"f2":2.0,"n":184467440737095516160}"#,
        ),
        ("data/demo/recipe/long1023.json", long1023_json.as_bytes()),
        ("data/demo/recipe/long1024.json", long1024_json.as_bytes()),
        ("data/demo/recipe/bom.json", bom_json.as_bytes()),
    ];

    let fixture = javac_fixture::Fixture::build_with_mod_json_and_extra(
        "dfu_numbers_recipe_exact",
        &sources,
        r#"{"schemaVersion":1,"id":"demo","version":"1.0","entrypoints":{"main":["demo.Probe"]}}"#,
        extra,
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    fixture
        .jar
        .execute("demo/Probe", None, "main", &mut host)
        .unwrap();

    let mgr = Value::Host(horizon_native_java::HostRef::new(
        horizon_native_java::HostKind::GameValue,
        "game/recipe-manager",
    ));
    let exact = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "read",
            "(Lnet/minecraft/world/item/crafting/RecipeManager;Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[mgr.clone(), Value::Ref(Some("exact".into()))],
            &mut host,
        )
        .unwrap();
    assert_eq!(
        exact,
        Value::Ref(Some("3f800001|7f7fffff|1661992960".into()))
    );

    let trunc = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "read",
            "(Lnet/minecraft/world/item/crafting/RecipeManager;Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[mgr.clone(), Value::Ref(Some("trunc".into()))],
            &mut host,
        )
        .unwrap();
    assert_eq!(trunc, Value::Ref(Some("7f800000|1|0".into())));

    // Strict recipe parse rejects 184467440737095516160 (64-bit zero-wrap + digit)
    // and 1024-char numbers (Gson StrictJsonParser throws JsonSyntaxException ->
    // recipe is absent, matching MC 26.3), accepts 1023-char numbers, and accepts
    // a leading UTF-8 BOM (m3).
    for (name, expected) in [
        ("wrap", "EMPTY"),
        ("long1024", "EMPTY"),
        ("long1023", "3f800000|40000000|-954437177"),
        ("bom", "3f800000|40000000|42"),
    ] {
        let got = fixture
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                "read",
                "(Lnet/minecraft/world/item/crafting/RecipeManager;Ljava/lang/String;)Ljava/lang/String;",
                None,
                &[mgr.clone(), Value::Ref(Some(name.into()))],
                &mut host,
            )
            .unwrap();
        assert_eq!(got, Value::Ref(Some(expected.into())), "recipe {name}");
    }

    assert!(
        host.unknown_host_calls().is_empty(),
        "unexpected counts: {:?}",
        host.unknown_host_calls()
    );

    // A recipe with 1e10000 on Codec.INT hits Gson NumberLimits NFE -> counted via decodeRecipe.
    let overflow_extra: &[(&str, &[u8])] = &[(
        "data/demo/recipe/overflow.json",
        br#"{"type":"demo:num","f1":1.0,"f2":2.0,"n":1e10000}"#,
    )];
    let overflow_fixture = javac_fixture::Fixture::build_with_mod_json_and_extra(
        "dfu_numbers_recipe_overflow",
        &sources,
        r#"{"schemaVersion":1,"id":"demo","version":"1.0","entrypoints":{"main":["demo.Probe"]}}"#,
        overflow_extra,
    );
    let mut overflow_host = overflow_fixture.jar.seed_host(StdHost::new());
    overflow_fixture
        .jar
        .execute("demo/Probe", None, "main", &mut overflow_host)
        .unwrap();
    let overflow_res = overflow_fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "read",
        "(Lnet/minecraft/world/item/crafting/RecipeManager;Ljava/lang/String;)Ljava/lang/String;",
        None,
        &[mgr, Value::Ref(Some("overflow".into()))],
        &mut overflow_host,
    );
    assert!(
        matches!(
            overflow_res,
            Err(horizon_native_java::NativeError::UnknownValueUsed { .. })
        ),
        "expected counted unknown RecipeManager.byKey placeholder for 1e10000, got {overflow_res:?}"
    );
    assert!(
        overflow_host
            .unknown_host_calls()
            .iter()
            .any(|(k, _)| k.contains("RecipeManager#decodeRecipe(demo:num)V")),
        "expected counted decodeRecipe for 1e10000, got {:?}",
        overflow_host.unknown_host_calls()
    );
}
