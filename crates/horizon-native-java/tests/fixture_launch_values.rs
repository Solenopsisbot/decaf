//! A partial host snapshot cannot prove absence or supply VM/process state.
use horizon_native_java::{Host, MethodRef, NativeError, StdHost, Value};

fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn string(s: &str) -> Value {
    Value::Ref(Some(s.into()))
}

#[test]
fn missing_launch_values_are_counted_and_strictly_refused() {
    let mut host = StdHost::new()
        .with_property("known", "value")
        .with_mod("demo", "1.0")
        .with_environment_variable("KNOWN", "value")
        .with_resource("marker", "resource/marker")
        .with_strict_unknown_host_calls();
    let thread = host
        .invoke(
            &method("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;"),
            &[],
        )
        .unwrap();
    let loader = host
        .invoke(
            &method(
                "net/fabricmc/loader/api/FabricLoader",
                "getInstance",
                "()Lnet/fabricmc/loader/api/FabricLoader;",
            ),
            &[],
        )
        .unwrap();
    let container = host
        .invoke_instance(
            &method(
                "net/fabricmc/loader/api/FabricLoader",
                "getModContainer",
                "(Ljava/lang/String;)Ljava/util/Optional;",
            ),
            &loader,
            &[string("demo")],
        )
        .unwrap();
    let container = host
        .invoke_instance(
            &method("java/util/Optional", "get", "()Ljava/lang/Object;"),
            &container,
            &[],
        )
        .unwrap();
    let metadata = host
        .invoke_instance(
            &method(
                "net/fabricmc/loader/api/ModContainer",
                "getMetadata",
                "()Lnet/fabricmc/loader/api/metadata/ModMetadata;",
            ),
            &container,
            &[],
        )
        .unwrap();
    let fml = "net/neoforged/fml/loading/FMLPaths";
    let root = host
        .get_static(&method(
            fml,
            "CONFIGDIR",
            "Lnet/neoforged/fml/loading/FMLPaths;",
        ))
        .unwrap();
    let mut failures = vec![];
    let mut check =
        |owner: &str, name: &str, desc: &str, receiver: Option<&Value>, args: &[Value]| {
            let r = method(owner, name, desc);
            let before = host.unknown_host_call_count();
            let answer = match receiver {
                None => host.invoke(&r, args),
                Some(value) => host.invoke_instance(&r, value, args),
            };
            if !matches!(&answer, Err(NativeError::UnknownHostCall(call)) if *call == r)
                || host.unknown_host_call_count() != before + 1
            {
                failures.push(format!("{owner}.{name}{desc} {args:?} => {answer:?}"));
            }
        };
    check(fml, "get", "()Ljava/nio/file/Path;", Some(&root), &[]);
    check(
        "net/neoforged/fml/loading/FMLLoader",
        "getGameDir",
        "()Ljava/nio/file/Path;",
        None,
        &[],
    );
    let system = "java/lang/System";
    let key = "(Ljava/lang/String;)Ljava/lang/String;";
    check(system, "lineSeparator", "()Ljava/lang/String;", None, &[]);
    check(system, "currentTimeMillis", "()J", None, &[]);
    check(system, "getenv", key, None, &[string("PATH")]);
    check(system, "getenv", key, None, &[Value::Ref(None)]);
    check(system, "getenv", "()Ljava/util/Map;", None, &[]);
    for name in [
        "java.version",
        "java.vm.name",
        "os.name",
        "file.separator",
        "line.separator",
        "path.separator",
        "user.home",
        "user.dir",
        "unknown",
        "",
    ] {
        check(system, "getProperty", key, None, &[string(name)]);
    }
    check(system, "getProperty", key, None, &[Value::Ref(None)]);
    check(
        system,
        "getProperty",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        None,
        &[string("unknown"), string("fallback")],
    );
    check(
        system,
        "getProperties",
        "()Ljava/util/Properties;",
        None,
        &[],
    );
    check(
        "java/lang/Boolean",
        "getBoolean",
        "(Ljava/lang/String;)Z",
        None,
        &[string("unknown")],
    );
    check(
        system,
        "identityHashCode",
        "(Ljava/lang/Object;)I",
        None,
        &[string("text")],
    );
    check(
        "java/util/UUID",
        "randomUUID",
        "()Ljava/util/UUID;",
        None,
        &[],
    );
    check(
        "java/lang/Runtime",
        "availableProcessors",
        "()I",
        Some(&string("runtime/bootstrap")),
        &[],
    );
    for (name, desc) in [
        ("getName", "()Ljava/lang/String;"),
        ("getId", "()J"),
        ("threadId", "()J"),
        ("setDaemon", "(Z)V"),
        ("getStackTrace", "()[Ljava/lang/StackTraceElement;"),
    ] {
        let args = if name == "setDaemon" {
            vec![Value::Int(1)]
        } else {
            vec![]
        };
        check("java/lang/Thread", name, desc, Some(&thread), &args);
    }
    for name in ["getGameDir", "getConfigDir", "getModsDir"] {
        check(
            "net/fabricmc/loader/api/FabricLoader",
            name,
            "()Ljava/nio/file/Path;",
            Some(&loader),
            &[],
        );
    }
    check(
        "net/fabricmc/loader/api/ModContainer",
        "getRootPaths",
        "()Ljava/util/List;",
        Some(&container),
        &[],
    );
    check(
        "net/fabricmc/loader/api/ModContainer",
        "getOrigin",
        "()Lnet/fabricmc/loader/api/metadata/ModOrigin;",
        Some(&container),
        &[],
    );
    for name in ["load", "loadInstalled"] {
        check(
            "java/util/ServiceLoader",
            name,
            "(Ljava/lang/Class;)Ljava/util/ServiceLoader;",
            None,
            &[Value::Host(horizon_native_java::HostRef::new(
                horizon_native_java::HostKind::Class,
                "java/sql/Driver",
            ))],
        );
    }
    check(
        "net/minecraft/util/RandomSource",
        "create",
        "()Lnet/minecraft/util/RandomSource;",
        None,
        &[],
    );
    let meta = "net/fabricmc/loader/api/metadata/ModMetadata";
    for name in ["getType", "getDescription", "getName"] {
        check(meta, name, "()Ljava/lang/String;", Some(&metadata), &[]);
    }
    check(
        meta,
        "getIconPath",
        "(I)Ljava/util/Optional;",
        Some(&metadata),
        &[Value::Int(32)],
    );
    for class in [
        "net/fabricmc/loader/api/FabricLoader",
        "net/fabricmc/api/ModInitializer",
        "org/spongepowered/asm/mixin/Mixin",
        "org/objectweb/asm/Type",
        "org/apache/logging/log4j/Logger",
        "org/slf4j/Logger",
    ] {
        check(
            "java/lang/Class",
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            Some(&Value::Host(horizon_native_java::HostRef::new(
                horizon_native_java::HostKind::Class,
                class,
            ))),
            &[],
        );
    }
    let cl = "java/lang/ClassLoader";
    for (name, desc, path) in [
        (
            "getResource",
            "(Ljava/lang/String;)Ljava/net/URL;",
            "missing",
        ),
        (
            "getResourceAsStream",
            "(Ljava/lang/String;)Ljava/io/InputStream;",
            "marker",
        ),
        (
            "getResourceAsStream",
            "(Ljava/lang/String;)Ljava/io/InputStream;",
            "missing",
        ),
        (
            "getResources",
            "(Ljava/lang/String;)Ljava/util/Enumeration;",
            "marker",
        ),
        (
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            "missing.Provider",
        ),
    ] {
        check(
            cl,
            name,
            desc,
            Some(&string("classloader/bootstrap")),
            &[string(path)],
        );
    }
    check(
        cl,
        "getSystemResource",
        "(Ljava/lang/String;)Ljava/net/URL;",
        None,
        &[string("missing")],
    );
    check(
        cl,
        "getSystemResourceAsStream",
        "(Ljava/lang/String;)Ljava/io/InputStream;",
        None,
        &[string("missing")],
    );
    check(
        cl,
        "getSystemResources",
        "(Ljava/lang/String;)Ljava/util/Enumeration;",
        None,
        &[string("missing")],
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn monotonic_time_has_one_origin_across_mod_hosts() {
    let nano = method("java/lang/System", "nanoTime", "()J");
    let mut first = StdHost::new();
    first.invoke(&nano, &[]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(15));
    let Value::Long(before) = first.invoke(&nano, &[]).unwrap() else {
        panic!()
    };
    let Value::Long(after) = StdHost::new().invoke(&nano, &[]).unwrap() else {
        panic!()
    };
    assert!(after.wrapping_sub(before) >= 0, "{before} -> {after}");
}

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

#[test]
fn launch_values_refuse_on_observation_and_allow_discard() {
    let fixture = javac_fixture::Fixture::build(
        "launch-values",
        &[(
            "demo/Probe.java",
            r#"package demo;
public class Probe {
    static long clock() { long t = System.currentTimeMillis(); return t + 1; }
    static int objectHash() { return new Object().hashCode() + 1; }
    static int hash() { return System.identityHashCode(new Object()) + 1; }
    static long id() { return new Thread().threadId() + 1; }
    static boolean env() { return System.getenv("PATH") == null; }
    static boolean flag() { return Boolean.getBoolean("example") ? false : true; }
    static boolean prop() { return System.getProperty("foo", "bar").isEmpty(); }
    static boolean sandbox() throws Exception {
        var path = java.nio.file.Path.of("/fabric.mod.json");
        if (java.nio.file.Files.exists(path) || java.nio.file.Files.isRegularFile(path)) return false;
        try { java.nio.file.Files.readString(path); return false; }
        catch (java.nio.file.NoSuchFileException expected) { return true; }
    }
    static boolean exists() { return !java.nio.file.Files.exists(java.nio.file.Path.of("/fabric.mod.json")); }
    static boolean relative() { return !java.nio.file.Files.isDirectory(java.nio.file.Path.of(".")); }
    static boolean read() throws Exception { return java.nio.file.Files.readString(java.nio.file.Path.of("/fabric.mod.json")).isEmpty(); }
    static boolean watch() throws Exception {
        return java.nio.file.Path.of(".").register(java.nio.file.FileSystems.getDefault().newWatchService(), java.nio.file.StandardWatchEventKinds.ENTRY_CREATE) == null;
    }
    static boolean dir() { return java.nio.file.Path.of("x").toAbsolutePath().isAbsolute(); }
    static boolean file() { return new java.io.File("x").getAbsolutePath().isEmpty(); }
    static boolean canonical() throws Exception { return new java.io.File("x").getCanonicalPath().isEmpty(); }
    static boolean real() throws Exception { return java.nio.file.Path.of(".").toRealPath().isAbsolute(); }
    static boolean resource() { return Probe.class.getResourceAsStream("/missing") == null; }
    static boolean url() { return Probe.class.getResource("missing") == null; }
    static boolean boot() { return String.class.getClassLoader() == null; }
    static int discard() { System.currentTimeMillis(); System.getenv("PATH"); return 7; }
}"#,
        )],
    );
    let mut sandbox = fixture.jar.seed_host(
        StdHost::new()
            .with_sandbox_paths()
            .with_resource_bytes("fabric.mod.json", b"{}".to_vec()),
    );
    let mut failures = vec![];
    let result = fixture
        .jar
        .invoke_method("demo/Probe", "sandbox", "()Z", None, &mut sandbox);
    if !matches!(result, Ok(Value::Int(1))) || sandbox.unknown_host_call_count() != 0 {
        failures.push(format!(
            "sandbox: {result:?}, {:?}",
            sandbox.unknown_host_calls()
        ));
    }
    for (name, desc, producer) in [
        ("clock", "()J", "currentTimeMillis"),
        ("objectHash", "()I", "hashCode"),
        ("hash", "()I", "identityHashCode"),
        ("id", "()J", "threadId"),
        ("env", "()Z", "getenv"),
        ("flag", "()Z", "getBoolean"),
        ("prop", "()Z", "getProperty"),
        ("exists", "()Z", "exists"),
        ("relative", "()Z", "isDirectory"),
        ("read", "()Z", "readString"),
        ("watch", "()Z", "register"),
        ("dir", "()Z", "toAbsolutePath"),
        ("file", "()Z", "getAbsolutePath"),
        ("canonical", "()Z", "getCanonicalPath"),
        ("real", "()Z", "toRealPath"),
        ("resource", "()Z", "getResourceAsStream"),
        ("url", "()Z", "getResource"),
        ("boot", "()Z", ""),
        ("discard", "()I", ""),
    ] {
        let mut host = fixture
            .jar
            .seed_host(StdHost::new().with_environment_type("SERVER"));
        let result = fixture
            .jar
            .invoke_method("demo/Probe", name, desc, None, &mut host);
        let count = host.unknown_host_call_count();
        let ok = match name {
            "boot" => matches!(result, Ok(Value::Int(1))) && count == 0,
            "discard" => matches!(result, Ok(Value::Int(7))) && count == 2,
            _ => {
                matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.name == producer)
                    && count == 1
            }
        };
        if !ok {
            failures.push(format!(
                "{name}: {result:?}, {:?}",
                host.unknown_host_calls()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn stock_properties_and_partial_seeds_answer_only_known_keys() {
    let mut host = StdHost::new()
        .with_property("known", "true")
        .with_property("file.separator", "Z")
        .with_property("line.separator", "X")
        .with_property("path.separator", ";")
        .with_environment_variable("KEY", "value")
        .with_strict_unknown_host_calls();
    let get = method(
        "java/lang/System",
        "getProperty",
        "(Ljava/lang/String;)Ljava/lang/String;",
    );
    assert_eq!(
        host.invoke(
            &method("java/lang/System", "lineSeparator", "()Ljava/lang/String;"),
            &[]
        )
        .unwrap(),
        string("X")
    );
    for (key, value) in [
        ("java.specification.version", "25"),
        ("path.separator", ";"),
        ("file.separator", "Z"),
        ("known", "true"),
    ] {
        assert_eq!(host.invoke(&get, &[string(key)]).unwrap(), string(value));
    }
    assert_eq!(
        host.invoke(
            &method("java/lang/Boolean", "getBoolean", "(Ljava/lang/String;)Z"),
            &[string("known")]
        )
        .unwrap(),
        Value::Int(1)
    );
    assert_eq!(
        host.invoke(
            &method(
                "java/lang/System",
                "getenv",
                "(Ljava/lang/String;)Ljava/lang/String;"
            ),
            &[string("KEY")]
        )
        .unwrap(),
        string("value")
    );
    assert_eq!(host.unknown_host_call_count(), 0);
}

#[test]
fn file_constants_use_launch_properties() {
    for (name, desc, expected) in [
        ("separator", "Ljava/lang/String;", string("X")),
        ("separatorChar", "C", Value::Int('X' as i32)),
    ] {
        let field = method("java/io/File", name, desc);
        let mut unknown = StdHost::new().with_strict_unknown_host_calls();
        assert!(matches!(
            unknown.get_static(&field),
            Err(NativeError::UnknownHostCall(_))
        ));
        let mut seeded = StdHost::new().with_property("file.separator", "X");
        assert_eq!(seeded.get_static(&field).unwrap(), expected);
    }
}

#[test]
fn writer_lines_use_launch_properties() {
    let fixture = javac_fixture::Fixture::build(
        "writer-lines",
        &[(
            "demo/Probe.java",
            r#"
package demo;
import java.io.*;
public class Probe {
    public static String printed() {
        StringWriter s = new StringWriter();
        new PrintWriter(s).println("a");
        return s.toString();
    }
    public static String buffered() throws Exception {
        StringWriter s = new StringWriter();
        BufferedWriter b = new BufferedWriter(s);
        b.write("a");
        b.newLine();
        b.flush();
        return s.toString();
    }
}"#,
        )],
    );
    for (name, producer) in [
        ("printed", "PrintWriter#println"),
        ("buffered", "BufferedWriter#newLine"),
    ] {
        let run = |host: &mut StdHost| {
            fixture
                .jar
                .invoke_method("demo/Probe", name, "()Ljava/lang/String;", None, host)
        };
        let mut unknown = fixture.jar.seed_host(StdHost::new());
        let result = run(&mut unknown);
        let calls = unknown.unknown_host_calls();
        assert!(
            calls.iter().any(|(call, _)| call.contains(producer)),
            "{name}: {result:?} {calls:?}"
        );
        assert!(
            calls
                .iter()
                .any(|(call, _)| call.contains("StringWriter#toString")),
            "{name}: {result:?} {calls:?}"
        );
        let mut seeded = fixture.jar.seed_host(
            StdHost::new()
                .with_property("line.separator", "XY")
                .with_strict_unknown_host_calls(),
        );
        assert_eq!(run(&mut seeded).unwrap(), string("aXY"));
    }
}

#[test]
fn file_opening_constructors_require_a_filesystem_and_writers_require_a_parent() {
    let constructors = [
        ("PrintWriter", "java/io/PrintWriter", ""),
        ("FileWriter", "java/io/FileWriter", ""),
        ("FileOutputStream", "java/io/FileOutputStream", ""),
        ("FileInputStream", "java/io/FileInputStream", ""),
        ("FileReader", "java/io/FileReader", ""),
        ("RandomAccessFile", "java/io/RandomAccessFile", ", \"rw\""),
        ("PrintStream", "java/io/PrintStream", ""),
        ("Formatter", "java/util/Formatter", ""),
        ("Scanner", "java/util/Scanner", ""),
    ];
    let mut source =
        String::from("package demo; import java.util.*; import java.io.*; public class Probe {");
    let mut probes = Vec::new();
    for (name, owner, extra) in constructors {
        for (suffix, arg) in [
            ("File", "new File(\"missing/x\")"),
            ("Name", "\"missing/x\""),
        ] {
            if name == "Scanner" && suffix == "Name" {
                continue;
            }
            let method = format!("open{name}{suffix}");
            source.push_str(&format!(
                "static void {method}() throws Exception {{ new {name}({arg}{extra}); }}"
            ));
            probes.push((method, owner));
        }
    }
    source.push('}');
    let fixture =
        javac_fixture::Fixture::build("file-constructors", &[("demo/Probe.java", &source)]);
    let mut failures = vec![];
    for (name, owner) in probes {
        for sandbox in [false, true] {
            if sandbox
                && !matches!(
                    owner,
                    "java/io/FileWriter" | "java/io/PrintWriter" | "java/io/FileOutputStream"
                )
            {
                continue;
            }
            let mut host = StdHost::new().with_strict_unknown_host_calls();
            if sandbox {
                host = host.with_sandbox_paths();
            }
            let mut host = fixture.jar.seed_host(host);
            let result = fixture
                .jar
                .invoke_method("demo/Probe", &name, "()V", None, &mut host);
            if !matches!(&result, Err(NativeError::UnknownHostCall(call)) if call.owner == owner && call.name == "<init>")
            {
                failures.push(format!("{name} sandbox={sandbox}: {result:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// PR #749 N1. Decaf's declared launch passes no `-D` for the separators, so a
/// JDK 25 on Linux (Temurin 25.0.5+8, `java -jar`, no flags) gives
/// `line.separator="\n"`, `file.separator="/"` and `path.separator=":"`, and the
/// `File` constants follow them. A `-D` override seeded before or after the
/// declaration is the launch's value. A complete snapshot is the whole table, so
/// the declaration adds nothing to it and a key it lacks stays counted.
#[cfg(unix)]
#[test]
fn the_declared_launch_answers_the_platform_separators_and_keeps_overrides() {
    let mut host = StdHost::new()
        .with_declared_launch()
        .with_strict_unknown_host_calls();
    let separator = method("java/lang/System", "lineSeparator", "()Ljava/lang/String;");
    let get = method(
        "java/lang/System",
        "getProperty",
        "(Ljava/lang/String;)Ljava/lang/String;",
    );
    assert_eq!(host.invoke(&separator, &[]).unwrap(), string("\n"));
    for (key, value) in [
        ("line.separator", "\n"),
        ("file.separator", "/"),
        ("path.separator", ":"),
    ] {
        assert_eq!(host.invoke(&get, &[string(key)]).unwrap(), string(value));
    }
    for (name, desc, expected) in [
        ("separator", "Ljava/lang/String;", string("/")),
        ("separatorChar", "C", Value::Int('/' as i32)),
        ("pathSeparator", "Ljava/lang/String;", string(":")),
        ("pathSeparatorChar", "C", Value::Int(':' as i32)),
    ] {
        assert_eq!(
            host.get_static(&method("java/io/File", name, desc))
                .unwrap(),
            expected,
            "{name}"
        );
    }
    assert_eq!(host.unknown_host_call_count(), 0);
    assert_eq!(
        host.launch_inputs(),
        [
            ("file.separator", "/"),
            ("line.separator", "\n"),
            ("path.separator", ":"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect::<std::collections::BTreeMap<_, _>>()
    );

    // `-Dline.separator=XY` (JDK 25: `println("a")` writes `aXY`), on either side.
    for mut overridden in [
        StdHost::new()
            .with_property("line.separator", "XY")
            .with_declared_launch(),
        StdHost::new()
            .with_declared_launch()
            .with_property("line.separator", "XY"),
    ] {
        assert_eq!(overridden.invoke(&separator, &[]).unwrap(), string("XY"));
        assert_eq!(overridden.launch_inputs()["line.separator"], "XY");
    }

    let mut snapshot = StdHost::new()
        .with_system_properties(Default::default())
        .with_declared_launch()
        .with_strict_unknown_host_calls();
    assert!(matches!(
        snapshot.invoke(&separator, &[]),
        Err(NativeError::UnknownHostCall(_))
    ));
    assert!(snapshot.launch_inputs().is_empty());
}

/// PR #749 N1. `System.out`/`System.err.println` reach only the process
/// console, which no Java code reads back, so they print and never count: on
/// the declared launch with its separator, and on a host that declares none
/// (where only the host's log needs the line break). A `PrintWriter` over a
/// `StringWriter` is readable, so there an undeclared separator still counts
/// (`writer_lines_use_launch_properties`).
#[test]
fn standard_stream_lines_print_without_counting() {
    let fixture = javac_fixture::Fixture::build(
        "console-lines",
        &[(
            "demo/Probe.java",
            r#"package demo;
public class Probe {
    public static String run() {
        System.out.println("out");
        System.err.println("err");
        System.out.print("x");
        System.out.println();
        return "done";
    }
}"#,
        )],
    );
    for declared in [true, false] {
        let mut seed = StdHost::new().with_strict_unknown_host_calls();
        if declared {
            seed = seed.with_declared_launch();
        }
        let mut host = fixture.jar.seed_host(seed);
        let result =
            fixture
                .jar
                .invoke_method("demo/Probe", "run", "()Ljava/lang/String;", None, &mut host);
        assert_eq!(result.unwrap(), string("done"), "declared={declared}");
        assert_eq!(host.unknown_host_call_count(), 0, "declared={declared}");
        assert_eq!(host.take_stdout(), "out\nx\n", "declared={declared}");
    }
}

/// PR #749 P3-3b. JDK 25's `File.getName`, `getParent` and `getParentFile`
/// split on `File.separatorChar`, while the absolute prefix stays
/// `UnixFileSystem`'s leading `/`. Every expected row is Temurin 25.0.5+8's
/// output: the stock launch, then `java -Dfile.separator=X -jar`. Without a
/// declared `file.separator` the three count.
#[test]
fn file_names_and_parents_split_on_the_launch_file_separator() {
    let fixture = javac_fixture::Fixture::build(
        "file-parts",
        &[(
            "demo/Probe.java",
            r#"package demo;
import java.io.File;
public class Probe {
    public static String parts(String path) {
        File f = new File(path);
        File p = f.getParentFile();
        return f.getName() + "|" + f.getParent() + "|" + (p == null ? "null" : p.getPath());
    }
}"#,
        )],
    );
    let parts = |host: &mut StdHost, path: &str| {
        fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "parts",
            "(Ljava/lang/String;)Ljava/lang/String;",
            None,
            &[string(path)],
            host,
        )
    };
    let slash = [
        ("a/b", "b|a|a"),
        ("/x", "x|/|/"),
        ("/", "|null|null"),
        ("x", "x|null|null"),
        ("a/b/c", "c|a/b|a/b"),
        ("/a/b", "b|/a|/a"),
        ("", "|null|null"),
        ("a//b", "b|a|a"),
        ("a/b/", "b|a|a"),
        ("//x", "x|/|/"),
    ];
    let x = [
        ("a/b", "a/b|null|null"),
        ("/x", "x|/|/"),
        ("/", "|null|null"),
        ("/a/b", "a/b|/|/"),
        ("aXb", "b|a|a"),
        ("/aXb", "b|/a|/a"),
        ("XaXb", "b|Xa|Xa"),
        ("Xa", "a||"),
    ];
    let mut failures = vec![];
    for (separator, rows) in [("/", &slash[..]), ("X", &x[..])] {
        let mut host = fixture.jar.seed_host(
            StdHost::new()
                .with_property("file.separator", separator)
                .with_strict_unknown_host_calls(),
        );
        for (path, expected) in rows {
            let result = parts(&mut host, path);
            if result.as_ref().ok() != Some(&string(expected)) {
                failures.push(format!(
                    "sep {separator} {path:?}: {result:?}, want {expected}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let mut unknown = fixture
        .jar
        .seed_host(StdHost::new().with_strict_unknown_host_calls());
    assert!(
        matches!(parts(&mut unknown, "a/b"), Err(NativeError::UnknownHostCall(call)) if call.owner == "java/io/File" && call.name == "getParentFile"),
    );
}

/// PR #749 P3-6b. `PrintWriter(String|File, String csn)` runs JDK 25's
/// `toCharset(csn)` before it opens the file. Temurin 25.0.5+8 gives
/// `NullPointerException("charsetName")` for `null`,
/// `UnsupportedEncodingException(csn)` for `""`, `-bad`, `a b` and `é` (names
/// `Charset.checkName` rejects), opens `utf8`, and writes `UTF-16` as
/// `feff00680069` for `"hi"`. A legal name the model does not know may open
/// (`windows-1252` does) or not (`x-foo-bar` throws), so it counts.
#[test]
fn print_writer_charset_names_resolve_before_the_file_opens() {
    let fixture = javac_fixture::Fixture::build(
        "print-writer-csn",
        &[(
            "demo/Probe.java",
            r#"package demo;
import java.io.*;
import java.nio.file.*;
public class Probe {
    public static String open(String csn, boolean file) {
        try {
            PrintWriter w = file ? new PrintWriter(new File("out.txt"), csn) : new PrintWriter("out.txt", csn);
            w.close();
            return "ok";
        } catch (UnsupportedEncodingException e) {
            return "uee:" + e.getMessage();
        } catch (NullPointerException e) {
            return "npe:" + e.getMessage();
        } catch (IOException e) {
            return "io:" + e;
        }
    }
    public static String utf16() throws Exception {
        PrintWriter w = new PrintWriter("u.txt", "UTF-16");
        w.print("hi");
        w.close();
        StringBuilder hex = new StringBuilder();
        for (byte b : Files.readAllBytes(Path.of("u.txt"))) {
            String h = Integer.toHexString(b & 0xff);
            if (h.length() < 2) hex.append('0');
            hex.append(h);
        }
        return hex.toString();
    }
}"#,
        )],
    );
    let host = || {
        fixture.jar.seed_host(
            StdHost::new()
                .with_sandbox_paths()
                .with_strict_unknown_host_calls(),
        )
    };
    let open = |host: &mut StdHost, csn: Option<&str>, file: bool| {
        fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "open",
            "(Ljava/lang/String;Z)Ljava/lang/String;",
            None,
            &[
                Value::Ref(csn.map(str::to_owned)),
                Value::Int(i32::from(file)),
            ],
            host,
        )
    };
    let mut failures = vec![];
    for file in [false, true] {
        for (csn, expected) in [
            (None, "npe:charsetName"),
            (Some(""), "uee:"),
            (Some("-bad"), "uee:-bad"),
            (Some("a b"), "uee:a b"),
            (Some("é"), "uee:é"),
            (Some("utf8"), "ok"),
        ] {
            let result = open(&mut host(), csn, file);
            if result.as_ref().ok() != Some(&string(expected)) {
                failures.push(format!("file={file} {csn:?}: {result:?}, want {expected}"));
            }
        }
        for csn in ["windows-1252", "x-foo-bar"] {
            let result = open(&mut host(), Some(csn), file);
            if !matches!(&result, Err(NativeError::UnknownHostCall(call)) if call.owner == "java/io/PrintWriter")
            {
                failures.push(format!("file={file} {csn}: {result:?}, want a count"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let mut written = host();
    assert_eq!(
        fixture
            .jar
            .invoke_method(
                "demo/Probe",
                "utf16",
                "()Ljava/lang/String;",
                None,
                &mut written
            )
            .unwrap(),
        string("feff00680069")
    );
}
