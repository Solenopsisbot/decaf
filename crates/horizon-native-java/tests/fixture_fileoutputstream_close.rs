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
    // Each of `counted`'s rows on its own, the model's unknown marks reset before each (the
    // epoch a counted row sets would otherwise count the next row's open). JDK 25 answers
    // every row; Decaf counts each. Review round 8 (F3): a counted `long` (`skip`,
    // `transferTo`) is refused where it is used (here, boxed by the lambda), which ends the
    // invocation; a counted `byte[]` or `void` row runs on.
    let skip = "java/io/InputStream#skip(J)J";
    let transfer = "java/io/InputStream#transferTo(Ljava/io/OutputStream;)J";
    for (row, call, refused) in [
        (0, skip, true),
        (1, "java/io/InputStream#readAllBytes()[B", false),
        (2, "java/io/InputStream#readNBytes(I)[B", false),
        (3, skip, true),
        (4, transfer, true),
        (5, skip, true),
        (6, "java/io/FileOutputStream#<init>(Ljava/io/File;)V", false),
    ] {
        h.reset_file_marks_for_test();
        let before = h
            .unknown_host_calls()
            .into_iter()
            .find(|(c, _)| c == call)
            .map_or(0, |(_, n)| n);
        let result = f.jar.invoke_method_with_args(
            "demo/Probe",
            "countedRow",
            "(I)Ljava/lang/String;",
            None,
            &[horizon_native_java::Value::Int(row)],
            &mut h,
        );
        let after = h
            .unknown_host_calls()
            .into_iter()
            .find(|(c, _)| c == call)
            .map_or(0, |(_, n)| n);
        assert_eq!(after, before + 1, "row {row}: {call} counted once");
        match result {
            Err(horizon_native_java::NativeError::UnknownValueUsed { call: used }) if refused => {
                assert_eq!(
                    format!("{}#{}{}", used.owner, used.name, used.descriptor),
                    call
                )
            }
            Ok(horizon_native_java::Value::Ref(Some(text))) if !refused => {
                assert_eq!(text, "ok", "row {row}")
            }
            other => panic!("row {row}: {other:?}"),
        }
    }
}
