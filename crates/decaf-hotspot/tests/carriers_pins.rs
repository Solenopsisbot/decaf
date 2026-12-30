//! `Carriers` shim-pin verification for widened `SimpleParticleType` (Tests B4 #1) and the seven
//! inherited attribute-factory entity classes (Tests B4 #8).
use decaf_hotspot::threads_test_support as rt;
use std::process::Command;

const PROBE: &str = r#"package decaf.rt;

public final class CarriersPinsProbe {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void main(String[] args) throws Exception {
        // Negative twin 1: unpinned synthetic SimpleParticleType / FabricParticleTypes$1 must be rejected.
        Class<?> particle = Class.forName("net.fabricmc.fabric.api.particle.v1.FabricParticleTypes$1");
        check(!Carriers.isFabricSimpleParticleShim(particle),
                "unpinned SimpleParticleType shim must be rejected");
        check(!Carriers.isFabricSimpleParticleShim(Object.class), "Object must be rejected");
        check(!Carriers.isFabricSimpleParticleShim(null), "null must be rejected");

        // Negative twin 2: unpinned synthetic entity classes (including all 7 added in PR #778)
        // must be rejected by isAttributeBuilderSurface().
        check(!Carriers.isAttributeBuilderSurface(),
                "unpinned attribute builder surface must be rejected");
        System.out.println("carriers pins negative checked");
    }
}
"#;

#[test]
fn carriers_rejects_unpinned_particle_and_attribute_shims() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("shim-src");
    let classes = tmp.path().join("shim-classes");
    let runtime = rt::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/EmptyProbe.java",
        "package decaf.rt; final class EmptyProbe {}",
    );
    let write = |rel: &str, body: &str| {
        let p = src.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    };
    let mut files = vec![
        write(
            "net/minecraft/core/particles/ParticleOptions.java",
            "package net.minecraft.core.particles; public interface ParticleOptions {}",
        ),
        write(
            "net/minecraft/core/particles/ParticleType.java",
            "package net.minecraft.core.particles; public abstract class ParticleType { protected ParticleType(boolean b) {} }",
        ),
        write(
            "net/minecraft/core/particles/SimpleParticleType.java",
            "package net.minecraft.core.particles; public class SimpleParticleType extends ParticleType implements ParticleOptions { public SimpleParticleType(boolean b) { super(b); } }",
        ),
        write(
            "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes.java",
            "package net.fabricmc.fabric.api.particle.v1; import net.minecraft.core.particles.SimpleParticleType; public class FabricParticleTypes { public static SimpleParticleType simple() { return new SimpleParticleType(false) {}; } }",
        ),
        write("decaf/rt/CarriersPinsProbe.java", PROBE),
    ];
    for (pkg, cls) in [
        ("net.minecraft.world.entity", "PathfinderMob"),
        ("net.minecraft.world.entity", "AgeableMob"),
        ("net.minecraft.world.entity", "TamableAnimal"),
        ("net.minecraft.world.entity.animal.cow", "AbstractCow"),
        (
            "net.minecraft.world.entity.animal.equine",
            "AbstractChestedHorse",
        ),
        (
            "net.minecraft.world.entity.monster.skeleton",
            "AbstractSkeleton",
        ),
        ("net.minecraft.world.entity.monster.skeleton", "Skeleton"),
    ] {
        let rel = format!("{}/{cls}.java", pkg.replace('.', "/"));
        files.push(write(
            &rel,
            &format!("package {pkg}; public class {cls} {{}}"),
        ));
    }
    std::fs::create_dir_all(&classes).unwrap();
    let compiled = Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(&runtime)
        .arg("-d")
        .arg(&classes)
        .args(&files)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let cp = format!("{}:{}", classes.display(), runtime.display());
    let out = Command::new("java")
        .args(["-cp", &cp, "decaf.rt.CarriersPinsProbe"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "carriers pins negative checked"
    );
}
