//! Java 25 oracle for pure network codec construction.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::runtime::{NativeJar, StdHost, Value};

fn java_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            java_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "java")
        {
            out.push(path);
        }
    }
}

fn jar() -> &'static NativeJar {
    static JAR: OnceLock<NativeJar> = OnceLock::new();
    JAR.get_or_init(|| {
        use std::io::Write;

        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let fixtures = [
            manifest.join("tests/fixtures/stream_codecs"),
            manifest.join("../crates/horizon-native-java/tests/fixtures/stream_codecs"),
        ]
        .into_iter()
        .find(|dir| dir.join("demo/StreamCodecs.java").is_file())
        .expect("the fixture is in crates/horizon-native-java/tests/fixtures/stream_codecs");
        let scratch = std::env::temp_dir().join(format!(
            "horizon-native-java-stream-codecs-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        let classes = scratch.join("classes");
        std::fs::create_dir_all(&classes).unwrap();

        let mut sources = Vec::new();
        java_files(&fixtures.join("stubs"), &mut sources);
        java_files(&fixtures.join("demo"), &mut sources);
        let javac = std::env::var_os("JAVA_HOME")
            .map(|home| PathBuf::from(home).join("bin/javac"))
            .unwrap_or_else(|| "javac".into());
        let status = Command::new(javac)
            .args(["--release", "21", "-nowarn", "-d"])
            .arg(&classes)
            .args(&sources)
            .status()
            .expect("javac runs");
        assert!(status.success(), "stream-codecs fixture javac failed");

        let mut bytes = Vec::new();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        let mut class_files: Vec<PathBuf> = std::fs::read_dir(classes.join("demo"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        class_files.sort();
        for path in class_files {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            zip.start_file(format!("demo/{name}"), options).unwrap();
            zip.write_all(&std::fs::read(path).unwrap()).unwrap();
        }
        zip.finish().unwrap();
        let _ = std::fs::remove_dir_all(&scratch);
        NativeJar::from_bytes(&bytes).unwrap()
    })
}

#[test]
fn constructions_match_java_25_classes_and_identity() {
    let mut host = StdHost::new();
    let answer = jar().invoke_method_with_args(
        "demo/StreamCodecs",
        "constructions",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(answer, Ok(Value::Ref(Some(ref text))) if text == "net.minecraft.network.codec.StreamCodec$7|true|true|net.minecraft.network.codec.StreamCodec$8|true|true|net.minecraft.network.codec.StreamCodec$2|true|true|net.minecraft.network.protocol.common.custom.CustomPacketPayload$1|true|true|net.minecraft.network.codec.StreamCodec$1|true|true|net.minecraft.network.codec.StreamCodec$4|true|true|true|false|true|false"),
        "{answer:?}"
    );
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn codec_members_remain_counted() {
    let mut host = StdHost::new();
    let answer = jar().invoke_method_with_args(
        "demo/StreamCodecs",
        "countedMembers",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        matches!(answer, Ok(Value::Ref(Some(ref text))) if text == "done"),
        "{answer:?}"
    );
    // `toString` and `hashCode` on a modelled codec remain counted (no host model answers them).
    // `apply` is no longer counted here: `apply(null)` now throws the modelled NPE (see
    // `runtime_instance_call`), and `apply` with a modelled `CodecOperation` is answered exactly.
    // `dispatch` is now answered exactly as `StreamCodec$6` (verified against MC 26.3).
    for name in ["toString", "hashCode"] {
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call.contains(&format!("#{name}"))),
            "{name}: {:?}",
            host.unknown_host_calls()
        );
    }
    assert!(
        !host
            .unknown_host_calls()
            .iter()
            .any(|(call, _)| call.contains("#dispatch")),
        "dispatch must no longer be counted: {:?}",
        host.unknown_host_calls()
    );
}

#[test]
fn stream_codec_dispatch_constructs_exact_stream_codec_6_and_counts_use() {
    use crate::runtime::Host;
    let mut host = StdHost::new();
    let base = crate::runtime::stream_codec::static_call(
        &crate::runtime::MethodRef {
            owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
            name: "unit".into(),
            descriptor: "(Ljava/lang/Object;)Lnet/minecraft/network/codec/StreamCodec;".into(),
        },
        &[Value::Ref(Some("k".into()))],
        false,
    )
    .unwrap();
    let dispatch = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "dispatch".into(),
        descriptor:
            "(Ljava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/network/codec/StreamCodec;"
                .into(),
    };
    let dispatched = crate::runtime::stream_codec::instance_call(
        &dispatch,
        &base,
        &[Value::Ref(None), Value::Ref(None)],
        false,
    )
    .expect("dispatch must be modelled")
    .unwrap();
    let Value::Host(handle) = &dispatched else {
        panic!("expected Host StreamCodec, got {dispatched:?}");
    };
    assert_eq!(
        handle.class(),
        Some("net/minecraft/network/codec/StreamCodec$6")
    );
    // Calling decode/encode on a dispatched codec stays unmodelled (counted on StdHost).
    let decode = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "decode".into(),
        descriptor: "(Ljava/lang/Object;)Ljava/lang/Object;".into(),
    };
    assert!(
        crate::runtime::stream_codec::instance_call(&decode, &dispatched, &[Value::Ref(None)], false)
            .is_none(),
        "decode on StreamCodec$6 must remain unmodelled"
    );
    let before = host.unknown_host_call_count();
    let _ = host.invoke_instance(&decode, &dispatched, &[Value::Ref(None)]);
    assert_eq!(host.unknown_host_call_count(), before + 1);
}

