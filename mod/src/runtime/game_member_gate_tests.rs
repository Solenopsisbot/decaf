//! The default gate, asked with real Mixin class files. Each Mixin stands for one that the review of
//! `hotspot-fullpack-walker-closed` ran on the real game, where the counted members below answered
//! something else than 26.3's own code.
use super::*;
use crate::runtime::mixin_handlers::testing::javac;
use crate::runtime::{ClassFile, FieldScan};
use std::collections::BTreeMap;
use std::sync::Arc;

const ITEM: &str = "net/minecraft/world/item/Item";
const SOUND: &str = "net/minecraft/sounds/SoundEvent";
const HOLDER: &str = "net/minecraft/core/Holder";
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
fn compile(mixins: &[(&str, &str)]) -> Option<BTreeMap<String, Vec<u8>>> {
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
    javac("member-gate", &sources)
}

/// A launch with these Mixins, each with its targets, whose mods store no game field but `stored`.
fn launch(
    classes: &BTreeMap<String, Vec<u8>>,
    mixins: &[(&str, &[&str])],
    opened: &[&str],
    stored: &[&str],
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
    selection.store_fields(Some(all(stored).into_iter().collect()));
    let mut host = StdHost::new();
    host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
    host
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
                    "@ModifyVariable(method = \"withDefaultNamespace\", {HEAD}, argsOnly = true) private static String p(String p) {{ return \"mixed\"; }} @Inject(method = \"isValidPath\", {HEAD}, cancellable = true) private static void v(String p, CallbackInfoReturnable<Boolean> ci) {{ ci.setReturnValue(true); }}"
                ),
            ),
            &[DEFAULT, VALID],
            &[PATH, NAMESPACE, ID_TEXT],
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
            &[PATH, ID_TEXT, ITEM_TEXT],
            &[RANGE, VALID],
        ),
        (
            "KeyMade",
            RESOURCE_KEY,
            on(
                "KeyMade",
                RESOURCE_KEY,
                "abstract class",
                &format!(
                    "@Inject(method = \"create\", {HEAD}, cancellable = true) private static void c(CallbackInfoReturnable<Object> ci) {{ ci.cancel(); }}"
                ),
            ),
            &[KEY],
            &[PATH, RANGE],
        ),
        // B3: an accessor merges a method of its own name.
        (
            "AccName",
            ITEM,
            on(
                "AccName",
                ITEM,
                "interface",
                "@Accessor(\"descriptionId\") String toString();",
            ),
            &[ITEM_TEXT],
            &[ID_TEXT],
        ),
        (
            "AccOwn",
            ITEM,
            on(
                "AccOwn",
                ITEM,
                "interface",
                "@Accessor(\"descriptionId\") String demo$id();",
            ),
            &[],
            &[ITEM_TEXT],
        ),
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
        // B6: the lambda a text runs, the interface it is in, and the key the registry is handed.
        (
            "Lambda",
            HOLDER,
            on(
                "Lambda",
                HOLDER,
                "interface",
                "@Inject(method = \"lambda$getRegisteredNameIfPresent$0\", at = @At(\"RETURN\"), cancellable = true) private static void l(CallbackInfoReturnable<String> ci) { ci.setReturnValue(\"mixed\"); }",
            ),
            &[ITEM_TEXT],
            &[ID_TEXT],
        ),
        (
            "RegKey",
            MAPPED_REGISTRY,
            on(
                "RegKey",
                MAPPED_REGISTRY,
                "abstract class",
                &format!(
                    "@ModifyVariable(method = \"register\", {HEAD}, argsOnly = true) private Object k(Object k) {{ return null; }}"
                ),
            ),
            &[ITEM_TEXT],
            &[ID_TEXT, RANGE],
        ),
        // B8: the mod sees each call.
        (
            "Count",
            ITEM,
            on(
                "Count",
                ITEM,
                "abstract class",
                &format!(
                    "@Inject(method = \"toString\", {HEAD}) private void s(CallbackInfo ci) {{ N.n++; }}"
                ),
            ),
            &[ITEM_TEXT],
            &[ID_TEXT],
        ),
        (
            "Reads",
            ITEM,
            on(
                "Reads",
                ITEM,
                "abstract class",
                &format!(
                    "@Inject(method = \"toString\", {HEAD}) private void s(CallbackInfo ci) {{ int n = N.n; }}"
                ),
            ),
            &[],
            &[ITEM_TEXT],
        ),
        // A method that a virtual call would select, and one merged over the target's.
        (
            "Over",
            "net/minecraft/world/item/BlockItem",
            on(
                "Over",
                "net/minecraft/world/item/BlockItem",
                "abstract class",
                "public String toString() { return \"mixed\"; }",
            ),
            &[ITEM_TEXT],
            &[ID_TEXT],
        ),
    ];
    let sources: Vec<(&str, &str)> = rows.iter().map(|row| (row.0, row.2.as_str())).collect();
    let Some(classes) = compile(&sources) else {
        return;
    };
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
    let Some(classes) = compile(&[(
        "Tabs",
        "@Mixin(targets = \"net.minecraft.world.item.CreativeModeTabs\") public abstract class Tabs { @Inject(method = \"bootstrap\", at = @At(\"RETURN\")) private static void o(CallbackInfo ci) { new net.minecraft.resources.Identifier().path = \"mixed\"; } }",
    )]) else {
        return;
    };
    let path = format!("{ID}#path:{STRING}");
    let tabs: &[(&str, &[&str])] = &[("Tabs", &["net/minecraft/world/item/CreativeModeTabs"])];
    // As the launch fills it: from the class files.
    let mut scan = FieldScan::new(std::slice::from_ref(&path));
    for (name, bytes) in &classes {
        scan.add(name, bytes);
    }
    let stored = scan.finish().unwrap();
    assert_eq!(stored, BTreeSet::from([path.clone()]));
    for (opened, stored, kept) in [
        (&[path.as_str()][..], &[path.as_str()][..], false),
        (&[path.as_str()], &[], true),
        // The JVM refuses the store.
        (&[], &[path.as_str()], true),
    ] {
        let host = launch(&classes, tabs, opened, stored);
        for m in [PATH, ID_TEXT, ITEM_TEXT] {
            assert_eq!(
                host.admits_game_member(&member(m)),
                kept,
                "{opened:?} {m:?}"
            );
        }
        assert!(host.admits_game_member(&member(NAMESPACE)));
    }
    // A field that never was final needs no tweaker.
    let key = format!("{REFERENCE}#key:Lnet/minecraft/resources/ResourceKey;");
    let host = launch(&classes, tabs, &[], &[key.as_str()]);
    assert!(!host.admits_game_member(&member(ITEM_TEXT)));
    assert!(host.admits_game_member(&member(ID_TEXT)));
}

