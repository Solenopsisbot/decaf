//! Wave 2 Lane W2-D end-to-end tests for `FoodProperties`, `FoodProperties$Builder`,
//! `FoodConstants`, `Foods`, `Consumable`, `Consumable$Builder`, `Consumables`,
//! `PlaySoundConsumeEffect`, and `Item$Properties#food(...)` on HotSpot against the pinned
//! Fabric `fdcd7c055` shims and real SpongePowered Mixin.
//!
//! Set `DECAF_MODMETA_SHIMS` (directory containing `shims.jar` and `facts.txt`),
//! `DECAF_MIXIN_LIBS` (directory with Mixin + ASM + Gson + logging jars) and
//! `DECAF_FABRIC_RESOLVER_CP` (Fabric Loader 0.20.1 + ASM jars) to run. Without those inputs,
//! the tests skip cleanly unless `DECAF_REQUIRE_MODMETA=1` or `DECAF_REQUIRE_MIXIN=1` is set.

use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

#[path = "support/mixin_libs.rs"]
mod mixin_libs;
use mixin_libs::mixin_libs;

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work(name: &str) -> Work {
    let dir = std::env::temp_dir().join(format!("decaf-w2d-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Work(dir)
}

fn write_src(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn class_path(entries: &[&Path]) -> String {
    std::env::join_paths(entries)
        .unwrap()
        .into_string()
        .unwrap()
}

fn javac(cp: &str, sources: &[PathBuf], out: &Path) {
    fs::create_dir_all(out).unwrap();
    let compiled = Command::new("javac")
        .args(["--release", "25", "-cp", cp, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

fn collect_classes(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_classes(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "class") {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, fs::read(&path).unwrap()));
        }
    }
}

fn build_jar(dest: &Path, metadata: Value, classes_dir: &Path, extra_files: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", opts).unwrap();
    zip.write_all(metadata.to_string().as_bytes()).unwrap();
    let mut classes = Vec::new();
    collect_classes(classes_dir, classes_dir, &mut classes);
    for (name, data) in classes {
        zip.start_file(&name, opts).unwrap();
        zip.write_all(&data).unwrap();
    }
    for &(name, data) in extra_files {
        zip.start_file(name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    fs::write(dest, bytes).unwrap();
}

struct Env {
    shims_jar: PathBuf,
    facts: PathBuf,
    rt_classes: PathBuf,
    libs: Vec<PathBuf>,
}

impl Env {
    fn open(work: &Work) -> Option<Self> {
        let require = std::env::var_os("DECAF_REQUIRE_MODMETA").is_some()
            || std::env::var_os("DECAF_REQUIRE_MIXIN").is_some();
        let Some(shims_dir) = std::env::var_os("DECAF_MODMETA_SHIMS").map(PathBuf::from) else {
            let msg = "food_properties tests skipped: DECAF_MODMETA_SHIMS is unset";
            assert!(!require, "{msg}");
            eprintln!("{msg}");
            return None;
        };
        let shims_jar = shims_dir.join("shims.jar");
        let facts = shims_dir.join("facts.txt");
        if !shims_jar.is_file() || !facts.is_file() {
            let msg = format!(
                "food_properties tests skipped: {} lacks shims.jar/facts.txt",
                shims_dir.display()
            );
            assert!(!require, "{msg}");
            eprintln!("{msg}");
            return None;
        }
        let libs = mixin_libs()?;
        let lib_dir = libs[0].parent().unwrap();
        let mut all_libs: Vec<PathBuf> = fs::read_dir(lib_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jar"))
            .collect();
        all_libs.sort();

        let rt_classes = work.0.join("rt");
        let rt_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt");
        let mut sources = Vec::new();
        fn walk_java(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    if p.file_name().is_some_and(|n| n == "fixtures") {
                        continue;
                    }
                    walk_java(&p, out);
                } else if p.extension().is_some_and(|e| e == "java") {
                    out.push(p);
                }
            }
        }
        walk_java(&rt_root, &mut sources);
        let mut cp_parts: Vec<&Path> = vec![shims_jar.as_path()];
        cp_parts.extend(all_libs.iter().map(PathBuf::as_path));
        javac(&class_path(&cp_parts), &sources, &rt_classes);

        Some(Self {
            shims_jar,
            facts,
            rt_classes,
            libs: all_libs,
        })
    }

    fn compile_cp(&self) -> String {
        let mut parts: Vec<&Path> = vec![self.rt_classes.as_path(), self.shims_jar.as_path()];
        parts.extend(self.libs.iter().map(PathBuf::as_path));
        class_path(&parts)
    }

    fn launch(&self, jars: &[&Path], report_file: &Path) -> Value {
        let bin = std::env::var("DECAF_HOTSPOT_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_decaf-hotspot").to_owned());
        let output = Command::new(bin)
            .args(["run", "--kind", "fabric", "--facts"])
            .arg(&self.facts)
            .args(["--cp", &self.compile_cp(), "--report-file"])
            .arg(report_file)
            .args(jars)
            .output()
            .unwrap();
        assert!(
            report_file.is_file(),
            "decaf-hotspot produced no report (status={:?}):\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value =
            serde_json::from_str(&fs::read_to_string(report_file).unwrap()).unwrap();
        assert!(
            output.status.success(),
            "decaf-hotspot exited non-zero: {report}\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        report
    }
}

/// End-to-end Fabric mod exercising `FoodConstants`, `FoodProperties`, `FoodProperties$Builder`,
/// `Foods`, `Consumable`, `Consumable$Builder`, `Consumables`, `PlaySoundConsumeEffect`, and
/// `Item$Properties#food(...)` against exact JDK 25 / MC 26.3 values with zero food/consumable
/// counted calls.
#[test]
fn food_properties_and_consumable_exact_jdk25_values_and_registration() {
    let w = work("exact");
    let Some(env) = Env::open(&w) else {
        return;
    };
    let src_dir = w.0.join("mod-src");
    let cls_dir = w.0.join("mod-cls");
    let mod_src = write_src(
        &src_dir.join("test/w2d/FoodMod.java"),
        r#"package test.w2d;

import java.util.List;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.world.food.FoodConstants;
import net.minecraft.world.food.FoodProperties;
import net.minecraft.world.food.Foods;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemUseAnimation;
import net.minecraft.world.item.component.Consumable;
import net.minecraft.world.item.component.Consumables;
import net.minecraft.world.item.consume_effects.ConsumeEffect;
import net.minecraft.world.item.consume_effects.PlaySoundConsumeEffect;

public final class FoodMod implements ModInitializer {
    private static void check(boolean cond, String msg) {
        if (!cond) throw new AssertionError(msg);
    }

    @Override
    public void onInitialize() {
        // 1. FoodConstants.saturationByModifier IEEE-754 exact single-precision math.
        check(Float.floatToRawIntBits(FoodConstants.saturationByModifier(3, 0.3f)) == 0x3fe66667,
            "sat(3, 0.3f) bits");
        check(Float.floatToRawIntBits(FoodConstants.saturationByModifier(4, 0.3f)) == 0x4019999a,
            "sat(4, 0.3f) bits");
        check(Float.floatToRawIntBits(FoodConstants.saturationByModifier(16777217, 0.3f)) == 0x4b19999a,
            "sat(16777217, 0.3f) bits");
        check(Float.floatToRawIntBits(FoodConstants.saturationByModifier(0, -0.0f)) == 0x80000000,
            "sat(0, -0.0f) signed zero");
        check(Float.isNaN(FoodConstants.saturationByModifier(0, Float.NaN)), "sat(0, NaN)");
        check(Float.isNaN(FoodConstants.saturationByModifier(0, Float.POSITIVE_INFINITY)), "sat(0, Inf)");

        // 2. FoodProperties$Builder defaults, chaining, alwaysEdible, and reusability.
        FoodProperties.Builder fb = new FoodProperties.Builder();
        FoodProperties empty = fb.build();
        check(empty.nutrition() == 0, "default nutrition");
        check(Float.floatToRawIntBits(empty.saturation()) == 0, "default saturation");
        check(!empty.canAlwaysEat(), "default canAlwaysEat");
        check(empty.hashCode() == 1237, "default hashCode=" + empty.hashCode());
        check(empty.toString().equals("FoodProperties[nutrition=0, saturation=0.0, canAlwaysEat=false]"),
            "default toString=" + empty);

        check(fb.nutrition(4) == fb, "nutrition returns this");
        check(fb.saturationModifier(0.3f) == fb, "saturationModifier returns this");
        FoodProperties apple = fb.build();
        check(apple.nutrition() == 4, "apple nutrition");
        check(Float.floatToRawIntBits(apple.saturation()) == 0x4019999a, "apple saturation");
        check(!apple.canAlwaysEat(), "apple canAlwaysEat");
        check(apple.hashCode() == -1021727361, "apple hashCode=" + apple.hashCode());
        check(apple.toString().equals("FoodProperties[nutrition=4, saturation=2.4, canAlwaysEat=false]"),
            "apple toString=" + apple);

        check(fb.alwaysEdible() == fb, "alwaysEdible returns this");
        FoodProperties alwaysApple = fb.build();
        check(alwaysApple.canAlwaysEat(), "alwaysApple canAlwaysEat");
        check(!apple.canAlwaysEat(), "previous build unaffected");
        check(alwaysApple.hashCode() == -1021727367, "alwaysApple hashCode=" + alwaysApple.hashCode());
        check(!apple.equals(alwaysApple), "apple != alwaysApple");
        check(alwaysApple.equals(new FoodProperties(4, 2.4f, true)), "alwaysApple == direct ctor");

        // 3. Record equals IEEE-754 Float.compare semantics.
        FoodProperties posZero = new FoodProperties(0, 0.0f, false);
        FoodProperties negZero = new FoodProperties(0, -0.0f, false);
        check(!posZero.equals(negZero), "+0.0f != -0.0f");
        check(negZero.hashCode() == -2147482411, "negZero hashCode=" + negZero.hashCode());
        FoodProperties nan1 = new FoodProperties(6, Float.NaN, false);
        FoodProperties nan2 = new FoodProperties(6, Float.intBitsToFloat(0x7fc00001), false);
        check(nan1.equals(nan2), "NaN payloads equal");
        check(nan1.hashCode() == 2017467227 && nan2.hashCode() == 2017467227, "NaN hashCode");
        check(!apple.equals(null) && !apple.equals("x") && apple.equals(apple), "null/type/self equals");

        // 4. Vanilla Foods static constants (identity + exact values).
        check(Foods.APPLE == Foods.APPLE, "Foods.APPLE singleton identity");
        check(Foods.APPLE.equals(apple), "Foods.APPLE == built apple");
        check(Foods.CHORUS_FRUIT.canAlwaysEat(), "Foods.CHORUS_FRUIT alwaysEdible");
        check(Foods.GOLDEN_APPLE.nutrition() == 4
            && Float.floatToRawIntBits(Foods.GOLDEN_APPLE.saturation()) == Float.floatToRawIntBits(9.6f)
            && Foods.GOLDEN_APPLE.canAlwaysEat(), "Foods.GOLDEN_APPLE");
        check(Foods.RABBIT_STEW.nutrition() == 10, "Foods.RABBIT_STEW");

        // 5. Consumable, Consumable$Builder, Consumables, PlaySoundConsumeEffect.
        Consumable defFood = Consumables.DEFAULT_FOOD;
        check(defFood == Consumables.DEFAULT_FOOD, "DEFAULT_FOOD singleton identity");
        check(Float.floatToRawIntBits(defFood.consumeSeconds()) == Float.floatToRawIntBits(1.6f), "DEFAULT_FOOD seconds");
        check(defFood.animation() == ItemUseAnimation.EAT, "DEFAULT_FOOD animation");
        check(defFood.sound() == SoundEvents.GENERIC_EAT, "DEFAULT_FOOD sound");
        check(defFood.hasConsumeParticles(), "DEFAULT_FOOD particles");
        check(defFood.onConsumeEffects().isEmpty(), "DEFAULT_FOOD effects empty");
        check(defFood.consumeTicks() == 32, "DEFAULT_FOOD ticks");
        check(defFood.shouldEmitParticlesAndSounds(24), "emit at 24");
        check(!defFood.shouldEmitParticlesAndSounds(25), "no emit at 25");

        Consumable defDrink = Consumables.DEFAULT_DRINK;
        check(defDrink == Consumables.DEFAULT_DRINK, "DEFAULT_DRINK singleton identity");
        check(defDrink.animation() == ItemUseAnimation.DRINK, "DEFAULT_DRINK animation");
        check(defDrink.sound() == SoundEvents.GENERIC_DRINK, "DEFAULT_DRINK sound");
        check(!defDrink.hasConsumeParticles(), "DEFAULT_DRINK no particles");
        check(!defFood.equals(defDrink), "DEFAULT_FOOD != DEFAULT_DRINK");
        check(defFood.equals(Consumables.defaultFood().build()), "DEFAULT_FOOD == defaultFood().build()");
        check(defDrink.equals(Consumables.defaultDrink().build()), "DEFAULT_DRINK == defaultDrink().build()");

        Consumable kelp = Consumables.DRIED_KELP;
        check(Float.floatToRawIntBits(kelp.consumeSeconds()) == Float.floatToRawIntBits(0.8f), "DRIED_KELP seconds");
        check(kelp.consumeTicks() == 16, "DRIED_KELP ticks");

        Consumable ominous = Consumables.OMINOUS_BOTTLE;
        check(ominous.onConsumeEffects().size() == 1, "OMINOUS_BOTTLE 1 effect");
        ConsumeEffect oe = ominous.onConsumeEffects().get(0);
        check(oe instanceof PlaySoundConsumeEffect ps && ps.sound() == SoundEvents.OMINOUS_BOTTLE_DISPOSE,
            "OMINOUS_BOTTLE PlaySoundConsumeEffect");

        Consumable.Builder cb = Consumable.builder();
        check(cb.consumeSeconds(2.5f) == cb, "cb.consumeSeconds");
        check(cb.animation(ItemUseAnimation.BOW) == cb, "cb.animation");
        check(cb.sound(SoundEvents.GENERIC_DRINK) == cb, "cb.sound");
        check(cb.hasConsumeParticles(false) == cb, "cb.hasConsumeParticles");
        check(cb.soundAfterConsume(SoundEvents.GENERIC_EAT) == cb, "cb.soundAfterConsume");
        Consumable custom1 = cb.build();
        Consumable custom2 = cb.build();
        check(custom1.consumeTicks() == 50, "custom ticks");
        check(custom1.animation() == ItemUseAnimation.BOW, "custom animation");
        check(custom1.sound() == SoundEvents.GENERIC_DRINK, "custom sound");
        check(!custom1.hasConsumeParticles(), "custom particles");
        check(custom1.onConsumeEffects() == custom2.onConsumeEffects(), "26.3 shares builder list");
        check(custom1.onConsumeEffects().size() == 1, "custom 1 effect");
        PlaySoundConsumeEffect ps1 = (PlaySoundConsumeEffect) custom1.onConsumeEffects().get(0);
        PlaySoundConsumeEffect ps2 = new PlaySoundConsumeEffect(SoundEvents.GENERIC_EAT);
        check(ps1.equals(ps2), "PlaySoundConsumeEffect.equals");
        check(custom1.equals(custom2), "custom1 == custom2");

        // Null components stay intact with exact JDK 25 hashCode/equals/toString.
        Consumable nullC = new Consumable(-0.0f, null, null, false, null);
        check(nullC.hashCode() == -2147445301, "nullC hashCode=" + nullC.hashCode());
        check(nullC.toString().equals(
            "Consumable[consumeSeconds=-0.0, animation=null, sound=null, hasConsumeParticles=false, onConsumeEffects=null]"),
            "nullC toString=" + nullC);
        check(!nullC.equals(new Consumable(0.0f, null, null, false, null)), "Consumable +0.0f != -0.0f");

        // 6. Item$Properties#food(FoodProperties) and food(FoodProperties, Consumable) registration.
        Identifier id1 = Identifier.fromNamespaceAndPath("w2d", "snack_1");
        ResourceKey<Item> key1 = ResourceKey.create(Registries.ITEM, id1);
        Item item1 = new Item(new Item.Properties().setId(key1).stacksTo(16).food(alwaysApple));
        Registry.register(BuiltInRegistries.ITEM, id1, item1);

        Identifier id2 = Identifier.fromNamespaceAndPath("w2d", "snack_2");
        ResourceKey<Item> key2 = ResourceKey.create(Registries.ITEM, id2);
        Item item2 = new Item(new Item.Properties().setId(key2).food(Foods.APPLE, custom1));
        Registry.register(BuiltInRegistries.ITEM, id2, item2);

        Identifier id3 = Identifier.fromNamespaceAndPath("w2d", "snack_3");
        ResourceKey<Item> key3 = ResourceKey.create(Registries.ITEM, id3);
        Item item3 = new Item(new Item.Properties().setId(key3)
            .component(DataComponents.FOOD, apple)
            .component(DataComponents.CONSUMABLE, custom1));
        Registry.register(BuiltInRegistries.ITEM, id3, item3);
    }
}
"#,
    );
    javac(&env.compile_cp(), &[mod_src], &cls_dir);
    let mod_jar = w.0.join("w2d-food-mod.jar");
    build_jar(
        &mod_jar,
        json!({
            "schemaVersion": 1,
            "id": "w2d_food",
            "version": "1.0.0",
            "entrypoints": { "main": ["test.w2d.FoodMod"] }
        }),
        &cls_dir,
        &[],
    );

    let report_path = w.0.join("report.json");
    let report = env.launch(&[mod_jar.as_path()], &report_path);
    assert_eq!(
        report["failed"],
        json!([]),
        "FoodMod entrypoint failed: {report}"
    );
    let regs = report["registrations"].as_array().unwrap();
    assert!(
        regs.iter().any(|r| r["id"] == "w2d:snack_1"),
        "missing w2d:snack_1: {report}"
    );
    assert!(
        regs.iter().any(|r| r["id"] == "w2d:snack_2"),
        "missing w2d:snack_2: {report}"
    );
    assert!(
        regs.iter().any(|r| r["id"] == "w2d:snack_3"),
        "missing w2d:snack_3: {report}"
    );
    // Every food/consumable operation was answered with 0 counted calls; the ONLY count is the
    // honest declaration omission (the loader vocabulary does not yet carry minecraft:food).
    let calls = report["unknown_host_calls"].as_array().unwrap();
    assert_eq!(
        calls.as_slice(),
        &[json!([
            "net/minecraft/core/Registry#register minecraft:item: the declaration cannot carry minecraft:food / consumable / use components",
            3
        ])],
        "unexpected counted calls: {calls:?}"
    );
}

/// Real SpongePowered Mixin companion jars targeting each food/consumable/Item$Properties class
/// must cause that class's modelled operations to count (honesty rule: ZERO silent wrong answers!).
#[test]
fn real_mixins_targeting_food_and_consumable_classes_count_answers() {
    let w = work("mixins");
    let Some(env) = Env::open(&w) else {
        return;
    };

    struct Case {
        slug: &'static str,
        target_class: &'static str,
        mixin_class: &'static str,
        mixin_src: &'static str,
        probe_body: &'static str,
        expected_counted_substring: &'static str,
    }

    let cases = [
        Case {
            slug: "food_constants",
            target_class: "net.minecraft.world.food.FoodConstants",
            mixin_class: "FoodConstantsMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.food.FoodConstants;
@Mixin(FoodConstants.class)
public class FoodConstantsMixin { public void marker() {} }"#,
            probe_body: r#"FoodConstants.saturationByModifier(4, 0.3f);"#,
            expected_counted_substring: "net/minecraft/world/food/FoodConstants#saturationByModifier(IF)F",
        },
        Case {
            slug: "food_properties",
            target_class: "net.minecraft.world.food.FoodProperties",
            mixin_class: "FoodPropertiesMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.food.FoodProperties;
@Mixin(FoodProperties.class)
public class FoodPropertiesMixin { public void marker() {} }"#,
            probe_body: r#"FoodProperties fp = new FoodProperties(4, 2.4f, false); fp.nutrition();"#,
            expected_counted_substring: "net/minecraft/world/food/FoodProperties#<init>(IFZ)V",
        },
        Case {
            slug: "food_builder",
            target_class: "net.minecraft.world.food.FoodProperties$Builder",
            mixin_class: "FoodBuilderMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.food.FoodProperties;
@Mixin(FoodProperties.Builder.class)
public class FoodBuilderMixin { public void marker() {} }"#,
            probe_body: r#"new FoodProperties.Builder().nutrition(4);"#,
            expected_counted_substring: "net/minecraft/world/food/FoodProperties$Builder#<init>()V",
        },
        Case {
            slug: "consumable",
            target_class: "net.minecraft.world.item.component.Consumable",
            mixin_class: "ConsumableMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.item.component.Consumable;
@Mixin(Consumable.class)
public class ConsumableMixin { public void marker() {} }"#,
            probe_body: r#"Consumable.builder();"#,
            expected_counted_substring: "net/minecraft/world/item/component/Consumable#builder()Lnet/minecraft/world/item/component/Consumable$Builder;",
        },
        Case {
            slug: "consumable_builder",
            target_class: "net.minecraft.world.item.component.Consumable$Builder",
            mixin_class: "ConsumableBuilderMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.item.component.Consumable;
@Mixin(Consumable.Builder.class)
public class ConsumableBuilderMixin { public void marker() {} }"#,
            probe_body: r#"Consumables.defaultFood();"#,
            expected_counted_substring: "net/minecraft/world/item/component/Consumables#defaultFood()Lnet/minecraft/world/item/component/Consumable$Builder;",
        },
        Case {
            slug: "consumables",
            target_class: "net.minecraft.world.item.component.Consumables",
            mixin_class: "ConsumablesMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.item.component.Consumables;
@Mixin(Consumables.class)
public class ConsumablesMixin { public void marker() {} }"#,
            probe_body: r#"Consumables.defaultFood();"#,
            expected_counted_substring: "net/minecraft/world/item/component/Consumables#defaultFood()Lnet/minecraft/world/item/component/Consumable$Builder;",
        },
        Case {
            slug: "item_properties",
            target_class: "net.minecraft.world.item.Item$Properties",
            mixin_class: "ItemPropertiesMixin",
            mixin_src: r#"package test.w2d.mixin;
import org.spongepowered.asm.mixin.Mixin;
import net.minecraft.world.item.Item;
@Mixin(Item.Properties.class)
public class ItemPropertiesMixin { public void marker() {} }"#,
            probe_body: r#"FoodProperties fp = new FoodProperties.Builder().nutrition(4).saturationModifier(0.3f).build();
new Item.Properties().food(fp);"#,
            expected_counted_substring: "net/minecraft/world/item/Item$Properties#food(Lnet/minecraft/world/food/FoodProperties;)Lnet/minecraft/world/item/Item$Properties;",
        },
    ];

    for case in cases {
        let case_dir = w.0.join(case.slug);
        let probe_src_dir = case_dir.join("probe-src");
        let probe_cls_dir = case_dir.join("probe-cls");
        let probe_src = write_src(
            &probe_src_dir.join("test/w2d/ProbeMod.java"),
            &format!(
                r#"package test.w2d;
import net.fabricmc.api.ModInitializer;
import net.minecraft.world.food.FoodConstants;
import net.minecraft.world.food.FoodProperties;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.component.Consumable;
import net.minecraft.world.item.component.Consumables;
public final class ProbeMod implements ModInitializer {{
    @Override public void onInitialize() {{
        {}
    }}
}}
"#,
                case.probe_body
            ),
        );
        javac(&env.compile_cp(), &[probe_src], &probe_cls_dir);
        let probe_jar = case_dir.join("probe.jar");
        build_jar(
            &probe_jar,
            json!({
                "schemaVersion": 1,
                "id": format!("probe_{}", case.slug),
                "version": "1.0.0",
                "entrypoints": { "main": ["test.w2d.ProbeMod"] }
            }),
            &probe_cls_dir,
            &[],
        );

        let mixin_src_dir = case_dir.join("mixin-src");
        let mixin_cls_dir = case_dir.join("mixin-cls");
        let mixin_src = write_src(
            &mixin_src_dir.join(format!("test/w2d/mixin/{}.java", case.mixin_class)),
            case.mixin_src,
        );
        javac(&env.compile_cp(), &[mixin_src], &mixin_cls_dir);
        let mixin_cfg = json!({
            "required": true,
            "package": "test.w2d.mixin",
            "compatibilityLevel": "JAVA_25",
            "mixins": [case.mixin_class]
        })
        .to_string();
        let cfg_name = format!("{}.mixins.json", case.slug);
        let mixin_jar = case_dir.join("mixin.jar");
        build_jar(
            &mixin_jar,
            json!({
                "schemaVersion": 1,
                "id": format!("mixin_{}", case.slug),
                "version": "1.0.0",
                "mixins": [cfg_name]
            }),
            &mixin_cls_dir,
            &[(&cfg_name, mixin_cfg.as_bytes())],
        );

        let report_path = case_dir.join("report.json");
        let report = env.launch(&[probe_jar.as_path(), mixin_jar.as_path()], &report_path);
        let calls = report["unknown_host_calls"].as_array().unwrap();
        assert!(
            calls.iter().any(|row| {
                row[0]
                    .as_str()
                    .is_some_and(|s| s.contains(case.expected_counted_substring))
            }),
            "case {} (mixin targeting {}): expected `{}` to be counted, got calls={calls:?}, report={report}",
            case.slug,
            case.target_class,
            case.expected_counted_substring
        );
    }
}