/// REI's `serializerStreamCodec().cast().dispatch(..)`: the receiver is the jar's own codec, so
/// the call reaches `StdHost::invoke_instance` on both runtimes.
#[test]
fn jar_codec_defaults_keep_the_jar_codec_and_count_only_unknowns() {
    use crate::runtime::Host;
    use crate::runtime::host_ref::{HostKind, HostRef};
    const RETURNS: &str = "Lnet/minecraft/network/codec/StreamCodec;";
    const FUNCTIONS: &str = "(Ljava/util/function/Function;Ljava/util/function/Function;)";
    let method = |owner: &str, name: &str, descriptor: String| crate::runtime::MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor,
    };
    let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
    let stream = crate::runtime::stream_codec::STREAM_CODEC;
    let own = object("demo/Registry$1#1");
    let functions = [object("demo/Type#2"), object("demo/Codecs#3")];
    let cast = method(stream, "cast", format!("(){RETURNS}"));
    let dispatch = method(stream, "dispatch", format!("{FUNCTIONS}{RETURNS}"));
    let map = method(stream, "map", format!("{FUNCTIONS}{RETURNS}"));

    let mut host = StdHost::new();
    assert_eq!(host.invoke_instance(&cast, &own, &[]).unwrap(), own);
    for (call, class) in [(&map, "4"), (&dispatch, "6")] {
        let first = host.invoke_instance(call, &own, &functions).unwrap();
        let again = host.invoke_instance(call, &own, &functions).unwrap();
        assert_ne!(first, again, "each call allocates");
        let Value::Host(handle) = &first else {
            panic!("expected a codec, got {first:?}");
        };
        assert_eq!(handle.kind(), HostKind::StreamCodec);
        let class = format!("net/minecraft/network/codec/StreamCodec${class}");
        assert_eq!(handle.class(), Some(class.as_str()));
        let [_, _, receiver, one, two] = handle.held() else {
            panic!(
                "expected the receiver and two functions: {:?}",
                handle.held()
            );
        };
        assert_eq!(
            (receiver, one, two),
            (&own, &functions[0], &functions[1]),
            "the original operands, in order"
        );
    }
    // Neither default checks its functions for null.
    let nulls = [Value::Ref(None), Value::Ref(None)];
    host.invoke_instance(&dispatch, &own, &nulls).unwrap();
    assert_eq!(host.unknown_host_calls(), Vec::<(String, usize)>::new());

    // Another owner, wire calls and another descriptor are not these defaults.
    let other = method("demo/Other", "cast", format!("(){RETURNS}"));
    assert!(crate::runtime::stream_codec::jar_receiver_call(&other, &own, &[]).is_none());
    for (call, args) in [
        (
            method(
                stream,
                "decode",
                "(Ljava/lang/Object;)Ljava/lang/Object;".into(),
            ),
            &nulls[..1],
        ),
        (
            method(
                stream,
                "dispatch",
                format!("(Ljava/util/function/Function;){RETURNS}"),
            ),
            &nulls[..1],
        ),
    ] {
        assert!(crate::runtime::stream_codec::jar_receiver_call(&call, &own, args).is_none());
        let before = host.unknown_host_call_count();
        let _ = host.invoke_instance(&call, &own, args);
        assert_eq!(host.unknown_host_call_count(), before + 1, "{call:?}");
    }

    // An operand nobody knows is never stored in a codec, nor is an unknown receiver one.
    let unknown = Value::Host(HostRef::new(
        HostKind::UnknownValue,
        r#"["demo/Foo","bar","()Ljava/util/function/Function;"]"#,
    ));
    for args in [
        [unknown.clone(), functions[1].clone()],
        [functions[0].clone(), unknown.clone()],
    ] {
        assert!(crate::runtime::stream_codec::jar_receiver_call(&dispatch, &own, &args).is_none());
        assert!(!matches!(
            host.invoke_instance(&dispatch, &own, &args),
            Ok(Value::Host(handle)) if handle.kind() == HostKind::StreamCodec
        ));
    }
    assert!(crate::runtime::stream_codec::jar_receiver_call(&cast, &unknown, &[]).is_none());
    assert!(host.invoke_instance(&cast, &unknown, &[]).is_err());
}