/// A handler that returns unless its argument is one static field changes what was made from that
/// field, and nothing made from another.
#[test]
fn a_guarded_handler_changes_only_what_its_static_field_reaches() {
    const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
    let source = |name: &str, first: &str| {
        format!(
            "@Mixin(targets = \"net.minecraft.core.registries.BuiltInRegistries\") public abstract class {name} {{ @Inject(method = \"registerSimple\", at = @At(\"HEAD\"), cancellable = true) private static void r(net.minecraft.resources.ResourceKey key, CallbackInfo ci) {{ {first} if (key != net.minecraft.core.registries.Registries.MATERIAL_RULE_TYPE) return; ci.cancel(); }} }}"
        )
    };
    let (guarded, other) = (source("Guarded", ""), source("Other", "N.n++;"));
    let Some(classes) = compile(&[("Guarded", &guarded), ("Other", &other)]) else {
        return;
    };
    let registry = |name| member((REGISTRIES, name, "Lnet/minecraft/core/Registry;"));
    for (mixin, kept) in [("Guarded", true), ("Other", false)] {
        let host = launch(&classes, &[(mixin, &[REGISTRIES])], &[], &[]);
        assert!(
            !host.admits_game_member(&registry("MATERIAL_RULE_TYPE")),
            "{mixin}"
        );
        assert_eq!(
            host.admits_game_member(&registry("MATERIAL_CONDITION_TYPE")),
            kept,
            "{mixin}"
        );
        // What a caller passes is not known.
        let runs = runs();
        let calls = runs.nodes.iter().filter(|node| {
            node.kind == b'm'
                && runs.name(node.class) == REGISTRIES
                && runs.words[node.name as usize] == "registerSimple"
        });
        for node in calls {
            let descriptor = runs.words[node.descriptor as usize];
            let call = member((REGISTRIES, "registerSimple", descriptor));
            assert!(!host.admits_game_member(&call), "{mixin} {descriptor}");
        }
    }
}

