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
const ID: &str = "net/minecraft/resources/Identifier";
const STRING: &str = "Ljava/lang/String;";
const TEXT: &str = "()Ljava/lang/String;";
const FACTORY: &str = "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;";
const RANGE: (&str, &str, &str) = (SOUND, "getRange", "(F)F");
const PATH: (&str, &str, &str) = (ID, "getPath", TEXT);
const ID_TEXT: (&str, &str, &str) = (ID, "toString", TEXT);
const DEFAULT: (&str, &str, &str) = (ID, "withDefaultNamespace", FACTORY);
const TRY_PARSE: (&str, &str, &str) = (ID, "tryParse", FACTORY);
const VALID: (&str, &str, &str) = (ID, "isValidPath", "(Ljava/lang/String;)Z");
const KEY: (&str, &str, &str) = (
    RESOURCE_KEY,
    "create",
    "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
);

const STYLE: &str = "net/minecraft/network/chat/Style";
const INT_TAG: &str = "net/minecraft/nbt/IntTag";
const PACK_TYPE: &str = "net/minecraft/server/packs/PackType";
const STYLE_BOLD: (&str, &str, &str) = (STYLE, "isBold", "()Z");
const STYLE_ITALIC: (&str, &str, &str) = (STYLE, "isItalic", "()Z");
const INT_VALUE: (&str, &str, &str) = (INT_TAG, "intValue", "()I");
const INT_VALUE_OF: (&str, &str, &str) = (INT_TAG, "valueOf", "(I)Lnet/minecraft/nbt/IntTag;");
const PACK_DIR: (&str, &str, &str) = (PACK_TYPE, "getDirectory", TEXT);
const PACK_SERVER: (&str, &str, &str) = (
    PACK_TYPE,
    "SERVER_DATA",
    "Lnet/minecraft/server/packs/PackType;",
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
        (
            "net/minecraft/network/chat/Style.java".to_owned(),
            "package net.minecraft.network.chat; public final class Style { public Boolean bold; public Boolean italic; }".to_owned(),
        ),
        (
            "net/minecraft/nbt/IntTag.java".to_owned(),
            "package net.minecraft.nbt; public final class IntTag { public int value; public static IntTag valueOf(int i) { return null; } }".to_owned(),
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
        // B1: cancellable @Inject on sealed virtual method Style.isBold.
        (
            "Bold",
            STYLE,
            on(
                "Bold",
                STYLE,
                "abstract class",
                &format!(
                    "@Inject(method = \"isBold\", {HEAD}, cancellable = true) private void r(CallbackInfoReturnable<Boolean> ci) {{ ci.setReturnValue(true); }}"
                ),
            ),
            &[STYLE_BOLD],
            &[STYLE_ITALIC, INT_VALUE],
        ),
        // B2: static factory ModifyVariable on IntTag.valueOf.
        (
            "TagFact",
            INT_TAG,
            on(
                "TagFact",
                INT_TAG,
                "abstract class",
                &format!(
                    "@ModifyVariable(method = \"valueOf\", {HEAD}, argsOnly = true) private static int p(int i) {{ return 7; }}"
                ),
            ),
            &[INT_VALUE_OF],
            &[STYLE_BOLD, PACK_DIR],
        ),
        // B2: @Shadow @Final @Mutable written in <init> counts its field getter and not sibling fields.
        (
            "StyleInit",
            STYLE,
            on(
                "StyleInit",
                STYLE,
                "abstract class",
                "@Shadow @Final @Mutable private Boolean bold; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void c(CallbackInfo ci) { this.bold = Boolean.TRUE; }",
            ),
            &[STYLE_BOLD],
            &[INT_VALUE],
        ),
        // B3: an accessor/invoker merges a method of its own name.
        (
            "InvName",
            STYLE,
            on(
                "InvName",
                STYLE,
                "interface",
                "@Invoker(\"isEmpty\") boolean isBold();",
            ),
            &[STYLE_BOLD],
            &[STYLE_ITALIC],
        ),
        // B4: the field a shadow names by an alias.
        (
            "Alias",
            STYLE,
            on(
                "Alias",
                STYLE,
                "abstract class",
                &format!(
                    "@Shadow(aliases = \"bold\") @Final @Mutable private Boolean held; @Inject(method = \"isItalic\", {HEAD}) private void n(CallbackInfo ci) {{ this.held = Boolean.TRUE; }}"
                ),
            ),
            &[STYLE_BOLD, STYLE_ITALIC],
            &[INT_VALUE],
        ),
        // B8: the mod sees each call (writing @Inject counts; pure reading @Inject stays admitted).
        (
            "Count",
            STYLE,
            on(
                "Count",
                STYLE,
                "abstract class",
                &format!(
                    "@Inject(method = \"isBold\", {HEAD}) private void s(CallbackInfo ci) {{ N.n++; }}"
                ),
            ),
            &[STYLE_BOLD],
            &[STYLE_ITALIC],
        ),
        (
            "Reads",
            STYLE,
            on(
                "Reads",
                STYLE,
                "abstract class",
                &format!(
                    "@Inject(method = \"isBold\", {HEAD}) private void s(CallbackInfo ci) {{ int n = N.n; }}"
                ),
            ),
            &[],
            &[STYLE_BOLD],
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
        "@Mixin(targets = \"net.minecraft.world.item.CreativeModeTabs\") public abstract class Tabs { @Inject(method = \"bootstrap\", at = @At(\"RETURN\")) private static void o(CallbackInfo ci) { new net.minecraft.network.chat.Style().bold = Boolean.TRUE; } }",
    )]);
    let bold = format!("{STYLE}#bold:Ljava/lang/Boolean;");
    let tabs: &[(&str, &[&str])] = &[("Tabs", &["net/minecraft/world/item/CreativeModeTabs"])];
    // As the launch fills it: from the class files.
    let mut scan = FieldScan::new(std::slice::from_ref(&bold));
    for (name, bytes) in &classes {
        scan.add(name, bytes);
    }
    let stored = scan.finish().unwrap();
    assert_eq!(stored.direct, BTreeSet::from([bold.clone()]));
    assert!(stored.reflective.is_empty());
    for (opened, stored, kept) in [
        (&[bold.as_str()][..], &[bold.as_str()][..], false),
        (&[bold.as_str()], &[], true),
        // Without a tweaker, direct bytecode putfield on a final field is refused by the JVM.
        (&[], &[bold.as_str()], true),
    ] {
        let host = launch(&classes, tabs, opened, stored);
        assert_eq!(
            host.admits_game_member(&member(STYLE_BOLD)),
            kept,
            "{opened:?} STYLE_BOLD"
        );
        assert!(host.admits_game_member(&member(STYLE_ITALIC)));
    }
    // A field that never was final needs no tweaker (even via direct bytecode putfield).
    let neighbors = "net/minecraft/world/level/block/state/StateHolder#neighbors:[[Ljava/lang/Object;";
    let host = launch(&classes, tabs, &[], &[neighbors]);
    assert!(!host.admits_game_member(&member((
        "net/minecraft/world/level/block/state/StateHolder",
        "neighbors",
        "[[Ljava/lang/Object;",
    ))));
    assert!(host.admits_game_member(&member(STYLE_BOLD)));
}

