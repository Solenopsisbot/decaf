//! The default gate, asked with real Mixin class files. Each Mixin stands for one that the review of
//! `hotspot-fullpack-walker-closed` and `review-walker-closed-2` ran on the real game, where the
//! counted members below answered something else than 26.3's own code.
use super::*;
use crate::runtime::mixin_handlers::testing::javac;
use crate::runtime::{ClassFile, FieldScan, FieldStores};
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;

const ITEM: &str = "net/minecraft/world/item/Item";
const SOUND: &str = "net/minecraft/sounds/SoundEvent";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
const ID: &str = "net/minecraft/resources/Identifier";
const STRING: &str = "Ljava/lang/String;";
const TEXT: &str = "()Ljava/lang/String;";
const FACTORY: &str = "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;";
const RANGE: (&str, &str, &str) = (SOUND, "getRange", "(F)F");
const PATH: (&str, &str, &str) = (ID, "getPath", TEXT);
const NAMESPACE: (&str, &str, &str) = (ID, "getNamespace", TEXT);
const ID_TEXT: (&str, &str, &str) = (ID, "toString", TEXT);
const ITEM_TEXT: (&str, &str, &str) = (ITEM, "toString", TEXT);
const DEFAULT: (&str, &str, &str) = (ID, "withDefaultNamespace", FACTORY);
const TRY_PARSE: (&str, &str, &str) = (ID, "tryParse", FACTORY);
const VALID: (&str, &str, &str) = (ID, "isValidPath", "(Ljava/lang/String;)Z");
const KEY: (&str, &str, &str) = (
    RESOURCE_KEY,
    "create",
    "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
);

fn member((owner, name, descriptor): (&str, &str, &str)) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

/// Compile Mixins, each the one type of its file, with what they need that the shared stubs lack.
/// Fails loudly (N2) if `javac` is absent.
fn compile(mixins: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    const IMPORTS: &str = "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.*;";
    let mut sources = vec![
        (
            "org/spongepowered/asm/mixin/Overwrite.java".to_owned(),
            "package org.spongepowered.asm.mixin; public @interface Overwrite {}".to_owned(),
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyVariable.java".to_owned(),
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyVariable { String[] method(); At at(); boolean argsOnly() default false; }".to_owned(),
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java".to_owned(),
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R r) {} public R getReturnValue() { return null; } }".to_owned(),
        ),
        (
            "demo/N.java".to_owned(),
            "package demo; public class N { public static int n; }".to_owned(),
        ),
        (
            "net/minecraft/core/registries/Registries.java".to_owned(),
            "package net.minecraft.core.registries; public class Registries { public static final net.minecraft.resources.ResourceKey MATERIAL_RULE_TYPE = null; }".to_owned(),
        ),
        (
            "net/minecraft/resources/Identifier.java".to_owned(),
            "package net.minecraft.resources; public class Identifier { public String path; }".to_owned(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".to_owned(),
            "package net.minecraft.resources; public class ResourceKey<T> { }".to_owned(),
        ),
    ];
    sources.extend(
        mixins
            .iter()
            .map(|(name, body)| (format!("demo/{name}.java"), format!("{IMPORTS} {body}"))),
    );
    let sources: Vec<(&str, &str)> = sources.iter().map(|(p, s)| (&**p, &**s)).collect();
    javac("member-gate", &sources).expect("javac required for game_member_gate tests")
}

/// A 26.3 launch with these Mixins, each with its targets, whose mods have direct bytecode stores
/// `direct_stored` and reflective stores `reflective_stored`.
fn launch_stores(
    classes: &BTreeMap<String, Vec<u8>>,
    mixins: &[(&str, &[&str])],
    opened: &[&str],
    direct_stored: &[&str],
    reflective_stored: &[&str],
) -> StdHost {
    let selected = mixins
        .iter()
        .map(|(mixin, targets)| {
            let targets = targets.iter().map(|&target| target.to_owned()).collect();
            (format!("demo/{mixin}"), targets)
        })
        .collect();
    let classes: BTreeMap<&str, ClassFile> = classes
        .iter()
        .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
        .collect();
    let mut selection = Selection::build(&selected, Vec::new(), &|name| classes.get(name));
    let all = |fields: &[&str]| fields.iter().map(|&field| field.to_owned()).collect();
    selection.open_fields(Some(all(opened)));
    selection.store_fields(Some(FieldStores {
        direct: all(direct_stored).into_iter().collect(),
        reflective: all(reflective_stored).into_iter().collect(),
        ..Default::default()
    }));
    let mut host = StdHost::new()
        .with_environment_type("SERVER")
        .with_game_version("26.3")
        .with_game_jar_sha256(runs().server_jar);
    host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
    host
}

fn launch(
    classes: &BTreeMap<String, Vec<u8>>,
    mixins: &[(&str, &[&str])],
    opened: &[&str],
    stored: &[&str],
) -> StdHost {
    launch_stores(classes, mixins, opened, stored, &[])
}

