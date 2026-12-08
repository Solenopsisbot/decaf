#[path = "support/javac_fixture.rs"]
mod javac_fixture;
const PROBE: &str = include_str!("fixtures/fileoutputstream-close/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/fileoutputstream-close/java25.txt");
#[test]
fn fileoutputstream_close_matches_java25() {
    let f = javac_fixture::Fixture::build("fileoutputstream-close", &[("demo/Probe.java", PROBE)]);
    let mut h = f.jar.seed_host(horizon_native_java::StdHost::new());
    let v = f
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "rows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut h,
        )
        .unwrap();
    let got = match v {
        horizon_native_java::Value::Ref(Some(s)) => s,
        x => format!("{x:?}"),
    };
    assert_eq!(got, ORACLE.trim_end());
    let counted = f
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "countedRows",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut h,
        )
        .unwrap();
    assert_eq!(
        h.unknown_host_calls(),
        vec![
            // Round 4, the epoch: the first counted read (`skip` on the closed stream) makes
            // every later file call count, so the second open, and its stream's `close`, are
            // counted too (JDK 25 opens and closes it).
            ("java/io/FileInputStream#<init>(Ljava/io/File;)V".into(), 1),
            ("java/io/FileOutputStream#<init>(Ljava/io/File;)V".into(), 1),
            ("java/io/FileOutputStream#close()V".into(), 1),
            ("java/io/InputStream#close()V".into(), 1),
            ("java/io/InputStream#readAllBytes()[B".into(), 1),
            ("java/io/InputStream#readNBytes(I)[B".into(), 1),
            ("java/io/InputStream#skip(J)J".into(), 3),
            (
                "java/io/InputStream#transferTo(Ljava/io/OutputStream;)J".into(),
                1
            ),
        ]
    );
    assert_eq!(
        counted,
        horizon_native_java::Value::Ref(Some("ok|ok|ok|ok|ok|ok|ok".into()))
    );
}