#[test]
fn stream_codec_string_forgery_stays_a_string() {
    use crate::runtime::Host;
    let mut host = StdHost::new();
    let codec = crate::runtime::stream_codec::static_call(
        &crate::runtime::MethodRef {
            owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
            name: "composite".into(),
            descriptor: "(Lnet/minecraft/network/codec/StreamCodec;Ljava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/network/codec/StreamCodec;".into(),
        },
        &[Value::Ref(None), Value::Ref(None), Value::Ref(None)],
        false,
    ).unwrap();
    let key = match codec {
        Value::Host(ref handle) => handle.key().to_owned(),
        other => panic!("expected host codec, got {other:?}"),
    };
    let forged = Value::Ref(Some(key));
    let call = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "map".into(),
        descriptor: "(Ljava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/network/codec/StreamCodec;".into(),
    };
    let _ = host.invoke_instance(&call, &forged, &[Value::Ref(None), Value::Ref(None)]);
    assert!(
        host.unknown_host_calls()
            .iter()
            .any(|(entry, _)| entry.contains("#map"))
    );
}

#[test]
fn codec_construction_retains_callback_handles() {
    let host = StdHost::new();
    let callback = Value::Host(crate::runtime::host_ref::HostRef::new(
        crate::runtime::HostKind::JarObject,
        "callback#lambda",
    ));
    let codec = crate::runtime::stream_codec::static_call(
        &crate::runtime::MethodRef {
            owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
            name: "of".into(),
            descriptor: "(Lnet/minecraft/network/codec/StreamEncoder;Lnet/minecraft/network/codec/StreamDecoder;)Lnet/minecraft/network/codec/StreamCodec;".into(),
        },
        &[callback.clone(), callback.clone()],
        false,
    )
    .unwrap();
    let values = match codec {
        Value::Host(handle) => handle.values().unwrap(),
        other => panic!("expected host codec, got {other:?}"),
    };
    assert!(
        values[2..]
            .iter()
            .all(|value| matches!(value, Value::Host(_)))
    );
    let _ = host;
}

#[test]
fn network_methods_remain_counted() {
    let mut host = StdHost::new();
    let answer = jar().invoke_method_with_args(
        "demo/StreamCodecs",
        "encodeDecode",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    // Java 25 oracle: encodeDecode=java.lang.NullPointerException. The
    // encode/decode calls are intentionally COUNTED, so do not pin the
    // interpreter's neutral return value as an answer.
    let _ = answer;
    let unknown = host.unknown_host_calls();
    assert!(
        unknown.iter().any(|(call, _)| call.contains("#encode")),
        "{unknown:?}"
    );
    assert!(
        unknown.iter().any(|(call, _)| call.contains("#decode")),
        "{unknown:?}"
    );
}

#[test]
fn cast_returns_the_same_codec_object() {
    let codec = crate::runtime::stream_codec::static_call(
        &crate::runtime::MethodRef { owner: crate::runtime::stream_codec::STREAM_CODEC.into(), name: "of".into(), descriptor: "(Lnet/minecraft/network/codec/StreamEncoder;Lnet/minecraft/network/codec/StreamDecoder;)Lnet/minecraft/network/codec/StreamCodec;".into() },
        &[Value::Ref(None), Value::Ref(None)],
        false,
    ).unwrap();
    let call = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "cast".into(),
        descriptor: "()Lnet/minecraft/network/codec/StreamCodec;".into(),
    };
    let answer = crate::runtime::stream_codec::instance_call(&call, &codec, &[], false)
        .unwrap()
        .unwrap();
    assert_eq!(answer, codec);
}