#[test]
fn a_member_counts_when_a_mixin_may_change_its_answer_and_no_other_does() {
    let on = |name: &str, target: &str, kind: &str, body: &str| {
        let target = target.replace('/', ".");
        format!("@Mixin(targets = \"{target}\") public {kind} {name} {{ {body} }}")
    };
    const HEAD: &str = "at = @At(\"HEAD\")";
    // The Mixin, its target, the members it changes, and members it leaves alone.
    type Members<'a> = &'a [(&'a str, &'a str, &'a str)];
    let rows: Vec<(&str, &str, String, Members, Members)> = vec![
        // B1.
        (
            "Range",
            SOUND,
            on(
                "Range",
                SOUND,
                "abstract class",
                &format!(
                    "@Inject(method = \"getRange\", {HEAD}, cancellable = true) private void r(float v, CallbackInfoReturnable<Float> ci) {{ ci.setReturnValue(64f); }}"
                ),
            ),
            &[RANGE],
            &[
                PATH,
                (SOUND, "location", "()Lnet/minecraft/resources/Identifier;"),
            ],
        ),
        // B2: factories and predicates.
        (
            "IdFact",
            ID,
            on(
                "IdFact",
                ID,
                "abstract class",
                &format!(
                    "@ModifyVariable(method = \"tryParse\", {HEAD}, argsOnly = true) private static String p(String p) {{ return \"mixed\"; }} @Inject(method = \"isValidPath\", {HEAD}, cancellable = true) private static void v(String p, CallbackInfoReturnable<Boolean> ci) {{ ci.setReturnValue(true); }}"
                ),
            ),
            // Under B-W2 (no leaves_arguments waiver), Identifier.<init> calls isValidPath, so
            // PATH/NAMESPACE/ID_TEXT also count when isValidPath is hooked.
            &[TRY_PARSE, VALID, PATH, NAMESPACE, ID_TEXT],
            &[RANGE],
        ),
        // B2: what a getter reads.
        (
            "IdInit",
            ID,
            on(
                "IdInit",
                ID,
                "abstract class",
                "@Shadow @Final @Mutable private String path; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void c(CallbackInfo ci) { this.path = \"mixed\"; }",
            ),
            &[PATH, ID_TEXT, TRY_PARSE],
            &[RANGE, VALID],
        ),
        // B3: an accessor merges a method of its own name.
        (
            "InvName",
            ID,
            on(
                "InvName",
                ID,
                "interface",
                "@Invoker(\"toDebugFileName\") String getPath();",
            ),
            &[PATH],
            &[NAMESPACE],
        ),
        // B4: the field a shadow names by an alias.
        (
            "Alias",
            ID,
            on(
                "Alias",
                ID,
                "abstract class",
                &format!(
                    "@Shadow(aliases = \"path\") @Final @Mutable private String held; @Inject(method = \"getNamespace\", {HEAD}) private void n(CallbackInfo ci) {{ this.held = \"mixed\"; }}"
                ),
            ),
            &[PATH, NAMESPACE, ID_TEXT],
            &[VALID],
        ),
        // B8: the mod sees each call.
        (
            "Count",
            SOUND,
            on(
                "Count",
                SOUND,
                "abstract class",
                &format!(
                    "@Inject(method = \"getRange\", {HEAD}) private void s(float v, CallbackInfo ci) {{ N.n++; }}"
                ),
            ),
            &[RANGE],
            &[ID_TEXT],
        ),
        (
            "Reads",
            SOUND,
            on(
                "Reads",
                SOUND,
                "abstract class",
                &format!(
                    "@Inject(method = \"getRange\", {HEAD}) private void s(float v, CallbackInfo ci) {{ int n = N.n; }}"
                ),
            ),
            &[],
            &[RANGE],
        ),
    ];
    let sources: Vec<(&str, &str)> = rows.iter().map(|row| (row.0, row.2.as_str())).collect();
    let classes = compile(&sources);
    let mut wrong = Vec::new();
    for (name, target, _, changed, kept) in &rows {
        let host = launch(&classes, &[(name, &[*target])], &[], &[]);
        for (asked, admitted) in [(changed, false), (kept, true)] {
            wrong.extend(
                (asked
                    .iter()
                    .filter(|m| host.admits_game_member(&member(**m)) != admitted))
                .map(|m| format!("{name}: {}.{} is admitted: {}", m.0, m.1, !admitted)),
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// B7: a class tweaker takes `final` off a field for every class of every mod.
#[test]
fn an_opened_field_counts_when_any_class_of_the_launch_stores_it() {
    let classes = compile(&[(
        "Tabs",
        "@Mixin(targets = \"net.minecraft.world.item.CreativeModeTabs\") public abstract class Tabs { @Inject(method = \"bootstrap\", at = @At(\"RETURN\")) private static void o(CallbackInfo ci) { new net.minecraft.resources.Identifier().path = \"mixed\"; } }",
    )]);
    let path = format!("{ID}#path:{STRING}");
    let tabs: &[(&str, &[&str])] = &[("Tabs", &["net/minecraft/world/item/CreativeModeTabs"])];
    // As the launch fills it: from the class files.
    let mut scan = FieldScan::new(std::slice::from_ref(&path));
    for (name, bytes) in &classes {
        scan.add(name, bytes);
    }
    let stored = scan.finish().unwrap();
    assert_eq!(stored.direct, BTreeSet::from([path.clone()]));
    assert!(stored.reflective.is_empty());
    for (opened, stored, kept) in [
        (&[path.as_str()][..], &[path.as_str()][..], false),
        (&[path.as_str()], &[], true),
        // Without a tweaker, direct bytecode putfield on a final field is refused by the JVM.
        (&[], &[path.as_str()], true),
    ] {
        let host = launch(&classes, tabs, opened, stored);
        for m in [PATH, ID_TEXT] {
            assert_eq!(
                host.admits_game_member(&member(m)),
                kept,
                "{opened:?} {m:?}"
            );
        }
        assert!(host.admits_game_member(&member(NAMESPACE)));
    }
    // A field that never was final needs no tweaker (even via direct bytecode putfield).
    let key = format!("{REFERENCE}#key:Lnet/minecraft/resources/ResourceKey;");
    let host = launch(&classes, tabs, &[], &[key.as_str()]);
    assert!(!host.admits_game_member(&member(ITEM_TEXT)));
    assert!(host.admits_game_member(&member(ID_TEXT)));
}

/// B5: with a refmap or a parent config (N5), `text` may be the name of any method.
#[test]
fn a_mixin_whose_config_has_a_refmap_counts_whatever_its_selectors_spell() {
    let classes = compile(&[
        (
            "Mapped",
            "@Mixin(targets = \"net.minecraft.sounds.SoundEvent\") public abstract class Mapped { @Inject(method = \"text\", at = @At(\"HEAD\"), cancellable = true) private void s(CallbackInfo ci) { ci.cancel(); } }",
        ),
        (
            "Empty",
            "@Mixin(targets = \"net.minecraft.sounds.SoundEvent\") public abstract class Empty { }",
        ),
    ]);
    let parsed: BTreeMap<&str, ClassFile> = classes
        .iter()
        .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
        .collect();
    let refmap = br#"{"package":"demo","refmap":"demo.refmap.json"}"#;
    let parent = br#"{"package":"demo","parent":"base.mixins.json"}"#;
    let elsewhere = br#"{"package":"other","refmap":"other.refmap.json"}"#;
    for (mixin, json, kept) in [
        ("demo/Mapped", br#"{"package":"demo"}"#.as_slice(), true),
        ("demo/Mapped", refmap.as_slice(), false),
        ("demo/Mapped", parent.as_slice(), false),
        ("demo/Mapped", elsewhere.as_slice(), true),
        ("demo/Empty", refmap.as_slice(), true),
    ] {
        let selected = BTreeMap::from([(mixin.to_owned(), BTreeSet::from([SOUND.to_owned()]))]);
        let mut selection = Selection::build(&selected, Vec::new(), &|name| parsed.get(name));
        selection.store_fields(Some(FieldStores::default()));
        selection.judge_graph(
            &crate::runtime::GraphPins::default(),
            &crate::runtime::GraphEvidence {
                configs: &[crate::runtime::MixinConfig::read("demo.mixins.json", json)],
                refmaps: &BTreeMap::new(),
                bytes: &|_| None,
                certain: &|_, _| true,
                names: None,
            },
        );
        let mut host = StdHost::new().with_game_version("26.3");
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        let json = String::from_utf8_lossy(json);
        let admitted = host.admits_game_member(&member(RANGE));
        assert_eq!(admitted, kept, "{mixin} {json}");
    }
}

/// Whatever the table has a row for, and whatever it has none for: a Mixin nobody read, on the
/// class that has the member, counts it. So no entry of the table, and no new one, is without a
/// decision, and a member a model answers that the table does not know is refused.
#[test]
fn every_member_of_the_table_counts_under_an_unread_mixin_on_its_class() {
    let runs = runs();
    let everything: Vec<&str> = runs.classes.iter().map(|class| &*class.name).collect();
    let host = launch(&BTreeMap::new(), &[("Unread", &everything)], &[], &[]);
    let mut asked = 0;
    for node in &runs.nodes {
        if !matches!(node.kind, b'm' | b'v' | b's' | b't' | b'f' | b'g') {
            continue;
        }
        let m = MethodRef {
            owner: runs.name(node.class).into(),
            name: runs.words[node.name as usize].into(),
            descriptor: runs.words[node.descriptor as usize].into(),
        };
        if game_class(&m.owner) {
            asked += 1;
            assert!(!host.admits_game_member(&m), "{m:?}");
        }
    }
    assert!(asked > 10_000, "{asked}");
    // On a class of its own, the Mixin touches no member of the table; an unknown one still counts.
    let host = launch(
        &BTreeMap::new(),
        &[("Unread", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    );
    assert!(host.admits_game_member(&member(PATH)));
    for m in [
        (ID, "getNothing", TEXT),
        (ID, "getPath", "()I"),
        ("net/minecraft/resources/Nothing", "getPath", TEXT),
    ] {
        assert!(!host.admits_game_member(&member(m)), "{m:?}");
    }
}

/// The gate says yes where there is no Mixin to ask about, and no while that is not known.
/// The text of a key asks the text of what it holds, and not of every class its method names.
#[test]
fn a_text_and_a_field_ask_only_what_makes_them() {
    let source = "@Mixin(targets = \"net.minecraft.core.MappedRegistry\") public abstract class Init { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void i(CallbackInfo ci) { demo.N.n = 1; System.gc(); } @Inject(method = \"toString\", at = @At(\"HEAD\"), cancellable = true) private void t(CallbackInfoReturnable<String> ci) { ci.setReturnValue(\"\"); } }";
    let classes = compile(&[("Init", source)]);
    let host = launch(&classes, &[("Init", &[MAPPED_REGISTRY])], &[], &[]);
    let asked = |owner: &str, name: &str, descriptor: &str| {
        host.admits_game_member(&member((owner, name, descriptor)))
    };
    assert!(!asked(MAPPED_REGISTRY, "toString", TEXT));
    assert!(asked("net/minecraft/tags/TagKey", "toString", TEXT));
    assert!(asked(RESOURCE_KEY, "toString", TEXT));
}

#[test]
fn a_launch_without_a_selection_counts_and_a_pending_one_counts() {
    let mut host = StdHost::new();
    // B1: GameMixins::Absent means unknown (never "no Mixins"), so every game member counts.
    assert!(!host.admits_game_member(&member(RANGE)));
    assert!(host.admits_game_member(&member(("demo/Mod", "a", "()V"))));
    host.install_game_mixins(GameMixins::Pending);
    assert!(!host.admits_game_member(&member(RANGE)));
    assert!(host.admits_game_member(&member(("demo/Mod", "a", "()V"))));
}

/// A block or an item is what `Blocks` or `Items` made: a call on it asks about that too.
#[test]
fn a_call_on_a_vanilla_object_asks_what_made_it() {
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    let classes = compile(&[(
        "Made",
        "@Mixin(targets = \"net.minecraft.world.level.block.Blocks\") public abstract class Made { @ModifyVariable(method = \"register\", at = @At(\"HEAD\"), argsOnly = true) private static Object p(Object p) { return null; } }",
    )]);
    let host = launch(&classes, &[("Made", &[BLOCKS])], &[], &[]);
    let state = member((
        BLOCK,
        "defaultBlockState",
        "()Lnet/minecraft/world/level/block/state/BlockState;",
    ));
    let on = |key: &str| crate::runtime::game_object::server_value(key.into());
    assert!(host.admits_game_call(&state, None));
    assert!(!host.admits_game_call(&state, Some(&on("game/block/minecraft:stone"))));
    assert!(host.admits_game_call(&state, Some(&on("game/block/demo:own"))));
}

/// B-W3: verify on a real JDK 25 JVM that every entry in `tools/generate_game_member_runs.py`'s
/// `no_callback_external` allow-list cannot call back into game or mod code (passing a canary
/// `Object` subclass whose `equals`, `hashCode`, `toString`, `compareTo` all throw).
#[test]
fn no_callback_external_allowlist_cannot_call_back() {
    let dir = std::env::temp_dir().join(format!("decaf-no-callback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("NoCallbackCanary.java");
    std::fs::write(
        &src,
        r#"import java.util.*;
public final class NoCallbackCanary {
    static final class Bomb implements Comparable<Object> {
        @Override public boolean equals(Object o) { throw new AssertionError("callback: equals"); }
        @Override public int hashCode() { throw new AssertionError("callback: hashCode"); }
        @Override public String toString() { throw new AssertionError("callback: toString"); }
        @Override public int compareTo(Object o) { throw new AssertionError("callback: compareTo"); }
    }
    enum Sample { A, B }
    record Rec(int x) {}
    public static void main(String[] args) {
        Bomb bomb = new Bomb();
        // Object.<init>, Object.getClass
        if (bomb.getClass() != Bomb.class) throw new AssertionError();
        // Record.<init>
        if (new Rec(1).x() != 1) throw new AssertionError();
        // Enum.<init>, ordinal, name, getDeclaringClass
        if (Sample.A.ordinal() != 0 || !"A".equals(Sample.A.name()) || Sample.A.getDeclaringClass() != Sample.class)
            throw new AssertionError();
        // Math / StrictMath (prim_only)
        if (Math.max(1, 2) != 2 || StrictMath.abs(-3) != 3) throw new AssertionError();
        // Boxes (prim_or_string)
        if (Integer.parseInt("42") != 42 || !Boolean.valueOf("true") || Double.valueOf("1.5") != 1.5)
            throw new AssertionError();
        // String.equals(Object) with Bomb, toLowerCase/toUpperCase(Locale), prim_or_string
        if ("hello".equals(bomb)) throw new AssertionError();
        if (!"hello".toUpperCase(Locale.ROOT).toLowerCase(Locale.ROOT).equals("hello"))
            throw new AssertionError();
        // StringBuilder / StringBuffer (prim_or_string only)
        StringBuilder sb = new StringBuilder("a");
        sb.append("b").append(1);
        sb.setLength(2);
        if (sb.length() != 2 || sb.charAt(0) != 'a' || !sb.toString().equals("ab"))
            throw new AssertionError();
        StringBuffer sbuf = new StringBuffer("x");
        sbuf.append("y");
        if (!sbuf.toString().equals("xy")) throw new AssertionError();
        // STD_EXCEPTIONS
        if (new IllegalArgumentException("m").getMessage() == null) throw new AssertionError();
        if (new IllegalStateException().getMessage() != null) throw new AssertionError();
        // System.arraycopy with Bomb elements
        Object[] srcArr = new Object[] { bomb };
        Object[] dstArr = new Object[1];
        System.arraycopy(srcArr, 0, dstArr, 0, 1);
        if (dstArr[0] != bomb) throw new AssertionError();
        // Class metadata methods with Bomb
        if (!Bomb.class.isInstance(bomb) || Bomb.class.cast(bomb) != bomb) throw new AssertionError();
        if (!"NoCallbackCanary$Bomb".equals(Bomb.class.getName()) || !"Bomb".equals(Bomb.class.getSimpleName()))
            throw new AssertionError();
        Bomb.class.desiredAssertionStatus();
        // Objects.requireNonNull / isNull / nonNull with Bomb
        if (Objects.requireNonNull(bomb) != bomb) throw new AssertionError();
        if (Objects.requireNonNull(bomb, "msg") != bomb) throw new AssertionError();
        if (Objects.isNull(bomb) || !Objects.nonNull(bomb)) throw new AssertionError();
        // Optional / OptionalInt / OptionalLong / OptionalDouble non-callback methods with Bomb
        Optional<Object> opt = Optional.of(bomb);
        if (!opt.isPresent() || opt.isEmpty() || opt.get() != bomb || opt.orElse(bomb) != bomb)
            throw new AssertionError();
        if (Optional.ofNullable(bomb).get() != bomb || Optional.empty().orElse(bomb) != bomb)
            throw new AssertionError();
        if (OptionalInt.of(7).getAsInt() != 7 || OptionalLong.of(8L).getAsLong() != 8L || OptionalDouble.of(1.0).getAsDouble() != 1.0)
            throw new AssertionError();
    }
}
"#,
    )
    .unwrap();
    let javac_bin = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&dir)
        .arg(&src)
        .output()
        .expect("javac required for NO_CALLBACK_EXTERNAL canary");
    assert!(
        javac_bin.status.success(),
        "javac failed: {}",
        String::from_utf8_lossy(&javac_bin.stderr)
    );
    let run = Command::new("java")
        .arg("-cp")
        .arg(&dir)
        .arg("NoCallbackCanary")
        .output()
        .expect("java required for NO_CALLBACK_EXTERNAL canary");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "NoCallbackCanary failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn bw1_exact_identifier_respects_game_member_gate() {
    let classes = compile(&[
        (
            "IdMod",
            "@Mixin(targets = \"net.minecraft.resources.Identifier\") public abstract class IdMod { @ModifyVariable(method = \"fromNamespaceAndPath\", at = @At(\"HEAD\"), argsOnly = true) private static String m(String p) { return \"mixed\"; } }",
        ),
        (
            "IdParse",
            "@Mixin(targets = \"net.minecraft.resources.Identifier\") public abstract class IdParse { @Inject(method = \"tryParse\", at = @At(\"HEAD\"), cancellable = true) private static void d(String p, CallbackInfoReturnable<Object> ci) { ci.cancel(); } }",
        ),
    ]);
    // Reviewer smallest input: Pending selection or @ModifyVariable on fromNamespaceAndPath.
    let mut pending = StdHost::new().with_game_version("26.3");
    pending.install_game_mixins(GameMixins::Pending);
    assert!(
        pending.exact_identifier(0, &["mod", "a"]).is_none(),
        "B-W1: exact_identifier answered under GameMixins::Pending"
    );
    let hooked = launch(&classes, &[("IdMod", &[ID])], &[], &[]);
    assert!(
        hooked.exact_identifier(0, &["mod", "a"]).is_none(),
        "B-W1: exact_identifier answered fromNamespaceAndPath under @ModifyVariable"
    );
    // Further input of the same kind: tryParse (index 4) works when unhooked, refused when hooked.
    let clean = launch(&classes, &[], &[], &[]);
    assert!(clean.exact_identifier(4, &["mod:a"]).is_some());
    let hooked2 = launch(&classes, &[("IdParse", &[ID])], &[], &[]);
    assert!(
        hooked2.exact_identifier(4, &["mod:a"]).is_none(),
        "B-W1: exact_identifier answered tryParse under @Inject"
    );
}

#[test]
fn bw2_no_waivers_for_writing_handlers_clinit_tail_or_static_initializers() {
    let classes = compile(&[
        (
            "InitWrite",
            "@Mixin(targets = \"net.minecraft.resources.Identifier\") public abstract class InitWrite { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void w(CallbackInfo ci) { demo.N.n++; } }",
        ),
        (
            "BlocksTail",
            "@Mixin(targets = \"net.minecraft.world.level.block.Blocks\") public abstract class BlocksTail { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void t(CallbackInfo ci) { demo.N.n++; } }",
        ),
        (
            "BlocksStaticInit",
            "@Mixin(targets = \"net.minecraft.world.level.block.Blocks\") public abstract class BlocksStaticInit { static { demo.N.n++; } }",
        ),
        (
            "IdOverwrite",
            "@Mixin(targets = \"net.minecraft.resources.Identifier\") public abstract class IdOverwrite { @Overwrite public static net.minecraft.resources.Identifier tryParse(String p) { return null; } }",
        ),
        (
            "SoundWrite",
            "@Mixin(targets = \"net.minecraft.sounds.SoundEvent\") public abstract class SoundWrite { @Inject(method = \"getRange\", at = @At(\"HEAD\")) private void s(float v, CallbackInfo ci) { demo.N.n++; } }",
        ),
    ]);
    let stone = member((BLOCKS, "STONE", "Lnet/minecraft/world/level/block/Block;"));
    let host_init = launch(&classes, &[("InitWrite", &[ID])], &[], &[]);
    assert!(
        !host_init.admits_game_member(&member(PATH)),
        "B-W2: writing @Inject on Identifier.<init> waived"
    );
    let host_tail = launch(&classes, &[("BlocksTail", &[BLOCKS])], &[], &[]);
    assert!(
        !host_tail.admits_game_member(&stone),
        "B-W2: @Inject(clinit, TAIL) on Blocks waived"
    );
    let host_clinit = launch(&classes, &[("BlocksStaticInit", &[BLOCKS])], &[], &[]);
    assert!(
        !host_clinit.admits_game_member(&stone),
        "B-W2: Role::StaticInitializer on Blocks waived"
    );
    // Further inputs: @Overwrite and writing @Inject on SoundEvent.getRange.
    let host_over = launch(&classes, &[("IdOverwrite", &[ID])], &[], &[]);
    assert!(
        !host_over.admits_game_member(&member(TRY_PARSE)),
        "B-W2: @Overwrite on Identifier.tryParse waived"
    );
    let host_sound = launch(&classes, &[("SoundWrite", &[SOUND])], &[], &[]);
    assert!(
        !host_sound.admits_game_member(&member(RANGE)),
        "B-W2: writing @Inject on SoundEvent.getRange waived"
    );
}

#[test]
fn bw3_truncated_or_callback_members_count_instead_of_admitting() {
    let classes = compile(&[(
        "Unrelated",
        "@Mixin(targets = \"net.minecraft.client.Minecraft\") public abstract class Unrelated {}",
    )]);
    let host = launch(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    );
    // Reviewer smallest inputs: fastutil callback, MANY=8 virtual cap, shallow() Items.STONE.
    for (label, m) in [
        (
            "Util.createIndexLookup (fastutil callback)",
            (
                "net/minecraft/util/Util",
                "createIndexLookup",
                "(Ljava/util/List;)Ljava/util/function/ToIntFunction;",
            ),
        ),
        (
            "StringRepresentable.getSerializedName (MANY=8 cap)",
            (
                "net/minecraft/util/StringRepresentable",
                "getSerializedName",
                "()Ljava/lang/String;",
            ),
        ),
        (
            "Items.STONE (shallow clinit)",
            (
                "net/minecraft/world/item/Items",
                "STONE",
                "Lnet/minecraft/world/item/Item;",
            ),
        ),
        // Further inputs of the same kind: Guava callback, ConcurrentMap callback, third-party StringEscapeUtils.
        (
            "Util.copyAndPut (Guava ImmutableMap callback)",
            (
                "net/minecraft/util/Util",
                "copyAndPut",
                "(Ljava/util/Map;Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;",
            ),
        ),
        ("ResourceKey.create (ConcurrentMap callback)", KEY),
        (
            "Identifier.withDefaultNamespace (Apache StringEscapeUtils on error path)",
            DEFAULT,
        ),
    ] {
        assert!(
            !host.admits_game_member(&member(m)),
            "B-W3: {label} was admitted despite truncation/callback"
        );
    }
}

#[test]
fn bw4_final_instance_field_consults_field_scan() {
    let classes = compile(&[(
        "Unrelated",
        "@Mixin(targets = \"net.minecraft.client.Minecraft\") public abstract class Unrelated {}",
    )]);
    // Reviewer smallest input: final instance field Identifier.path stored reflectively without a class tweaker.
    let path = format!("{ID}#path:{STRING}");
    let host = launch_stores(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
        &[path.as_str()],
    );
    assert!(
        !host.admits_game_member(&member(PATH)),
        "B-W4: final instance field Identifier.path ignored FieldScan without tweaker"
    );
    // Further input: final instance field SoundEvent.location stored reflectively without tweaker.
    let loc = format!("{SOUND}#location:Lnet/minecraft/resources/Identifier;");
    let host2 = launch_stores(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
        &[loc.as_str()],
    );
    assert!(
        !host2.admits_game_member(&member((
            SOUND,
            "location",
            "()Lnet/minecraft/resources/Identifier;",
        ))),
        "B-W4: final instance field SoundEvent.location ignored FieldScan without tweaker"
    );
}

#[test]
fn bw6_uncertain_mixin_and_identifier_pins_count() {
    let classes = compile(&[(
        "Benign",
        "@Mixin(targets = \"net.minecraft.sounds.SoundEvent\") public abstract class Benign {}",
    )]);
    let parsed: BTreeMap<&str, ClassFile> = classes
        .iter()
        .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
        .collect();
    // 1) Uncertain Mixin (`certain` returns false) on SoundEvent must count SoundEvent.getRange.
    let selected = BTreeMap::from([("demo/Benign".to_owned(), BTreeSet::from([SOUND.to_owned()]))]);
    let mut selection = Selection::build(&selected, Vec::new(), &|name| parsed.get(name));
    selection.store_fields(Some(FieldStores::default()));
    selection.judge_graph(
        &crate::runtime::GraphPins::default(),
        &crate::runtime::GraphEvidence {
            configs: &[],
            refmaps: &BTreeMap::new(),
            bytes: &|_| None,
            certain: &|_, _| false,
            names: None,
        },
    );
    let mut host = StdHost::new().with_game_version("26.3");
    host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
    assert!(
        !host.admits_game_member(&member(RANGE)),
        "B-W6: uncertain Mixin on SoundEvent was admitted"
    );
    // 2) C2ME MixinIdentifier and ModernFix MixinIdentifier in BUILD_PINS must not be waived by read_in_full.
    let hex32 = |s: &str| -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    };
    let c2me_pin = BUILD_PINS
        .iter()
        .find(|p| p.mixin.ends_with("c2me/opts/allocs/mixin/MixinIdentifier"))
        .unwrap();
    let mf_pin = BUILD_PINS
        .iter()
        .find(|p| p.mixin.ends_with("deduplicate_location/MixinIdentifier"))
        .unwrap();
    for (label, pin, checked) in [
        ("C2ME MixinIdentifier", c2me_pin, ID_TEXT),
        ("ModernFix MixinIdentifier", mf_pin, PATH),
    ] {
        let selected = BTreeMap::from([(pin.mixin.to_owned(), BTreeSet::from([ID.to_owned()]))]);
        let mut selection = Selection::build(&selected, Vec::new(), &|_| None);
        selection.store_fields(Some(FieldStores::default()));
        let mut lc = crate::runtime::hotspot_api::blocks::selected::LaunchClasses::default();
        lc.mixins.insert(
            pin.mixin.to_owned(),
            (
                hex32(pin.sha256),
                crate::runtime::hotspot_api::blocks::selected::MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: pin.declared.iter().map(|s| (*s).to_owned()).collect(),
                    soft: Vec::new(),
                },
            ),
        );
        for &(helper, sha) in pin.used {
            lc.helpers.insert(helper.to_owned(), hex32(sha));
        }
        selection.launch_classes = Some(lc);
        let mut host = StdHost::new().with_game_version("26.3");
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        assert!(
            !host.admits_game_member(&member(checked)),
            "B-W6: {label} was waived by read_in_full / BUILD_PINS"
        );
    }
}

#[test]
fn bw7_version_mismatch_counts_every_member() {
    let classes = compile(&[(
        "Unrelated",
        "@Mixin(targets = \"net.minecraft.client.Minecraft\") public abstract class Unrelated {}",
    )]);
    // Reviewer smallest input: mismatched game_version ("26.4", "26.2").
    for wrong_version in ["26.4", "26.2"] {
        let host = launch(
            &classes,
            &[("Unrelated", &["net/minecraft/client/Minecraft"])],
            &[],
            &[],
        )
        .with_game_version(wrong_version);
        assert!(
            !host.admits_game_member(&member(RANGE)),
            "B-W7: game_version={wrong_version} admitted 26.3 table member"
        );
    }
    // Further input of the same kind: mismatched declared game_jar_sha256 vs matching jar digest.
    let bad_jar = launch(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    )
    .with_game_jar_sha256("0000000000000000000000000000000000000000000000000000000000000000");
    assert!(
        !bad_jar.admits_game_member(&member(RANGE)),
        "B-W7: mismatched game_jar_sha256 admitted 26.3 table member"
    );
    let good_jar = launch(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    )
    .with_game_jar_sha256(runs().server_jar);
    assert!(good_jar.admits_game_member(&member(RANGE)));
}

#[test]
fn b5_jar_digest_binding_requires_matching_side_and_rejects_absent_and_cross_side() {
    let classes = compile(&[(
        "Unrelated",
        "@Mixin(targets = \"net.minecraft.client.Minecraft\") public abstract class Unrelated {}",
    )]);
    let base_selection = || {
        let mut selection = Selection::default();
        selection.store_fields(Some(FieldStores::default()));
        Arc::new(selection)
    };
    let wrong = "0000000000000000000000000000000000000000000000000000000000000000";
    let server_jar = runs().server_jar;
    let client_jar = runs().client_jar;
    assert_ne!(server_jar, client_jar);

    let make = |side: &str, jar: Option<&str>| {
        let mut host = StdHost::new()
            .with_environment_type(side)
            .with_game_version("26.3");
        if let Some(j) = jar {
            host = host.with_game_jar_sha256(j);
        }
        host.install_game_mixins(GameMixins::Selected(base_selection()));
        host
    };
    let range = member(RANGE);
    let inherited_range = member(("demo/Sub", "getRange", "(F)F"));

    // Match, mismatch, absent (None), and cross-side on BOTH SERVER and CLIENT.
    let cases = [
        ("SERVER match", "SERVER", Some(server_jar), true),
        ("SERVER absent", "SERVER", None, false),
        ("SERVER mismatch", "SERVER", Some(wrong), false),
        (
            "SERVER with client jar (cross-side)",
            "SERVER",
            Some(client_jar),
            false,
        ),
        ("CLIENT match", "CLIENT", Some(client_jar), true),
        ("CLIENT absent (client-without)", "CLIENT", None, false),
        ("CLIENT mismatch", "CLIENT", Some(wrong), false),
        (
            "CLIENT with server jar (cross-side)",
            "CLIENT",
            Some(server_jar),
            false,
        ),
        ("Unknown side with server jar", "", Some(server_jar), false),
    ];
    for (label, side, jar, expected) in cases {
        let host = make(side, jar);
        assert_eq!(
            host.admits_game_member(&range),
            expected,
            "B5 admits_game_member failed for {label}"
        );
        assert_eq!(
            host.admits_inherited_member(&[SOUND.to_owned()], &inherited_range),
            expected,
            "B5 admits_inherited_member failed for {label}"
        );
        let _ = &classes;
    }
}

#[test]
fn bw8_version_query_inherited_member_mojang_text_and_client_item_maker() {
    let classes = compile(&[
        (
            "CodecHook",
            "@Mixin(targets = \"com.mojang.serialization.Codec\") public abstract class CodecHook {}",
        ),
        (
            "ItemsHook",
            "@Mixin(targets = \"net.minecraft.world.item.Items\") public abstract class ItemsHook { @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true) private static void c(CallbackInfo ci) { ci.cancel(); } }",
        ),
        (
            "MojangMath",
            "@Mixin(targets = \"com.mojang.math.Transformation\") public abstract class MojangMath { @Inject(method = \"toString\", at = @At(\"HEAD\"), cancellable = true) private void t(CallbackInfoReturnable<String> ci) { ci.setReturnValue(\"x\"); } @Inject(method = \"hashCode\", at = @At(\"HEAD\"), cancellable = true) private void h(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(7); } }",
        ),
    ]);
    // 1) exact_version_query routes through admits_game_member (B7) and also consults FieldScan.
    let current = crate::runtime::host_neoforge_loader::world_version("26.3");
    let mut clean_ver = launch(&classes, &[], &[], &[]);
    clean_ver.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(!clean_ver.exact_version_query(None));
    assert!(!clean_ver.exact_version_query(Some(&current)));

    let mut host = launch_stores(
        &classes,
        &[],
        &[],
        &["net/minecraft/SharedConstants#CURRENT_VERSION:Lnet/minecraft/WorldVersion;"],
        &[],
    );
    host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(
        !host.exact_version_query(Some(&current)),
        "B-W8(1): exact_version_query ignored stored SharedConstants.CURRENT_VERSION"
    );
    let mut host_builtin = launch_stores(
        &classes,
        &[],
        &[],
        &[],
        &["net/minecraft/DetectedVersion#BUILT_IN:Lnet/minecraft/WorldVersion;"],
    );
    host_builtin.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(
        !host_builtin.exact_version_query(None),
        "B-W8(1b): exact_version_query(None) ignored stored DetectedVersion.BUILT_IN"
    );
    // 2) admits_inherited_member must fail closed on blocked com/mojang/serialization/Codec library parent.
    let lib_host = launch(
        &classes,
        &[("CodecHook", &["com/mojang/serialization/Codec"])],
        &[],
        &[],
    );
    assert!(
        !lib_host.admits_inherited_member(
            &["com/mojang/serialization/Codec".to_owned()],
            &member((
                "demo/SubCodec",
                "fieldOf",
                "(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec;"
            )),
        ),
        "B-W8(2): admits_inherited_member ignored blocked library parent"
    );
    // Further input for B-W8(2): sibling game parent with a `u` (left-out) row must fail closed.
    assert!(
        !clean_ver.admits_inherited_member(
            &[
                "net/minecraft/resources/Identifier".to_owned(),
                "net/minecraft/world/item/Item".to_owned(),
            ],
            &member(("demo/SubItem", "toString", TEXT)),
        ),
        "B-W8(2b): admits_inherited_member ignored sibling game parent with `u` row"
    );
    // 3) classes_with_text + admits_game_call must cover com/mojang/* game classes (toString and hashCode).
    let math_host = launch(
        &classes,
        &[("MojangMath", &["com/mojang/math/Transformation"])],
        &[],
        &[],
    );
    let handle = Value::Host(crate::runtime::HostRef::new(
        crate::runtime::HostKind::JarObject,
        "com/mojang/math/Transformation#1",
    ));
    assert!(
        !math_host.admits_game_call(
            &member(("java/lang/Object", "toString", TEXT)),
            Some(&handle),
        ),
        "B-W8(3): admits_game_call skipped com/mojang/math/Transformation for Object.toString"
    );
    assert!(
        !math_host.admits_game_call(
            &member(("java/lang/Object", "hashCode", "()I")),
            Some(&handle),
        ),
        "B-W8(3b): admits_game_call skipped com/mojang/math/Transformation for Object.hashCode"
    );
    // 4) admits_maker must cover client/item/ handles.
    let item_host = launch(
        &classes,
        &[("ItemsHook", &["net/minecraft/world/item/Items"])],
        &[],
        &[],
    );
    let client_item = crate::runtime::game_object::value("client/item/minecraft:stone").unwrap();
    assert!(
        !item_host.admits_game_call(&member((SOUND, "getRange", "(F)F")), Some(&client_item)),
        "B-W8(4): admits_maker skipped client/item/ handles"
    );
}

#[test]
fn b1_absent_gate_state_counts_game_members_inherited_calls_and_bootstrap_injectors() {
    // Smallest input: a fresh StdHost (GameMixins::Absent, no version/jar) must count every
    // game member, inherited game member, Object.toString on a game handle, and exact_identifier.
    let host = StdHost::new();
    assert!(
        !host.admits_game_member(&member(RANGE)),
        "B1: GameMixins::Absent admitted SoundEvent.getRange"
    );
    assert!(
        !host.admits_game_member(&member(TRY_PARSE)),
        "B1: GameMixins::Absent admitted Identifier.tryParse"
    );
    assert!(
        !host.admits_inherited_member(
            &[SOUND.to_owned()],
            &member(("demo/Sub", "getRange", "(F)F"))
        ),
        "B1: GameMixins::Absent admitted inherited game member"
    );
    let id_handle = Value::Host(crate::runtime::HostRef::new(
        crate::runtime::HostKind::JarObject,
        "net/minecraft/resources/Identifier#1",
    ));
    assert!(
        !host.admits_game_call(
            &member(("java/lang/Object", "toString", TEXT)),
            Some(&id_handle),
        ),
        "B1: GameMixins::Absent admitted Object.toString on game handle"
    );
    assert!(
        host.exact_identifier(4, &["mod:a"]).is_none(),
        "B1: GameMixins::Absent admitted exact_identifier"
    );
    // Further input of the same class: a bootstrap TAIL injector on DataComponents.<clinit>
    // calling Identifier.fromNamespaceAndPath("m", "a") before Mixin selection must count.
    let dir = std::env::temp_dir().join(format!("decaf-b1-bootstrap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let src_dir = dir.join("src");
    let cls_dir = dir.join("classes");
    std::fs::create_dir_all(&cls_dir).unwrap();
    let sources = [
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value(); }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Inject { String[] method(); At[] at(); boolean cancellable() default false; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo {}",
        ),
        (
            "net/minecraft/core/component/DataComponents.java",
            "package net.minecraft.core.component; public final class DataComponents {}",
        ),
        (
            "net/minecraft/resources/Identifier.java",
            "package net.minecraft.resources; public final class Identifier { public static Identifier fromNamespaceAndPath(String ns, String p) { return null; } }",
        ),
        (
            "demo/DataComponentsMixin.java",
            "package demo; import net.minecraft.core.component.DataComponents; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.*; @Mixin(DataComponents.class) public abstract class DataComponentsMixin { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void init(CallbackInfo ci) { net.minecraft.resources.Identifier.fromNamespaceAndPath(\"m\", \"a\"); } }",
        ),
    ];
    let mut paths = Vec::new();
    for (rel, body) in &sources {
        let p = src_dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        paths.push(p);
    }
    let javac_bin = std::env::var_os("JAVA_HOME")
        .map(|h| std::path::PathBuf::from(h).join("bin/javac"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "javac".into());
    let status = Command::new(javac_bin)
        .args(["--release", "17", "-d"])
        .arg(&cls_dir)
        .args(&paths)
        .status()
        .expect("javac required for B1 test");
    assert!(status.success(), "javac failed for B1 bootstrap fixture");
    let mixin_bytes = std::fs::read(cls_dir.join("demo/DataComponentsMixin.class")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let entries: Vec<(&str, &[u8])> = vec![
        (
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"b1mod","version":"1.0.0","mixins":["b1mod.mixins.json"]}"#,
        ),
        (
            "b1mod.mixins.json",
            br#"{"required":true,"package":"demo","mixins":["DataComponentsMixin"]}"#,
        ),
        ("demo/DataComponentsMixin.class", &mixin_bytes),
    ];
    let mut zip_buf = std::io::Cursor::new(Vec::new());
    {
        use std::io::Write as _;
        let mut writer = zip::ZipWriter::new(&mut zip_buf);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, bytes) in &entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }
    let jar = crate::runtime::NativeJar::from_bytes(zip_buf.get_ref()).unwrap();
    assert!(
        !jar.mixin_plans_in_apply_order().is_empty(),
        "B1 test fixture must produce a bootstrap TAIL plan"
    );
    let mut boot_host = StdHost::with_counted_history().with_environment_type("SERVER");
    let mut units = [crate::runtime::BootstrapUnit {
        runner: &jar,
        host: &mut boot_host,
        sources: vec![&jar],
    }];
    let failures =
        crate::runtime::run_selected_bootstrap_injectors(&mut units, &crate::runtime::ExecutionBudget::UNBOUNDED);
    assert!(
        failures.is_empty(),
        "unexpected bootstrap failures: {failures:?}"
    );
    assert!(
        boot_host
            .unknown_host_calls()
            .iter()
            .any(|(k, _)| k.contains("Identifier#fromNamespaceAndPath")),
        "B1: bootstrap injector answered Identifier.fromNamespaceAndPath uncounted under GameMixins::Absent: {:?}",
        boot_host.unknown_host_calls()
    );
}

#[test]
fn b7_exact_version_query_routes_through_single_gate_and_rejects_uncertain_and_clinit() {
    const SHARED: &str = "net/minecraft/SharedConstants";
    const GSON_HELPER: &str = "net/minecraft/util/GsonHelper";
    let classes = compile(&[
        (
            "UncertainVer",
            "@Mixin(targets = \"net.minecraft.SharedConstants\") public abstract class UncertainVer {}",
        ),
        (
            "ClinitVer",
            "@Mixin(targets = \"net.minecraft.SharedConstants\") public abstract class ClinitVer { static { demo.N.n++; } }",
        ),
        (
            "GsonHelperHook",
            "@Mixin(targets = \"net.minecraft.util.GsonHelper\") public abstract class GsonHelperHook {}",
        ),
    ]);
    let current = crate::runtime::host_neoforge_loader::world_version("26.3");

    // Clean launch: no residual exemption outside admits_game_member.
    let mut clean = launch(&classes, &[], &[], &[]);
    clean.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(
        !clean.exact_version_query(None),
        "B7: exact_version_query(None) answered without admits_game_member approval"
    );
    assert!(
        !clean.exact_version_query(Some(&current)),
        "B7: exact_version_query(Some) answered without admits_game_member approval"
    );

    // Reviewer smallest input 1: uncertain Mixin on SharedConstants must be rejected by
    // game_method_exact_beside even if proven() returns true, and by exact_version_query.
    let parsed: BTreeMap<&str, ClassFile> = classes
        .iter()
        .map(|(n, b)| (n.as_str(), ClassFile::parse(b).unwrap()))
        .collect();
    let selected = BTreeMap::from([(
        "demo/UncertainVer".to_owned(),
        BTreeSet::from([SHARED.to_owned()]),
    )]);
    let mut sel = Selection::build(&selected, Vec::new(), &|n| parsed.get(n));
    sel.store_fields(Some(FieldStores::default()));
    sel.mark_uncertain(&|_, _| false);
    let mut uncertain_host = StdHost::new()
        .with_environment_type("SERVER")
        .with_game_version("26.3")
        .with_game_jar_sha256(runs().server_jar);
    uncertain_host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    uncertain_host.install_game_mixins(GameMixins::Selected(Arc::new(sel)));
    assert!(
        !uncertain_host.game_method_exact_beside(SHARED, "getProtocolVersion", "()I", &|_| true),
        "B7: game_method_exact_beside admitted uncertain Mixin on SharedConstants"
    );
    assert!(!uncertain_host.exact_version_query(None));
    assert!(!uncertain_host.exact_version_query(Some(&current)));

    // Reviewer smallest input 2: Role::StaticInitializer on SharedConstants.
    let mut clinit_host = launch(&classes, &[("ClinitVer", &[SHARED])], &[], &[]);
    clinit_host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(!clinit_host.game_method_exact_beside(SHARED, "<clinit>", "()V", &|_| false));
    assert!(!clinit_host.exact_version_query(None));
    assert!(!clinit_host.exact_version_query(Some(&current)));

    // Further input of the same class: Mixin on GsonHelper (called by DetectedVersion.tryDetectVersion).
    let mut gson_host = launch(&classes, &[("GsonHelperHook", &[GSON_HELPER])], &[], &[]);
    gson_host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    assert!(!gson_host.exact_version_query(None));
    assert!(!gson_host.exact_version_query(Some(&current)));
}

#[test]
fn b2_intrusive_holder_table_backed_and_prelaunch_and_exception_order() {
    const BET: &str = "net/minecraft/world/level/block/entity/BlockEntityType";
    const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";
    const GAME_EVENT: &str = "net/minecraft/world/level/gameevent/GameEvent";
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    let classes = compile(&[
        (
            "BetInit",
            "@Mixin(targets = \"net.minecraft.world.level.block.entity.BlockEntityType\") public abstract class BetInit { @Inject(method = \"<init>\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) { demo.N.n++; } }",
        ),
        (
            "ItemInit",
            "@Mixin(targets = \"net.minecraft.world.item.Item\") public abstract class ItemInit { @Inject(method = \"<init>\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) { demo.N.n++; } }",
        ),
    ]);
    let bet_ctor = member((
        BET,
        "<init>",
        "(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V",
    ));
    let block_item_ctor = member((
        BLOCK_ITEM,
        "<init>",
        "(Lnet/minecraft/world/level/block/Block;Lnet/minecraft/world/item/Item$Properties;)V",
    ));
    let game_event_ctor = member((GAME_EVENT, "<init>", "(I)V"));
    let block_ctor = member((
        BLOCK,
        "<init>",
        "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V",
    ));

    let clean = launch(&classes, &[], &[], &[]);
    // Proven direct intrusive-holder constructor (BlockEntityType) and subclass (BlockItem).
    assert!(
        clean.proves_post_freeze_intrusive_throw(&bet_ctor),
        "B2: BlockEntityType.<init> should be proven intrusive-first in 26.3 table"
    );
    assert!(
        clean.proves_post_freeze_intrusive_throw(&block_item_ctor),
        "B2: BlockItem.<init> (Item subclass) should be proven intrusive-first in 26.3 table"
    );
    // Reviewer smallest input 1: GameEvent is a plain record(int) in 26.3 with NO intrusive holder.
    assert!(
        !clean.proves_post_freeze_intrusive_throw(&game_event_ctor),
        "B2: GameEvent.<init>(I)V must NOT throw IllegalStateException (no intrusive holder in 26.3)"
    );
    // Reviewer smallest input 2: Block.<init> calls BlockBehaviour.<init>(props) first (NPE on null before createIntrusiveHolder).
    assert!(
        !clean.proves_post_freeze_intrusive_throw(&block_ctor),
        "B2: Block.<init> must COUNT (not throw guessed IllegalStateException) because NPE comes first on null"
    );
    // Reviewer smallest input 3: during preLaunch (before_bootstrap() == true), registries are NOT frozen yet.
    let mut prelaunch = launch(&classes, &[], &[], &[]);
    prelaunch.set_resource_key_pre_launch(true);
    assert!(
        !prelaunch.proves_post_freeze_intrusive_throw(&bet_ctor),
        "B2: must NOT throw Registry is already frozen during preLaunch"
    );
    // Further input of the same class: Mixin on BlockEntityType.<init> or superclass Item.<init> counts instead of throwing.
    let bet_hooked = launch(&classes, &[("BetInit", &[BET])], &[], &[]);
    assert!(!bet_hooked.proves_post_freeze_intrusive_throw(&bet_ctor));
    let item_hooked = launch(&classes, &[("ItemInit", &[ITEM])], &[], &[]);
    assert!(
        !item_hooked.proves_post_freeze_intrusive_throw(&block_item_ctor),
        "B2: Mixin on superclass Item.<init> must prevent guessed post-freeze throw on BlockItem.<init>"
    );
    // Absent / Pending gate state must not throw a guessed exception.
    assert!(!StdHost::new().proves_post_freeze_intrusive_throw(&bet_ctor));
}
