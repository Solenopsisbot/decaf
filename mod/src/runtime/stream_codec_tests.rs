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
    // `toString`, `hashCode` and `dispatch` on a modelled codec remain counted
    // (no host model answers them). `apply` is no longer counted here:
    // `apply(null)` now throws the modelled NPE (see `runtime_instance_call`),
    // and `apply` with a modelled `CodecOperation` is answered exactly.
    for name in ["toString", "hashCode", "dispatch"] {
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call.contains(&format!("#{name}"))),
            "{name}: {:?}",
            host.unknown_host_calls()
        );
    }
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
    ).unwrap();
    let call = crate::runtime::MethodRef {
        owner: crate::runtime::stream_codec::STREAM_CODEC.into(),
        name: "cast".into(),
        descriptor: "()Lnet/minecraft/network/codec/StreamCodec;".into(),
    };
    let answer = crate::runtime::stream_codec::instance_call(&call, &codec, &[])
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
        let first = crate::runtime::stream_codec::static_call(&m, args)
            .unwrap_or_else(|| panic!("{name}{desc} should be modelled"));
        let second = crate::runtime::stream_codec::static_call(&m, args).unwrap();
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
            crate::runtime::stream_codec::instance_call(&cast, &first, &[])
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
            )
            .is_none(),
            "{name}.encode must stay counted"
        );
    }

    // `idMapper(IdMap)` calls `Objects.requireNonNull(map)`: null throws NPE,
    // placeholder refuses, non-null returns `ByteBufCodecs$31`.
    let id_map_m = method(
        "idMapper",
        "(Lnet/minecraft/core/IdMap;)Lnet/minecraft/network/codec/StreamCodec;",
    );
    let err = crate::runtime::stream_codec::runtime_static_call(&id_map_m, &[Value::Ref(None)])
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
        crate::runtime::stream_codec::runtime_static_call(&id_map_m, &[placeholder])
            .unwrap()
            .is_err(),
        "placeholder IdMap must refuse instead of assuming non-null"
    );
    let valid = crate::runtime::stream_codec::runtime_static_call(
        &id_map_m,
        &[crate::runtime::host_registry::registry("minecraft:block")],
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
}