// Expected classes, null handling, distinctness, and cast() identity verified against
// Minecraft 26.3 (`26.3.jar`) under `unshare -rn` (OracleVanilla, 2026-12-08).
#[test]
fn byte_buf_codecs_pure_factories_match_26_3_oracle() {
    use crate::runtime::host_ref::{HostKind, HostRef};
    const BB: &str = "net/minecraft/network/codec/ByteBufCodecs";
    let method = |name: &str, desc: &str| crate::runtime::MethodRef {
        owner: BB.into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    let int_codec = crate::runtime::host_codec::static_codec(crate::runtime::stream_codec::STREAM_CODEC, BB, "INT");
    let item_key = crate::runtime::host_ids::registry_key_of("minecraft:item");

    let cases: &[(&str, &str, Vec<Value>, &str)] = &[
        (
            "byteArray",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Int(-1)],
            "net/minecraft/network/codec/ByteBufCodecs$11",
        ),
        (
            "byteArray",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Int(16)],
            "net/minecraft/network/codec/ByteBufCodecs$11",
        ),
        (
            "fixedBitSet",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Int(-1)],
            "net/minecraft/network/codec/ByteBufCodecs$16",
        ),
        (
            "either",
            "(Lnet/minecraft/network/codec/StreamCodec;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None), Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$29",
        ),
        (
            "idMapper",
            "(Ljava/util/function/IntFunction;Ljava/util/function/ToIntFunction;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None), Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$31",
        ),
        (
            "registry",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![item_key.clone()],
            "net/minecraft/network/codec/ByteBufCodecs$32",
        ),
        (
            "registry",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$32",
        ),
        (
            "holderRegistry",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$32",
        ),
        (
            "holder",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![item_key.clone(), int_codec.clone()],
            "net/minecraft/network/codec/ByteBufCodecs$33",
        ),
        (
            "holder",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None), Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$33",
        ),
        (
            "holderSet",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$34",
        ),
        (
            "lenientJson",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Int(i32::MIN)],
            "net/minecraft/network/codec/ByteBufCodecs$37",
        ),
        (
            "lenientJson",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            vec![Value::Int(32767)],
            "net/minecraft/network/codec/ByteBufCodecs$37",
        ),
    ];

    let cast = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "cast".into(),
        descriptor: "()Lnet/minecraft/network/codec/StreamCodec;".into(),
    };
    let encode = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "encode".into(),
        descriptor: "(Ljava/lang/Object;Ljava/lang/Object;)V".into(),
    };

    for (name, desc, args, expected_class) in cases {
        let m = method(name, desc);
        let first = crate::runtime::stream_codec::static_call(&m, args, false)
            .unwrap_or_else(|| panic!("{name}{desc} should be modelled"));
        let second = crate::runtime::stream_codec::static_call(&m, args, false).unwrap();
        assert_ne!(
            first, second,
            "{name} must allocate a fresh object per call"
        );
        let Value::Host(h) = &first else {
            panic!("expected StreamCodec handle");
        };
        assert_eq!(h.kind(), HostKind::StreamCodec);
        assert_eq!(h.class(), Some(*expected_class), "{name}");
        assert_eq!(
            crate::runtime::stream_codec::instance_call(&cast, &first, &[], false)
                .unwrap()
                .unwrap(),
            first,
            "{name}.cast() == this"
        );
        // `encode` on these codecs must stay unmodelled (counted).
        assert!(
            crate::runtime::stream_codec::instance_call(
                &encode,
                &first,
                &[Value::Ref(None), Value::Ref(None)],
                false,
            )
            .is_none(),
            "{name}.encode must stay counted"
        );
    }

    // `idMapper(IdMap)` calls `Objects.requireNonNull(map)`: null throws NPE,
    // placeholder refuses, non-null returns `ByteBufCodecs$31` on Fabric and `$33` on NeoForge.
    let id_map_m = method(
        "idMapper",
        "(Lnet/minecraft/core/IdMap;)Lnet/minecraft/network/codec/StreamCodec;",
    );
    let err = crate::runtime::stream_codec::runtime_static_call(&id_map_m, &[Value::Ref(None)], false)
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        err,
        crate::runtime::NativeError::UncaughtException { ref class, message: None, .. }
            if class == "java/lang/NullPointerException"
    ));
    let placeholder = Value::Host(HostRef::new(
        HostKind::UnknownValue,
        r#"["demo/Foo","bar","()Lnet/minecraft/core/IdMap;"]"#,
    ));
    assert!(
        crate::runtime::stream_codec::runtime_static_call(&id_map_m, &[placeholder], false)
            .unwrap()
            .is_err(),
        "placeholder IdMap must refuse instead of assuming non-null"
    );
    let valid = crate::runtime::stream_codec::runtime_static_call(
        &id_map_m,
        &[crate::runtime::host_registry::registry("minecraft:block")],
        false,
    )
    .unwrap()
    .unwrap();
    let Value::Host(h) = valid else {
        panic!("expected StreamCodec handle");
    };
    assert_eq!(
        h.class(),
        Some("net/minecraft/network/codec/ByteBufCodecs$31")
    );
    let valid_nf = crate::runtime::stream_codec::runtime_static_call(
        &id_map_m,
        &[crate::runtime::host_registry::registry("minecraft:block")],
        true,
    )
    .unwrap()
    .unwrap();
    let Value::Host(h_nf) = valid_nf else {
        panic!("expected StreamCodec handle");
    };
    assert_eq!(
        h_nf.class(),
        Some("net/minecraft/network/codec/ByteBufCodecs$33")
    );
}