/// B5: with a refmap or a parent config (N5), `text` may be the name of any method.
#[test]
fn a_mixin_whose_config_has_a_refmap_counts_whatever_its_selectors_spell() {
    let classes = compile(&[
        (
            "Mapped",
            "@Mixin(targets = \"net.minecraft.network.chat.Style\") public abstract class Mapped { @Inject(method = \"text\", at = @At(\"HEAD\"), cancellable = true) private void s(CallbackInfo ci) { ci.cancel(); } }",
        ),
        (
            "Empty",
            "@Mixin(targets = \"net.minecraft.network.chat.Style\") public abstract class Empty { }",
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
        let selected = BTreeMap::from([(mixin.to_owned(), BTreeSet::from([STYLE.to_owned()]))]);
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
        let mut host = StdHost::new()
            .with_environment_type("SERVER")
            .with_game_version("26.3")
            .with_game_jar_sha256(runs().server_jar);
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        let json = String::from_utf8_lossy(json);
        let admitted = host.admits_game_member(&member(STYLE_BOLD));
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
    assert!(asked > 2_500, "{asked}");
    // On a class of its own, the Mixin touches no member of the table; an unknown one still counts.
    let host = launch(
        &BTreeMap::new(),
        &[("Unread", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    );
    assert!(host.admits_game_member(&member(STYLE_BOLD)));
    for m in [
        (STYLE, "isNothing", "()Z"),
        (STYLE, "isBold", "()I"),
        ("net/minecraft/resources/Nothing", "getPath", TEXT),
    ] {
        assert!(!host.admits_game_member(&member(m)), "{m:?}");
    }
}

/// The gate says yes where there is no Mixin to ask about, and no while that is not known.
/// An unrelated Mixin on `MappedRegistry` does not block unrelated proven classes.
#[test]
fn a_text_and_a_field_ask_only_what_makes_them() {
    let source = "@Mixin(targets = \"net.minecraft.core.MappedRegistry\") public abstract class Init { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void i(CallbackInfo ci) { demo.N.n = 1; System.gc(); } @Inject(method = \"toString\", at = @At(\"HEAD\"), cancellable = true) private void t(CallbackInfoReturnable<String> ci) { ci.setReturnValue(\"\"); } }";
    let classes = compile(&[("Init", source)]);
    let host = launch(&classes, &[("Init", &[MAPPED_REGISTRY])], &[], &[]);
    let asked = |owner: &str, name: &str, descriptor: &str| {
        host.admits_game_member(&member((owner, name, descriptor)))
    };
    assert!(!asked(MAPPED_REGISTRY, "toString", TEXT));
    assert!(asked(PACK_TYPE, "toString", TEXT));
    assert!(asked(STYLE, "isBold", "()Z"));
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

/// B3(c): read the ACTUAL `external` allow-list emitted into `game_member_runs_26_3.tsv`,
/// cross-check it 1-to-1 against `NO_CALLBACK_EXTERNAL` in `tools/generate_game_member_runs.py`,
/// forbid environment/callback methods, and test EVERY SINGLE entry on a real JDK 25 JVM under
/// two distinct environments (US locale + `-da` vs Turkish `tr-TR` locale + `-ea` + system props)
/// with a `Bomb` canary whose `equals`/`hashCode`/`toString`/`compareTo` all throw.
#[test]
fn no_callback_external_allowlist_cannot_call_back() {
    let table_list: BTreeSet<String> = external_allowlist()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert!(
        table_list.len() > 200,
        "expected full explicit external allow-list in table, got {}",
        table_list.len()
    );

    // Cross-check against the actual Python generator source (no stale copy!).
    let gen_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/generate_game_member_runs.py");
    if gen_path.exists() {
        let src = std::fs::read_to_string(&gen_path).unwrap();
        let start = src
            .find("NO_CALLBACK_EXTERNAL: dict[tuple[str, str, str], str] = {")
            .expect("NO_CALLBACK_EXTERNAL dict missing from generator");
        let end = src[start..]
            .find("\n}")
            .expect("NO_CALLBACK_EXTERNAL closing brace missing");
        let block = &src[start..start + end];
        let mut py_list = BTreeSet::new();
        for line in block.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("(\"")
                && let Some((tuple_part, proof_part)) = rest.split_once("\"):")
            {
                let parts: Vec<&str> = tuple_part.split("\", \"").collect();
                assert_eq!(parts.len(), 3, "malformed entry: {trimmed}");
                assert!(
                    proof_part.trim().len() > 10,
                    "missing one-line proof for {trimmed}"
                );
                py_list.insert(format!("{}#{}{}", parts[0], parts[1], parts[2]));
            }
        }
        assert_eq!(
            table_list, py_list,
            "table external allow-list drifted from tools/generate_game_member_runs.py"
        );
    }

    // Forbidden environment-dependent or callback-capable methods must NEVER appear.
    for forbidden in [
        "java/lang/Math#random()D",
        "java/lang/StrictMath#random()D",
        "java/lang/Class#desiredAssertionStatus()Z",
        "java/lang/String#getBytes()[B",
        "java/lang/String#getBytes(Ljava/lang/String;)[B",
        "java/lang/String#getBytes(Ljava/nio/charset/Charset;)[B",
        "java/lang/String#toLowerCase()Ljava/lang/String;",
        "java/lang/String#toUpperCase()Ljava/lang/String;",
        "java/lang/String#intern()Ljava/lang/String;",
        "java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;",
        "java/lang/StringBuilder#append(Ljava/lang/Object;)Ljava/lang/StringBuilder;",
        "java/lang/StringBuffer#append(Ljava/lang/Object;)Ljava/lang/StringBuffer;",
        "java/lang/Integer#getInteger(Ljava/lang/String;)Ljava/lang/Integer;",
        "java/lang/Integer#getInteger(Ljava/lang/String;I)Ljava/lang/Integer;",
        "java/lang/Long#getLong(Ljava/lang/String;)Ljava/lang/Long;",
        "java/lang/Boolean#getBoolean(Ljava/lang/String;)Z",
        "java/lang/System#currentTimeMillis()J",
        "java/lang/System#nanoTime()J",
        "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;",
        "java/util/Locale#getDefault()Ljava/util/Locale;",
        "java/nio/charset/Charset#defaultCharset()Ljava/nio/charset/Charset;",
    ] {
        assert!(
            !table_list.contains(forbidden),
            "B3(c): forbidden method admitted in NO_CALLBACK_EXTERNAL: {forbidden}"
        );
    }

    let dir = std::env::temp_dir().join(format!("decaf-no-callback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let list_file = dir.join("external.txt");
    let list_text: String = table_list.iter().map(|s| format!("{s}\n")).collect();
    std::fs::write(&list_file, &list_text).unwrap();
    let src = dir.join("NoCallbackCanary.java");
    std::fs::write(
        &src,
        r#"import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;
public final class NoCallbackCanary {
    static final class Bomb implements Comparable<Object> {
        @Override public boolean equals(Object o) { throw new AssertionError("callback: equals"); }
        @Override public int hashCode() { throw new AssertionError("callback: hashCode"); }
        @Override public String toString() { throw new AssertionError("callback: toString"); }
        @Override public int compareTo(Object o) { throw new AssertionError("callback: compareTo"); }
    }
    enum Sample { A, B }
    record Rec(int x) {}

    private static Class<?>[] parseParams(String desc) throws Exception {
        List<Class<?>> out = new ArrayList<>();
        int i = 1;
        while (desc.charAt(i) != ')') {
            int start = i;
            while (desc.charAt(i) == '[') i++;
            char c = desc.charAt(i++);
            if (c == 'L') {
                int semi = desc.indexOf(';', i);
                String name = desc.substring(start, semi + 1);
                out.add(start == i - 1
                        ? Class.forName(desc.substring(i, semi).replace('/', '.'))
                        : Class.forName(name.replace('/', '.')));
                i = semi + 1;
            } else if (start < i - 1) {
                out.add(Class.forName(desc.substring(start, i)));
            } else {
                out.add(switch (c) {
                    case 'Z' -> boolean.class;
                    case 'B' -> byte.class;
                    case 'C' -> char.class;
                    case 'S' -> short.class;
                    case 'I' -> int.class;
                    case 'J' -> long.class;
                    case 'F' -> float.class;
                    case 'D' -> double.class;
                    default -> throw new AssertionError("bad desc: " + desc);
                });
            }
        }
        return out.toArray(Class<?>[]::new);
    }

    private static Object sampleArg(Class<?> t, Bomb bomb) {
        if (t == boolean.class || t == Boolean.class) return Boolean.TRUE;
        if (t == byte.class || t == Byte.class) return (byte) 7;
        if (t == char.class || t == Character.class) return 'I';
        if (t == short.class || t == Short.class) return (short) 7;
        if (t == int.class || t == Integer.class) return 1;
        if (t == long.class || t == Long.class) return 7L;
        if (t == float.class || t == Float.class) return 1.5f;
        if (t == double.class || t == Double.class) return 1.5d;
        if (t == String.class) return "1";
        if (t == Locale.class) return Locale.ROOT;
        if (t == Throwable.class) return new RuntimeException("cause");
        if (t == Object.class) return bomb;
        throw new AssertionError("unhandled arg type in NO_CALLBACK_EXTERNAL: " + t);
    }

    private static Object sampleReceiver(Class<?> owner, Bomb bomb) {
        if (owner == Object.class) return bomb;
        if (owner == Enum.class) return Sample.A;
        if (owner == Class.class) return Bomb.class;
        if (owner == String.class) return "I_abc";
        if (owner == StringBuilder.class) return new StringBuilder("abc");
        if (owner == StringBuffer.class) return new StringBuffer("abc");
        if (owner == Boolean.class) return Boolean.TRUE;
        if (owner == Byte.class) return (byte) 7;
        if (owner == Character.class) return 'I';
        if (owner == Short.class) return (short) 7;
        if (owner == Integer.class) return 7;
        if (owner == Long.class) return 7L;
        if (owner == Float.class) return 1.5f;
        if (owner == Double.class) return 1.5d;
        if (owner == Optional.class) return Optional.of(bomb);
        if (owner == OptionalInt.class) return OptionalInt.of(7);
        if (owner == OptionalLong.class) return OptionalLong.of(7L);
        if (owner == OptionalDouble.class) return OptionalDouble.of(1.5d);
        throw new AssertionError("unhandled receiver in NO_CALLBACK_EXTERNAL: " + owner);
    }

    public static void main(String[] args) throws Exception {
        if (args.length > 1) Locale.setDefault(Locale.forLanguageTag(args[1]));
        Bomb bomb = new Bomb();
        List<String> lines = Files.readAllLines(Path.of(args[0]));
        StringBuilder digest = new StringBuilder();
        for (String line : lines) {
            if (line.isEmpty()) continue;
            int hash = line.indexOf('#');
            int paren = line.indexOf('(', hash);
            String ownerName = line.substring(0, hash);
            String name = line.substring(hash + 1, paren);
            String desc = line.substring(paren);
            Class<?> owner = Class.forName(ownerName.replace('/', '.'));
            Class<?>[] params = parseParams(desc);
            if ("<init>".equals(name)) {
                if (owner == Record.class || owner == Enum.class) {
                    new Rec(1);
                    Sample.A.ordinal();
                    continue;
                }
                Constructor<?> ctor = owner.getDeclaredConstructor(params);
                Object[] callArgs = new Object[params.length];
                for (int i = 0; i < params.length; i++) callArgs[i] = sampleArg(params[i], bomb);
                ctor.newInstance(callArgs);
                continue;
            }
            if (owner == System.class && "arraycopy".equals(name)) {
                Object[] s = new Object[] { bomb };
                Object[] d = new Object[1];
                System.arraycopy(s, 0, d, 0, 1);
                if (d[0] != bomb) throw new AssertionError("arraycopy mismatch");
                continue;
            }
            Method m = owner.getDeclaredMethod(name, params);
            Object recv = Modifier.isStatic(m.getModifiers()) ? null : sampleReceiver(owner, bomb);
            Object[] callArgs = new Object[params.length];
            for (int i = 0; i < params.length; i++) callArgs[i] = sampleArg(params[i], bomb);
            // Special bounds-safe args for substring/offsetByCodePoints/parseInt radix/codePointOf.
            if (owner == Character.class && "codePointOf".equals(name)) { callArgs[0] = "SPACE"; }
            if (owner == String.class && "offsetByCodePoints".equals(name)) { callArgs[0] = 0; callArgs[1] = 1; }
            if (owner == String.class && "substring".equals(name) && params.length == 2) { callArgs[0] = 0; callArgs[1] = 1; }
            if ((owner == Integer.class || owner == Long.class || owner == Byte.class || owner == Short.class)
                    && (name.startsWith("parse") || name.equals("valueOf") || name.equals("toString"))
                    && params.length == 2 && params[1] == int.class) {
                callArgs[1] = 10;
            }
            if (owner == Integer.class && "toUnsignedString".equals(name) && params.length == 2) {
                callArgs[1] = 10;
            }
            if (owner == Long.class && "toUnsignedString".equals(name) && params.length == 2) {
                callArgs[1] = 10;
            }
            Object out = m.invoke(recv, callArgs);
            if (out == bomb) {
                digest.append(line).append("=BOMB\n");
            } else if (out instanceof char[] ca) {
                digest.append(line).append("=").append(Arrays.toString(ca)).append("\n");
            } else if (out instanceof Optional<?> opt) {
                digest.append(line).append("=OPT:").append(opt.isPresent()).append("\n");
            } else {
                digest.append(line).append("=").append(String.valueOf(out)).append("\n");
            }
        }
        System.out.print(digest);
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
    let run1 = Command::new("java")
        .args(["-da", "-cp"])
        .arg(&dir)
        .arg("NoCallbackCanary")
        .arg(&list_file)
        .arg("en-US")
        .output()
        .expect("java required for NO_CALLBACK_EXTERNAL canary");
    assert!(
        run1.status.success(),
        "NoCallbackCanary (en-US, -da) failed:\n{}\n{}",
        String::from_utf8_lossy(&run1.stdout),
        String::from_utf8_lossy(&run1.stderr)
    );
    let run2 = Command::new("java")
        .args(["-ea", "-D1=999", "-Ddecaf.prop=true", "-cp"])
        .arg(&dir)
        .arg("NoCallbackCanary")
        .arg(&list_file)
        .arg("tr-TR")
        .output()
        .expect("java required for NO_CALLBACK_EXTERNAL canary");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run2.status.success(),
        "NoCallbackCanary (tr-TR, -ea) failed:\n{}\n{}",
        String::from_utf8_lossy(&run2.stdout),
        String::from_utf8_lossy(&run2.stderr)
    );
    assert_eq!(
        run1.stdout, run2.stdout,
        "B3(c): NO_CALLBACK_EXTERNAL entry depended on locale/assertions/system properties!"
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
    // Under B3 (JLS 12.4 <clinit> edges on Identifier), Identifier.<clinit> is `u` (DFU Codec),
    // so exact_identifier counts even on a clean launch; prove the gate admits a proven member
    // (Style.isBold) cleanly while counting under Pending/Absent/@ModifyVariable/@Inject.
    let clean = launch(&classes, &[], &[], &[]);
    assert!(clean.exact_identifier(4, &["mod:a"]).is_none());
    assert!(clean.admits_game_member(&member(STYLE_BOLD)));
    assert!(!pending.admits_game_member(&member(STYLE_BOLD)));
    let hooked2 = launch(&classes, &[("IdParse", &[ID])], &[], &[]);
    assert!(
        hooked2.exact_identifier(4, &["mod:a"]).is_none(),
        "B-W1: exact_identifier answered tryParse under @Inject"
    );
}

#[test]
fn bw2_no_waivers_for_writing_handlers_clinit_tail_or_static_initializers() {
    // B6: every assertion in bw2 uses a proven non-`u` member whose clean launch admits it FIRST,
    // so reverting any waiver removal causes this test to fail immediately.
    let classes = compile(&[
        (
            "IntTagInitWrite",
            "@Mixin(targets = \"net.minecraft.nbt.IntTag\") public abstract class IntTagInitWrite { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void w(CallbackInfo ci) { demo.N.n++; } }",
        ),
        (
            "PackTypeTail",
            "@Mixin(targets = \"net.minecraft.server.packs.PackType\") public abstract class PackTypeTail { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void t(CallbackInfo ci) { demo.N.n++; } }",
        ),
        (
            "PackTypeStaticInit",
            "@Mixin(targets = \"net.minecraft.server.packs.PackType\") public abstract class PackTypeStaticInit { static { demo.N.n++; } }",
        ),
        (
            "IntTagOverwrite",
            "@Mixin(targets = \"net.minecraft.nbt.IntTag\") public abstract class IntTagOverwrite { @Overwrite public static net.minecraft.nbt.IntTag valueOf(int i) { return null; } }",
        ),
        (
            "StyleWrite",
            "@Mixin(targets = \"net.minecraft.network.chat.Style\") public abstract class StyleWrite { @Inject(method = \"isBold\", at = @At(\"HEAD\")) private void s(CallbackInfo ci) { demo.N.n++; } }",
        ),
    ]);
    let clean = launch(&classes, &[], &[], &[]);
    assert!(clean.admits_game_member(&member(INT_VALUE)));
    assert!(clean.admits_game_member(&member(PACK_SERVER)));
    assert!(clean.admits_game_member(&member(INT_VALUE_OF)));
    assert!(clean.admits_game_member(&member(STYLE_BOLD)));

    let host_init = launch(&classes, &[("IntTagInitWrite", &[INT_TAG])], &[], &[]);
    assert!(
        !host_init.admits_game_member(&member(INT_VALUE)),
        "B-W2/B6: writing @Inject on IntTag.<init> waived"
    );
    let host_tail = launch(&classes, &[("PackTypeTail", &[PACK_TYPE])], &[], &[]);
    assert!(
        !host_tail.admits_game_member(&member(PACK_SERVER)),
        "B-W2/B6: @Inject(clinit, TAIL) on PackType waived"
    );
    let host_clinit = launch(&classes, &[("PackTypeStaticInit", &[PACK_TYPE])], &[], &[]);
    assert!(
        !host_clinit.admits_game_member(&member(PACK_SERVER)),
        "B-W2/B6: Role::StaticInitializer on PackType waived"
    );
    let host_over = launch(&classes, &[("IntTagOverwrite", &[INT_TAG])], &[], &[]);
    assert!(
        !host_over.admits_game_member(&member(INT_VALUE_OF)),
        "B-W2/B6: @Overwrite on IntTag.valueOf waived"
    );
    let host_style = launch(&classes, &[("StyleWrite", &[STYLE])], &[], &[]);
    assert!(
        !host_style.admits_game_member(&member(STYLE_BOLD)),
        "B-W2/B6: writing @Inject on Style.isBold waived"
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
        !bad_jar.admits_game_member(&member(STYLE_BOLD)),
        "B-W7: mismatched game_jar_sha256 admitted 26.3 table member"
    );
    let good_jar = launch(
        &classes,
        &[("Unrelated", &["net/minecraft/client/Minecraft"])],
        &[],
        &[],
    )
    .with_game_jar_sha256(runs().server_jar);
    assert!(good_jar.admits_game_member(&member(STYLE_BOLD)));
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
    let range = member(("net/minecraft/network/chat/Style", "isBold", "()Z"));
    let inherited_range = member(("demo/Sub", "isBold", "()Z"));
    let style_owner = "net/minecraft/network/chat/Style";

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
            host.admits_inherited_member(&[style_owner.to_owned()], &inherited_range),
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

#[test]
fn b3_clinit_edges_no_slicing_pure_external_and_sealed_virtual_dispatch() {
    const INT_TAG: &str = "net/minecraft/nbt/IntTag";
    const PACK_TYPE: &str = "net/minecraft/server/packs/PackType";
    const STYLE: &str = "net/minecraft/network/chat/Style";
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    let classes = compile(&[
        (
            "IntTagStaticInit",
            "@Mixin(targets = \"net.minecraft.nbt.IntTag\") public abstract class IntTagStaticInit { static { demo.N.n++; } }",
        ),
        (
            "PackTypeClinitTail",
            "@Mixin(targets = \"net.minecraft.server.packs.PackType\") public abstract class PackTypeClinitTail { @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void t(CallbackInfo ci) { demo.N.n++; } }",
        ),
    ]);
    let clean = launch(&classes, &[], &[], &[]);

    // B3(a): every static method and constructor has JLS 12.4 <clinit> edges.
    // Identifier.isValidPath is now `u` because Identifier.<clinit> is unproven.
    assert!(
        !clean.admits_game_member(&member(VALID)),
        "B3(a): Identifier.isValidPath admitted without Identifier.<clinit> proof"
    );
    // IntTag.valueOf(I) and PackType.SERVER_DATA ARE admitted on a clean launch...
    let int_tag_value_of = member((INT_TAG, "valueOf", "(I)Lnet/minecraft/nbt/IntTag;"));
    let pack_server_data = member((
        PACK_TYPE,
        "SERVER_DATA",
        "Lnet/minecraft/server/packs/PackType;",
    ));
    assert!(
        clean.admits_game_member(&int_tag_value_of),
        "B3(a): clean IntTag.valueOf(I) should be admitted"
    );
    assert!(
        clean.admits_game_member(&pack_server_data),
        "B3(a): clean PackType.SERVER_DATA should be admitted"
    );
    // ...and MUST count when a Mixin adds static{} or @Inject(<clinit>, TAIL) to their class!
    let int_tag_hooked = launch(&classes, &[("IntTagStaticInit", &[INT_TAG])], &[], &[]);
    assert!(
        !int_tag_hooked.admits_game_member(&int_tag_value_of),
        "B3(a): static method IntTag.valueOf(I) ignored Role::StaticInitializer on IntTag"
    );
    let pack_hooked = launch(&classes, &[("PackTypeClinitTail", &[PACK_TYPE])], &[], &[]);
    assert!(
        !pack_hooked.admits_game_member(&pack_server_data),
        "B3(a): PackType.SERVER_DATA ignored @Inject(<clinit>, TAIL)"
    );

    // B3(b): <clinit> slicing removed — Vec3i.ZERO and BlockPos.ZERO (with unknown sibling CODEC) count.
    for sliced in [
        (
            "net/minecraft/core/Vec3i",
            "ZERO",
            "Lnet/minecraft/core/Vec3i;",
        ),
        (
            "net/minecraft/core/BlockPos",
            "ZERO",
            "Lnet/minecraft/core/BlockPos;",
        ),
    ] {
        assert!(
            !clean.admits_game_member(&member(sliced)),
            "B3(b): sliced <clinit> static field admitted despite unknown sibling: {sliced:?}"
        );
    }

    // B3(c): env-dependent / callback external calls count (Crypt.digestData -> String.getBytes(String)).
    assert!(
        !clean.admits_game_member(&member((
            "net/minecraft/util/Crypt",
            "digestData",
            "(Ljava/lang/String;Ljava/security/PublicKey;Ljavax/crypto/SecretKey;)[B",
        ))),
        "B3(c): Crypt.digestData (String.getBytes(String)) admitted"
    );

    // B3(d): non-final virtual dispatch nodes on non-final classes / interfaces count.
    for unsealed in [
        ("net/minecraft/world/entity/Entity", "getId", "()I"),
        (
            "net/minecraft/world/level/block/Block",
            "asItem",
            "()Lnet/minecraft/world/item/Item;",
        ),
        ("net/minecraft/WorldVersion", "name", "()Ljava/lang/String;"),
    ] {
        assert!(
            !clean.admits_game_member(&member(unsealed)),
            "B3(d): non-final virtual dispatch admitted: {unsealed:?}"
        );
    }
    // Sealed virtual calls (final class Style.isBold, final method Block.defaultBlockState) ARE
    // admitted on a clean launch, and MUST count when a class tweaker marks them `extendable`!
    let style_is_bold = member((STYLE, "isBold", "()Z"));
    let block_default = member((
        BLOCK,
        "defaultBlockState",
        "()Lnet/minecraft/world/level/block/state/BlockState;",
    ));
    assert!(clean.admits_game_member(&style_is_bold));
    assert!(clean.admits_game_member(&block_default));

    let make_extendable = |cls: Option<Vec<String>>, meth: Option<Vec<String>>| {
        let mut sel = Selection::default();
        sel.store_fields(Some(FieldStores::default()));
        sel.open_extendable(cls, meth);
        let mut host = StdHost::new()
            .with_environment_type("SERVER")
            .with_game_version("26.3")
            .with_game_jar_sha256(runs().server_jar);
        host.install_game_mixins(GameMixins::Selected(Arc::new(sel)));
        host
    };
    let ext_cls = make_extendable(Some(vec![STYLE.to_owned()]), Some(vec![]));
    assert!(
        !ext_cls.admits_game_member(&style_is_bold),
        "B3(d): extendable class tweaker on final Style did not block Style.isBold"
    );
    assert!(ext_cls.admits_game_member(&block_default));
    let ext_meth = make_extendable(
        Some(vec![]),
        Some(vec![
            "net/minecraft/world/level/block/Block#defaultBlockState()Lnet/minecraft/world/level/block/state/BlockState;".to_owned(),
        ]),
    );
    assert!(
        !ext_meth.admits_game_member(&block_default),
        "B3(d): extendable method tweaker on Block.defaultBlockState did not block it"
    );
    assert!(ext_meth.admits_game_member(&style_is_bold));
}

#[test]
fn b4_mixin_accessor_getter_and_unique_method_count_static_final_array_field() {
    const MAP_COLOR: &str = "net/minecraft/world/level/material/MapColor";
    let arr_field = member((
        MAP_COLOR,
        "MATERIAL_COLORS",
        "[Lnet/minecraft/world/level/material/MapColor;",
    ));
    let classes = compile(&[
        (
            "MapColorAccessor",
            "@Mixin(targets = \"net.minecraft.world.level.material.MapColor\") \
             public interface MapColorAccessor { @Accessor(\"MATERIAL_COLORS\") Object[] getColors(); }",
        ),
        (
            "MapColorMutator",
            "@Mixin(targets = \"net.minecraft.world.level.material.MapColor\") \
             public abstract class MapColorMutator { @Shadow private static Object[] MATERIAL_COLORS; public static void corrupt() { MATERIAL_COLORS[0] = null; } }",
        ),
    ]);
    let clean = launch(&classes, &[], &[], &[]);
    assert!(
        clean.admits_game_member(&arr_field),
        "B4 precondition: clean launch must admit MapColor.MATERIAL_COLORS"
    );

    // 1. A Mixin @Accessor *getter* on a final array field exposes the live mutable array.
    let accessor_getter = launch(&classes, &[("MapColorAccessor", &[MAP_COLOR])], &[], &[]);
    assert!(
        !accessor_getter.admits_game_member(&arr_field),
        "B4: Mixin @Accessor getter on final array field must count"
    );

    // 2. A Mixin merged method on MapColor can mutate @Shadow MATERIAL_COLORS elements via aastore.
    let unique_mutator = launch(&classes, &[("MapColorMutator", &[MAP_COLOR])], &[], &[]);
    assert!(
        !unique_mutator.admits_game_member(&arr_field),
        "B4: Mixin array element mutator on MapColor must count"
    );
}
