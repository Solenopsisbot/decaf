#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::StdHost;
use javac_fixture::Fixture;
const VEC2: &str = r#"package net.minecraft.world.phys;
public final class Vec2 { public static final Vec2 ZERO=null, ONE=null, UNIT_X=null, NEG_UNIT_X=null, UNIT_Y=null, NEG_UNIT_Y=null, MAX=null, MIN=null; public final float x; public final float y; public Vec2(float x,float y){this.x=x;this.y=y;} }
"#;
const PROBE: &str = include_str!("fixtures/vec2/demo/Probe.java");
const ORACLE: &str = include_str!("fixtures/vec2/java25.txt");
#[test]
fn vec2_rows_match_java25() {
    let fixture = Fixture::build(
        "vec2",
        &[
            ("net/minecraft/world/phys/Vec2.java", VEC2),
            ("demo/Probe.java", PROBE),
        ],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let text = fixture.text_on(&mut host, "rows");
    assert_eq!(text, ORACLE);
    // Round 13: `Probe` allocates `new Vec2(0f, 0f)` whose unmodelled constructor is now counted.
    assert_eq!(
        host.unknown_host_calls(),
        vec![("net/minecraft/world/phys/Vec2#<init>(FF)V".to_owned(), 1)]
    );
}

/// w1220 P5 stage 2 (a), step 1: a field read of an object that exists runs no code, woven or
/// not, so the host's answer for `Vec2.x` is never a hooked answer, while the hooks are
/// unsettled and every other game answer marks the root. Revert: noting the read again (through
/// `finish_host_call`) marks it.
#[test]
fn an_instance_field_read_is_never_a_hooked_answer() {
    const READS: &str = r#"package demo;
import net.minecraft.world.phys.Vec2;
public final class Reads {
    public static Vec2 zero() { return Vec2.ZERO; }
    public static float x(Vec2 v) { return v.x; }
}
"#;
    let fixture = Fixture::build(
        "vec2_hooks",
        &[
            ("net/minecraft/world/phys/Vec2.java", VEC2),
            ("demo/Reads.java", READS),
        ],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let zero = |host: &mut StdHost| {
        fixture
            .jar
            .invoke_method(
                "demo/Reads",
                "zero",
                "()Lnet/minecraft/world/phys/Vec2;",
                None,
                host,
            )
            .unwrap()
    };
    // Before the rule: the constant, and nothing marked.
    let vector = zero(&mut host);
    assert!(!host.io_file_unknown("/"));
    host.enforce_game_mixin_hooks();
    let x = fixture
        .jar
        .invoke_method_with_args(
            "demo/Reads",
            "x",
            "(Lnet/minecraft/world/phys/Vec2;)F",
            None,
            &[vector],
            &mut host,
        )
        .unwrap();
    assert_eq!(x, horizon_native_java::Value::Float(0.0));
    assert_eq!(host.unknown_host_call_count(), 0);
    assert!(!host.io_file_unknown("/"), "a field read");
    // The control: a static read under the same unsettled hooks marks.
    zero(&mut host);
    assert!(host.io_file_unknown("/"), "a static field read");
}