/// B1 regression: NeoForge 26.3.0.101 renumbers `ByteBufCodecs` (`<clinit>` at `$1..$19`,
/// factories at `$20..$37`) and swaps `ItemStack$1`/`$2`. Verify both loader layouts.
#[test]
fn neoforge_and_fabric_anonymous_stream_codec_numbers_match_loader_layout() {
    use crate::runtime::Host;
    const BB: &str = "net/minecraft/network/codec/ByteBufCodecs";
    const SC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
    let mut fabric = StdHost::new();
    let mut neoforge = StdHost::new().with_neoforge_game_classes(true);

    let field_cases = [
        (
            BB,
            "BOOL",
            "net/minecraft/network/codec/ByteBufCodecs$1",
            "net/minecraft/network/codec/ByteBufCodecs$1",
        ),
        (
            BB,
            "BYTE_ARRAY",
            "net/minecraft/network/codec/ByteBufCodecs$12",
            "net/minecraft/network/codec/ByteBufCodecs$11",
        ),
        (
            BB,
            "STRING_UTF8",
            "net/minecraft/network/codec/ByteBufCodecs$14",
            "net/minecraft/network/codec/ByteBufCodecs$21",
        ),
        (
            BB,
            "VECTOR3F",
            "net/minecraft/network/codec/ByteBufCodecs$22",
            "net/minecraft/network/codec/ByteBufCodecs$15",
        ),
        (
            BB,
            "RGB_COLOR",
            "net/minecraft/network/codec/ByteBufCodecs$36",
            "net/minecraft/network/codec/ByteBufCodecs$19",
        ),
        (
            "net/minecraft/world/item/ItemStack",
            "OPTIONAL_STREAM_CODEC",
            "net/minecraft/world/item/ItemStack$1",
            "net/minecraft/world/item/ItemStack$2",
        ),
        (
            "net/minecraft/world/item/ItemStack",
            "STREAM_CODEC",
            "net/minecraft/world/item/ItemStack$2",
            "net/minecraft/world/item/ItemStack$1",
        ),
        (
            "net/minecraft/world/item/ItemStack",
            "OPTIONAL_LIST_STREAM_CODEC",
            "net/minecraft/network/codec/ByteBufCodecs$26",
            "net/minecraft/network/codec/ByteBufCodecs$28",
        ),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "STREAM_CODEC",
            "net/minecraft/network/codec/ByteBufCodecs$20",
            "net/minecraft/network/codec/ByteBufCodecs$26",
        ),
        (
            "net/minecraft/network/chat/ComponentSerialization",
            "OPTIONAL_STREAM_CODEC",
            "net/minecraft/network/codec/ByteBufCodecs$25",
            "net/minecraft/network/codec/ByteBufCodecs$27",
        ),
    ];
    for (owner, name, fab_cls, nf_cls) in field_cases {
        let m = crate::runtime::MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: SC.into(),
        };
        let Value::Host(hf) = fabric.get_static(&m).unwrap() else {
            panic!("fabric {owner}#{name}");
        };
        let Value::Host(hn) = neoforge.get_static(&m).unwrap() else {
            panic!("neoforge {owner}#{name}");
        };
        assert_eq!(hf.class(), Some(fab_cls), "fabric {owner}#{name}");
        assert_eq!(hn.class(), Some(nf_cls), "neoforge {owner}#{name}");
    }

    let key = crate::runtime::host_ids::registry_key_of("minecraft:item");
    let int_codec = crate::runtime::host_codec::static_codec(crate::runtime::stream_codec::STREAM_CODEC, BB, "INT");
    let factory_cases: &[(&str, &str, &[Value], &str, &str)] = &[
        (
            "byteArray",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Int(16)],
            "net/minecraft/network/codec/ByteBufCodecs$11",
            "net/minecraft/network/codec/ByteBufCodecs$20",
        ),
        (
            "stringUtf8",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Int(32)],
            "net/minecraft/network/codec/ByteBufCodecs$14",
            "net/minecraft/network/codec/ByteBufCodecs$21",
        ),
        (
            "fixedBitSet",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Int(8)],
            "net/minecraft/network/codec/ByteBufCodecs$16",
            "net/minecraft/network/codec/ByteBufCodecs$22",
        ),
        (
            "fromCodec",
            "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$19",
            "net/minecraft/network/codec/ByteBufCodecs$25",
        ),
        (
            "fromCodecTrusted",
            "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$19",
            "net/minecraft/network/codec/ByteBufCodecs$25",
        ),
        (
            "fromCodecWithRegistries",
            "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$20",
            "net/minecraft/network/codec/ByteBufCodecs$26",
        ),
        (
            "fromCodecWithRegistriesTrusted",
            "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$20",
            "net/minecraft/network/codec/ByteBufCodecs$26",
        ),
        (
            "optional",
            "(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            std::slice::from_ref(&int_codec),
            "net/minecraft/network/codec/ByteBufCodecs$25",
            "net/minecraft/network/codec/ByteBufCodecs$27",
        ),
        (
            "either",
            "(Lnet/minecraft/network/codec/StreamCodec;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[int_codec.clone(), int_codec.clone()],
            "net/minecraft/network/codec/ByteBufCodecs$29",
            "net/minecraft/network/codec/ByteBufCodecs$31",
        ),
        (
            "idMapper",
            "(Ljava/util/function/IntFunction;Ljava/util/function/ToIntFunction;)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Ref(None), Value::Ref(None)],
            "net/minecraft/network/codec/ByteBufCodecs$31",
            "net/minecraft/network/codec/ByteBufCodecs$33",
        ),
        (
            "registry",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            std::slice::from_ref(&key),
            "net/minecraft/network/codec/ByteBufCodecs$32",
            "net/minecraft/network/codec/ByteBufCodecs$34",
        ),
        (
            "holder",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;",
            &[key.clone(), int_codec.clone()],
            "net/minecraft/network/codec/ByteBufCodecs$33",
            "net/minecraft/network/codec/ByteBufCodecs$35",
        ),
        (
            "holderSet",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;",
            std::slice::from_ref(&key),
            "net/minecraft/network/codec/ByteBufCodecs$34",
            "net/minecraft/network/codec/ByteBufCodecs$36",
        ),
        (
            "lenientJson",
            "(I)Lnet/minecraft/network/codec/StreamCodec;",
            &[Value::Int(256)],
            "net/minecraft/network/codec/ByteBufCodecs$37",
            "net/minecraft/network/codec/ByteBufCodecs$37",
        ),
    ];
    for (name, desc, args, fab_cls, nf_cls) in factory_cases {
        let m = crate::runtime::MethodRef {
            owner: BB.into(),
            name: (*name).into(),
            descriptor: (*desc).into(),
        };
        let Value::Host(hf) = crate::runtime::stream_codec::static_call(&m, args, false).unwrap() else {
            panic!("fabric {name}");
        };
        let Value::Host(hn) = crate::runtime::stream_codec::static_call(&m, args, true).unwrap() else {
            panic!("neoforge {name}");
        };
        assert_eq!(hf.class(), Some(*fab_cls), "fabric {name}");
        assert_eq!(hn.class(), Some(*nf_cls), "neoforge {name}");
    }

    // A codec from a counted call, or an accounter only the caller has, leaves the call counted.
    for (name, accounter) in [
        ("fromCodec", "defaultQuota"),
        ("fromCodecTrusted", "unlimitedHeap"),
        ("fromCodecWithRegistries", "defaultQuota"),
        ("fromCodecWithRegistriesTrusted", "unlimitedHeap"),
    ] {
        let mut m = crate::runtime::MethodRef {
            owner: BB.into(),
            name: name.into(),
            descriptor:
                "(Lcom/mojang/serialization/Codec;)Lnet/minecraft/network/codec/StreamCodec;".into(),
        };
        let build =
            |m: &crate::runtime::MethodRef, args: &[Value]| crate::runtime::stream_codec::static_call(m, args, false);
        let null = Value::Ref(None);
        let first = build(&m, std::slice::from_ref(&null)).unwrap();
        assert_ne!(
            Some(&first),
            build(&m, std::slice::from_ref(&null)).as_ref(),
            "{name} allocates"
        );
        let Value::Host(handle) = &first else {
            panic!("{name}");
        };
        assert_eq!(
            handle.held().get(3),
            Some(&Value::Ref(Some(accounter.into()))),
            "{name}"
        );
        let unknown = crate::runtime::unknown_value(&m);
        assert!(build(&m, &[unknown]).is_none(), "{name}");
        m.descriptor = "(Lcom/mojang/serialization/Codec;Ljava/util/function/Supplier;)Lnet/minecraft/network/codec/StreamCodec;".into();
        assert!(build(&m, &[null.clone(), null]).is_none(), "{name}");
    }

    // NB1: STREAM_CODEC_CLASS_SIDE.owns rejects non-canonical spellings ($+1, $01, $0, out-of-range).
    let owns = crate::runtime::stream_codec::STREAM_CODEC_CLASS_SIDE.owns;
    assert!(owns("net/minecraft/network/codec/StreamCodec$1"));
    assert!(owns("net/minecraft/network/codec/StreamCodec$20"));
    assert!(owns("net/minecraft/network/codec/ByteBufCodecs$1"));
    assert!(owns("net/minecraft/network/codec/ByteBufCodecs$37"));
    for bogus in [
        "net/minecraft/network/codec/StreamCodec$+1",
        "net/minecraft/network/codec/StreamCodec$01",
        "net/minecraft/network/codec/StreamCodec$0",
        "net/minecraft/network/codec/StreamCodec$21",
        "net/minecraft/network/codec/ByteBufCodecs$+1",
        "net/minecraft/network/codec/ByteBufCodecs$01",
        "net/minecraft/network/codec/ByteBufCodecs$0",
        "net/minecraft/network/codec/ByteBufCodecs$38",
    ] {
        assert!(!owns(bogus), "must reject non-canonical {bogus}");
    }
}

