//! `StreamCodec`'s default `cast`, `map` and `dispatch` on a codec the jar itself implements
//! (REI's `DisplaySerializerRegistryImpl$1`).
//!
//! `java25.txt` is `demo/Probe.java`'s output on Java 25 against the real 26.3 jar. Here only
//! `demo/` ships, against compile-only stubs. Building is exact and counts nothing; using the
//! built codec is counted, and runs none of the jar's functions.
use horizon_native_java::StdHost;
#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use javac_fixture::Fixture;
const PROBE: &str = include_str!("fixtures/stream_codec_jar_receiver/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/stream_codec_jar_receiver/java25.txt");
const STUB: &str = r#"package net.minecraft.network.codec; import java.util.function.Function; public interface StreamCodec<B,V>{ void encode(B b,V v); V decode(B b); default <O> StreamCodec<B,O> map(Function<? super V,? extends O> to,Function<? super O,? extends V> from){throw new AssertionError();} default <U> StreamCodec<B,U> dispatch(Function<? super U,? extends V> type,Function<? super V,? extends StreamCodec<? super B,? extends U>> codec){throw new AssertionError();} default <S extends B> StreamCodec<S,V> cast(){throw new AssertionError();} }"#;
fn fixture() -> Fixture {
    Fixture::build(
        "stream-codec-jar-receiver",
        &[
            ("net/minecraft/network/codec/StreamCodec.java", STUB),
            ("demo/Probe.java", PROBE),
        ],
    )
}

#[test]
fn defaults_on_a_jar_codec_match_java25() {
    let f = fixture();
    let mut h = f.jar.seed_host(StdHost::new());
    assert_eq!(f.text_on(&mut h, "rows"), ORACLE);
    assert_eq!(h.unknown_host_calls(), Vec::<(String, usize)>::new());
}

#[test]
fn using_the_dispatched_codec_is_counted() {
    let f = fixture();
    let mut h = f.jar.seed_host(StdHost::new());
    f.text_on(&mut h, "counted");
    assert_eq!(
        h.unknown_host_calls(),
        vec![(
            "net/minecraft/network/codec/StreamCodec#decode(Ljava/lang/Object;)Ljava/lang/Object;"
                .to_owned(),
            1
        )]
    );
}