/// B5: with a refmap, `text` may be the name of any method.
#[test]
fn a_mixin_whose_config_has_a_refmap_counts_whatever_its_selectors_spell() {
    let Some(classes) = compile(&[
        (
            "Mapped",
            "@Mixin(targets = \"net.minecraft.world.item.Item\") public abstract class Mapped { @Inject(method = \"text\", at = @At(\"HEAD\"), cancellable = true) private void s(CallbackInfo ci) { ci.cancel(); } }",
        ),
        (
            "Empty",
            "@Mixin(targets = \"net.minecraft.world.item.Item\") public abstract class Empty { }",
        ),
    ]) else {
        return;
    };
    let parsed: BTreeMap<&str, ClassFile> = classes
        .iter()
        .map(|(name, bytes)| (name.as_str(), ClassFile::parse(bytes).unwrap()))
        .collect();
    let refmap = br#"{"package":"demo","refmap":"demo.refmap.json"}"#;
    let elsewhere = br#"{"package":"other","refmap":"other.refmap.json"}"#;
    for (mixin, json, kept) in [
        ("demo/Mapped", br#"{"package":"demo"}"#.as_slice(), true),
        ("demo/Mapped", refmap.as_slice(), false),
        ("demo/Mapped", elsewhere.as_slice(), true),
        ("demo/Empty", refmap.as_slice(), true),
    ] {
        let selected = BTreeMap::from([(mixin.to_owned(), BTreeSet::from([ITEM.to_owned()]))]);
        let mut selection = Selection::build(&selected, Vec::new(), &|name| parsed.get(name));
        selection.store_fields(Some(BTreeSet::new()));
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
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        let json = String::from_utf8_lossy(json);
        let admitted = host.admits_game_member(&member(ITEM_TEXT));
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
    assert!(asked > 30_000, "{asked}");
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
/// The text of a key asks the text of what it holds, and not of every class its method names. The
/// constructor above the one that stores a field is no part of the field.
#[test]
fn a_text_and_a_field_ask_only_what_makes_them() {
    let source = "@Mixin(targets = \"net.minecraft.core.MappedRegistry\") public abstract class Init { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void i(CallbackInfo ci) { demo.N.n = 1; System.gc(); } @Inject(method = \"toString\", at = @At(\"HEAD\"), cancellable = true) private void t(CallbackInfoReturnable<String> ci) { ci.setReturnValue(\"\"); } }";
    let Some(classes) = compile(&[("Init", source)]) else {
        return;
    };
    let host = launch(&classes, &[("Init", &[MAPPED_REGISTRY])], &[], &[]);
    let asked = |owner: &str, name: &str, descriptor: &str| {
        host.admits_game_member(&member((owner, name, descriptor)))
    };
    assert!(!asked(MAPPED_REGISTRY, "toString", TEXT));
    assert!(asked("net/minecraft/tags/TagKey", "toString", TEXT));
    assert!(asked(RESOURCE_KEY, "toString", TEXT));
    const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
    let key = "()Lnet/minecraft/resources/Identifier;";
    assert!(asked(DEFAULTED, "getDefaultKey", key));
}

#[test]
fn a_launch_without_a_selection_answers_and_a_pending_one_counts() {
    let mut host = StdHost::new();
    assert!(host.admits_game_member(&member(RANGE)));
    host.install_game_mixins(GameMixins::Pending);
    assert!(!host.admits_game_member(&member(RANGE)));
    assert!(host.admits_game_member(&member(("demo/Mod", "a", "()V"))));
}

/// A block or an item is what `Blocks` or `Items` made: a call on it asks about that too.
#[test]
fn a_call_on_a_vanilla_object_asks_what_made_it() {
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    let Some(classes) = compile(&[(
        "Made",
        "@Mixin(targets = \"net.minecraft.world.level.block.Blocks\") public abstract class Made { @ModifyVariable(method = \"register\", at = @At(\"HEAD\"), argsOnly = true) private static Object p(Object p) { return null; } }",
    )]) else {
        return;
    };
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