/// Only the verified reads of these two `STREAM_CODEC` fields have a class. The ordinary read of
/// each keeps none, so the bridge counts it.
#[test]
fn static_stream_codecs_are_exact_only_when_verified() {
    use crate::runtime::Host;

    const TYPED: &str = "net/minecraft/core/component/TypedDataComponent";
    const ENCHANTMENTS: &str = "net/minecraft/world/item/enchantment/ItemEnchantments";
    const SC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
    let member = |owner: &str, name: &str, descriptor: &str| crate::runtime::MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let mut host = StdHost::new();
    let mut seen = Vec::new();
    for (owner, class) in [
        (TYPED, "net/minecraft/core/component/TypedDataComponent$1"),
        (ENCHANTMENTS, "net/minecraft/network/codec/StreamCodec$7"),
        (
            "net/minecraft/world/item/crafting/display/SlotDisplay",
            "net/minecraft/network/codec/StreamCodec$6",
        ),
    ] {
        let r = member(owner, "STREAM_CODEC", SC);
        let (verified, named) = StdHost::static_stream_codec(&r).unwrap();
        assert_eq!(named, class);
        assert_eq!(
            StdHost::static_stream_codec(&r),
            Some((verified.clone(), class))
        );
        let Value::Host(handle) = &verified else {
            panic!("{verified:?}");
        };
        assert!(handle.canonical());
        assert_eq!(handle.class(), Some(class));
        assert!(host.is_strongly_reachable_handle(handle));
        assert!(crate::runtime::stream_codec::is_stream_codec(&verified));
        assert!((crate::runtime::stream_codec::STREAM_CODEC_CLASS_SIDE.owns)(class));
        let ordinary = host.get_static(&r).unwrap();
        assert_ne!(ordinary, verified, "{r:?}");
        let Value::Host(ordinary) = &ordinary else {
            panic!("{ordinary:?}");
        };
        assert_eq!(ordinary.class(), None, "{r:?}");
        assert!(!seen.contains(&verified));
        seen.push(verified);
    }
    for r in [
        member(TYPED, "STREAM_CODEC", "Ljava/lang/Object;"),
        member(TYPED, "CODEC", SC),
        member(ENCHANTMENTS, "CODEC", SC),
        member(
            "net/minecraft/world/item/enchantment/Enchantment",
            "STREAM_CODEC",
            SC,
        ),
        member(
            "net/minecraft/core/component/DataComponentType",
            "STREAM_CODEC",
            SC,
        ),
    ] {
        assert_eq!(StdHost::static_stream_codec(&r), None, "{r:?}");
    }
}

/// Only the verified read of `FluidVariant.PACKET_CODEC` has a class and a static lifetime. The
/// ordinary read of either field stays counted and unclassed.
#[test]
fn fluid_variant_stream_codec_is_exact_only_when_verified() {
    use crate::runtime::Host;

    const VARIANT: &str = "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant";
    const VARIANT_CODECS: &str = "net/fabricmc/fabric/impl/transfer/VariantCodecs";
    const SC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
    let member = |owner: &str, name: &str, descriptor: &str| crate::runtime::MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let packet = member(VARIANT, "PACKET_CODEC", SC);
    let verified = StdHost::fluid_variant_stream_codec(&packet).unwrap();
    assert_eq!(
        StdHost::fluid_variant_stream_codec(&packet),
        Some(verified.clone())
    );
    let Value::Host(handle) = &verified else {
        panic!("{verified:?}");
    };
    assert!(handle.canonical());
    assert_eq!(
        handle.class(),
        Some("net/minecraft/network/codec/StreamCodec$8")
    );
    assert!(crate::runtime::stream_codec::is_stream_codec(&verified));
    let mut host = StdHost::new();
    assert!(host.is_strongly_reachable_handle(handle));
    assert!(
        !StdHost::new()
            .with_neoforge_game_classes(true)
            .is_strongly_reachable_handle(handle)
    );
    for (at, r) in [packet, member(VARIANT_CODECS, "FLUID_PACKET_CODEC", SC)]
        .iter()
        .enumerate()
    {
        let counted = host.get_static(r).unwrap();
        assert_eq!(host.unknown_host_call_count(), at + 1, "{r:?}");
        assert_ne!(counted, verified, "{r:?}");
        let Value::Host(counted) = &counted else {
            panic!("{counted:?}");
        };
        assert_eq!(counted.class(), None, "{r:?}");
        assert!(!host.is_strongly_reachable_handle(counted), "{r:?}");
    }
    for r in [
        member(VARIANT, "CODEC", SC),
        member(VARIANT, "PACKET_CODEC", "Ljava/lang/Object;"),
        member(VARIANT_CODECS, "FLUID_PACKET_CODEC", SC),
        member(VARIANT_CODECS, "ITEM_PACKET_CODEC", SC),
    ] {
        assert_eq!(StdHost::fluid_variant_stream_codec(&r), None, "{r:?}");
    }
}

/// Only the verified reads of `ItemContainerContents`' two codecs have a class. The ordinary
/// `CODEC` read stays counted, and the ordinary `STREAM_CODEC` read keeps no class.
#[test]
fn container_contents_codecs_are_exact_only_when_verified() {
    use crate::runtime::Host;

    const OWNER: &str = "net/minecraft/world/item/component/ItemContainerContents";
    const SC: &str = "Lnet/minecraft/network/codec/StreamCodec;";
    const CODEC: &str = "Lcom/mojang/serialization/Codec;";
    let member = |owner: &str, name: &str, descriptor: &str| crate::runtime::MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let saved = member(OWNER, "CODEC", CODEC);
    let wire = member(OWNER, "STREAM_CODEC", SC);
    let mut host = StdHost::new();
    for (r, class) in [
        (&saved, "com/mojang/serialization/Codec$2"),
        (&wire, "net/minecraft/network/codec/StreamCodec$4"),
    ] {
        let verified = StdHost::container_contents_codec(r).unwrap();
        assert_eq!(StdHost::container_contents_codec(r), Some(verified.clone()));
        let Value::Host(handle) = &verified else {
            panic!("{verified:?}");
        };
        assert!(handle.canonical());
        assert_eq!(handle.class(), Some(class));
        assert!(host.is_strongly_reachable_handle(handle));
        let ordinary = host.get_static(r).unwrap();
        assert_ne!(ordinary, verified, "{r:?}");
        if let Value::Host(ordinary) = &ordinary {
            assert_eq!(ordinary.class(), None, "{r:?}");
        }
    }
    // `STREAM_CODEC` is a listed field, which the bridge counts when it has no class.
    assert_eq!(host.unknown_host_call_count(), 1);
    for r in [
        member(OWNER, "CODEC", SC),
        member(OWNER, "STREAM_CODEC", CODEC),
        member(OWNER, "EMPTY", CODEC),
        member(
            "net/minecraft/world/item/component/ItemContainerContents$Slot",
            "CODEC",
            CODEC,
        ),
    ] {
        assert_eq!(StdHost::container_contents_codec(&r), None, "{r:?}");
    }
}
