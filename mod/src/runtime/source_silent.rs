//! Whether the source of a running command still has the `silent` it was made with, under Carpet.
//!
//! 26.3's `CommandSourceStack.sendFailure` reads two fields, `source` and `silent`, both
//! `private final` and stored by the constructor only (javap). A source made for a dispatch is not
//! silent, so [`StdHost::send_command_failure`] may answer while nothing stores `silent` later.
//!
//! Carpet's `CommandSourceStack_scarpetMixin` takes `final` off five fields, `silent` among them,
//! and merges one method, `setupPrivates`, that stores all five in its receiver. It has no
//! injector, no initializer and nothing else. So the field changes only if somebody calls that
//! method, and Carpet's only callers are the three constructors of `SnoopyCommandSource`, each on
//! the `this` it is making. That is never the source of a command that already runs.
//!
//! **What is asked** ([`StdHost::source_silent_kept`]), when the ordinary rule
//! ([`StdHost::game_final_field_kept`]) refuses:
//!
//! - the launch gives real Mixin exactly the Carpet file that was read, by SHA-256;
//! - no other Mixin on the class opens `silent`, has a setter for it, or stores it at all. Once
//!   Carpet took `final` off, a plain `@Shadow` is enough to store it, in a constructor too;
//! - nothing in the pack can store it from outside ([`Names`]): no class but Carpet's own three,
//!   again by SHA-256, holds the text `setupPrivates`, which a call, a method handle and a
//!   reflective lookup all need. None that names `CommandSourceStack` holds the text `silent`,
//!   which a store through an opened field and `getDeclaredField` need;
//! - the selection is complete, as it was read, and no config plugin may edit the class.
//!
//! Whether a Mixin runs in `sendFailure`, and whether `source` is kept, stays with the caller.
//!
//! What the scan does not see is what [`crate::runtime::array_alias`] names: a member found without its name
//! (`getDeclaredMethods`), a name built at run time, `Unsafe`, JNI and generated classes.
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::{GameMixins, StdHost};

const SOURCE: &str = "net/minecraft/commands/CommandSourceStack";
const CARPET: &str = "carpet/mixins/CommandSourceStack_scarpetMixin";

/// Every class of fabric-carpet 26.3+v260915 that names `setupPrivates`.
const CARPET_FILES: [[u8; 32]; 3] = [
    CARPET_MIXIN,
    // carpet/fakes/CommandSourceStackInterface: declares it, abstract.
    [
        0xac, 0x47, 0x2b, 0xd8, 0x8d, 0x72, 0xb7, 0xd5, 0xf7, 0xf9, 0x0b, 0xe5, 0xd8, 0x1f, 0x32,
        0x18, 0xbb, 0xf3, 0x12, 0x95, 0x50, 0xb7, 0xa6, 0xe1, 0x0c, 0x59, 0xa9, 0xe8, 0xbf, 0x1b,
        0x52, 0x13,
    ],
    // carpet/script/utils/SnoopyCommandSource: its constructors call it on `this`.
    [
        0xcb, 0x2e, 0xe0, 0xa7, 0x12, 0xf8, 0xb6, 0xe9, 0x61, 0x52, 0x9a, 0x9f, 0x05, 0xfa, 0x01,
        0xb3, 0x0a, 0xb5, 0x97, 0x4e, 0x4c, 0xcd, 0xd9, 0x9a, 0x4c, 0x34, 0x76, 0x55, 0x1b, 0xba,
        0xda, 0xa3,
    ],
];
/// `CommandSourceStack_scarpetMixin.class` of the same jar.
const CARPET_MIXIN: [u8; 32] = [
    0xb0, 0xb7, 0x76, 0xc5, 0x61, 0xd1, 0x8f, 0x42, 0x1c, 0x77, 0x71, 0x0a, 0x1f, 0x45, 0xdf, 0x46,
    0xb2, 0xfa, 0xf1, 0x0f, 0xd4, 0xd5, 0xc4, 0xf1, 0x06, 0x3a, 0xb9, 0xa8, 0x3e, 0x8e, 0xe9, 0x7f,
];

/// Feed what this module pins into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"source-silent-v1");
    for digest in &CARPET_FILES {
        sink(digest);
    }
}

/// What the constant pool of one class names, for [`crate::runtime::PackScan`].
#[derive(Default)]
pub(crate) struct Names {
    setter: bool,
    source: bool,
    silent: bool,
}

impl Names {
    pub(crate) fn text(&mut self, text: &[u8]) {
        self.setter |= text == b"setupPrivates";
        // A class reference, or the name `Class.forName` takes.
        self.source |=
            text == SOURCE.as_bytes() || text == b"net.minecraft.commands.CommandSourceStack";
        self.silent |= text == b"silent";
    }

    /// Whether the class `bytes` with these names may store `silent` in a source.
    pub(crate) fn may_store(&self, bytes: &[u8]) -> bool {
        self.may_store_beside(bytes, &CARPET_FILES)
    }

    fn may_store_beside(&self, bytes: &[u8], known: &[[u8; 32]]) -> bool {
        self.source && self.silent || self.setter && !known.contains(&sha256(bytes))
    }
}

impl StdHost {
    /// Whether `CommandSourceStack.silent` keeps what the constructor stored (module docs).
    pub(crate) fn source_silent_kept(&self) -> bool {
        if self.game_final_field_kept(SOURCE, "silent", "Z") {
            return true;
        }
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        selection.source_silent_unstored
            && self.launch_mixin_is(CARPET, &CARPET_MIXIN)
            && self.game_field_untouched_beside(SOURCE, "silent", "Z", &|mixin| mixin == CARPET)
            && selection.on(SOURCE).iter().all(|m| {
                let s = &*m.summary;
                s.opaque.is_none() && (s.mixin == CARPET || !s.may_write("silent", "Z"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::brigadier::CommandSource;
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, MethodRef, PackScan, Selection};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    /// Carpet's Mixin and the interface it adds, with the members of the real ones that matter.
    const CARPET_SOURCES: [(&str, &str); 2] = [
        (
            "carpet/fakes/CommandSourceStackInterface.java",
            "package carpet.fakes; public interface CommandSourceStackInterface {\n\
               void setupPrivates(boolean silent, Object callback); }",
        ),
        (
            "carpet/mixins/CommandSourceStack_scarpetMixin.java",
            "package carpet.mixins; import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.commands.CommandSourceStack\")\n\
             public class CommandSourceStack_scarpetMixin\n\
                 implements carpet.fakes.CommandSourceStackInterface {\n\
               @Shadow @Mutable private boolean silent;\n\
               @Shadow @Mutable private Object resultCallback;\n\
               public void setupPrivates(boolean silent, Object callback) {\n\
                 this.silent = silent; this.resultCallback = callback; }\n\
             }",
        ),
    ];

    fn classes(files: &[(String, String)]) -> Option<BTreeMap<String, Vec<u8>>> {
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .chain(CARPET_SOURCES)
            .collect();
        javac("source-silent", &sources)
    }

    /// Whether a running command's `sendFailure("no")` is answered under `mixins`.
    fn sent(mixins: GameMixins, late: bool) -> bool {
        let mut host = StdHost::new();
        let console = CommandSource {
            name: "Server".into(),
            level: 4,
            player: None,
            dimension: Some("minecraft:overworld".into()),
        };
        let (run, source) = host.open_command_source(console, Arc::default()).unwrap();
        host.install_game_mixins(mixins);
        if late {
            host.note_late_selection();
        }
        let r = MethodRef {
            owner: SOURCE.into(),
            name: "sendFailure".into(),
            descriptor: "(Lnet/minecraft/network/chat/Component;)V".into(),
        };
        let sent = host.send_command_failure(&r, &source, &[crate::runtime::host_component::literal("no")]);
        let messages = host.close_command_source(run).unwrap();
        assert_eq!(messages.len(), usize::from(sent));
        sent
    }

    #[test]
    fn carpets_setter_alone_keeps_a_running_source() {
        let mixin = |class: &str, body: &str| {
            (
                format!("demo/{class}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.*;\n\
                     @Mixin(targets = \"net.minecraft.commands.CommandSourceStack\") {body}"
                ),
            )
        };
        let files = [
            (
                "net/minecraft/commands/CommandSource.java".into(),
                "package net.minecraft.commands; public interface CommandSource {}".into(),
            ),
            // The pack's others: VMP's and WorldEdit's getters, and Fabric's permission Mixin.
            mixin(
                "Reads",
                "public interface Reads { @Accessor(\"source\") net.minecraft.commands.CommandSource getOutput(); }",
            ),
            mixin(
                "Permission",
                "public class Permission { private Object type = \"system\";\n\
                 @Inject(method = \"<init>(Ljava/lang/Object;)V\", at = @At(\"TAIL\"))\n\
                 private void made(CallbackInfo ci) { type = \"player\"; }\n\
                 @Inject(method = \"/^with/ desc=/CommandSourceStack;$/\", at = @At(\"RETURN\"))\n\
                 private void copied(CallbackInfo ci) {} }",
            ),
            mixin(
                "Opens",
                "public class Opens { @Shadow @Mutable private boolean silent; }",
            ),
            mixin(
                "Sets",
                "public interface Sets { @Accessor(\"silent\") void writeSilent(boolean to); }",
            ),
            // No `@Mutable` of its own: Carpet's is enough.
            mixin(
                "Stores",
                "public class Stores { @Shadow private boolean silent;\n\
                 @Inject(method = \"<init>(Ljava/lang/Object;)V\", at = @At(\"TAIL\"))\n\
                 private void made(CallbackInfo ci) { hush(); }\n\
                 private void hush() { silent = true; } }",
            ),
            mixin(
                "Merges",
                "public class Merges { @Shadow private boolean silent;\n\
                 public void demo$hush() { silent = true; } }",
            ),
            mixin(
                "Head",
                "public class Head { @Inject(method = \"sendFailure\", at = @At(\"HEAD\"),\n\
                 cancellable = true) private void h(CallbackInfo ci) {} }",
            ),
            mixin(
                "Output",
                "public class Output { @Shadow @Mutable private net.minecraft.commands.CommandSource source; }",
            ),
        ];
        let Some(compiled) = classes(&files) else {
            return;
        };
        let parsed: BTreeMap<String, ClassFile> = compiled
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        // `digest`: of the file the launch gives real Mixin for Carpet's name.
        let selection = |mixins: &[&str], digest: Option<[u8; 32]>, unstored: bool| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|mixin| ((*mixin).to_owned(), [SOURCE.to_owned()].into()))
                .collect();
            let mut selection =
                Selection::build(&rows, vec![], &|name| parsed.get(name)).with_empty_field_stores();
            let mut launch = LaunchClasses::default();
            if let Some(digest) = digest {
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                launch.mixins.insert(CARPET.to_owned(), (digest, edges));
            }
            selection.launch_classes = Some(launch);
            selection.source_silent_unstored = unstored;
            selection
        };
        let answer = |selection: Selection| sent(GameMixins::Selected(selection.into()), false);
        let known = Some(CARPET_MIXIN);

        // The pack's four, and the same without Carpet, which needs no scan.
        let pack = [CARPET, "demo/Reads", "demo/Permission"];
        assert!(answer(selection(&pack, known, true)));
        assert!(answer(selection(&pack[1..], None, false)));
        // Another file under Carpet's name, one the launch does not vouch for, and a pack in which
        // something else may call the setter or that was not scanned.
        assert!(!answer(selection(&pack, Some([0; 32]), true)));
        assert!(!answer(selection(&pack, None, true)));
        assert!(!answer(selection(&pack, known, false)));
        // Carpet excuses no other Mixin, and its digest no other name.
        for other in [
            "Opens", "Sets", "Stores", "Merges", "Head", "Output", "Unread",
        ] {
            let other = format!("demo/{other}");
            assert!(
                !answer(selection(&[CARPET, &other], known, true)),
                "{other}"
            );
        }
        assert!(!answer(selection(&["demo/Opens"], known, true)));
        // A config plugin's edit of the class around any of them.
        for edited in pack {
            let mut selection = selection(&pack, known, true);
            selection.replace_mixins(|_, m| {
                (m.summary.mixin == edited).then(|| Arc::new(m.opaque("a plugin edit".into())))
            });
            assert!(!answer(selection), "{edited}");
        }
        // A selection that may lack a Mixin, or is not there yet.
        let mut partial = selection(&pack, known, true);
        partial.mark_incomplete(&[SOURCE.to_owned()].into());
        assert!(!answer(partial));
        let whole = GameMixins::Selected(selection(&pack, known, true).into());
        assert!(!sent(whole, true));
        assert!(!sent(GameMixins::Pending, false));
    }

    /// Every way a class of the pack could reach the setter or the field by name.
    #[test]
    fn a_class_that_names_the_setter_or_the_field_may_store() {
        let game = |path: &str, body: &str| (format!("{path}.java"), body.to_owned());
        let class = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo; import net.minecraft.commands.CommandSourceStack;\n\
                     import carpet.fakes.CommandSourceStackInterface;\n\
                     public class {name} {{ {body} }}"
                ),
            )
        };
        let files = [
            // As javac sees it once a tweaker opened the field and injected the interface.
            game(
                SOURCE,
                "package net.minecraft.commands; public abstract class CommandSourceStack\n\
                 implements carpet.fakes.CommandSourceStackInterface { public boolean silent; }",
            ),
            class(
                "Casts",
                "static void f(Object s) { ((CommandSourceStackInterface) s).setupPrivates(true, null); }",
            ),
            class(
                "Calls",
                "static void f(CommandSourceStack s) { s.setupPrivates(true, null); }",
            ),
            class(
                "Refers",
                "static java.util.function.BiConsumer<Boolean, Object> f(CommandSourceStack s) {\n\
                 return s::setupPrivates; }",
            ),
            class(
                "Finds",
                "static Object f(Class<?> c) throws Exception {\n\
                 return c.getMethod(\"setupPrivates\", boolean.class, Object.class); }",
            ),
            class(
                "Puts",
                "static void f(CommandSourceStack s) { s.silent = true; }",
            ),
            class(
                "Opens",
                "static Object f() throws Exception {\n\
                 return Class.forName(\"net.minecraft.commands.CommandSourceStack\")\n\
                 .getDeclaredField(\"silent\"); }",
            ),
            // A field of the same name elsewhere, and a class that only passes sources on.
            class("Plain", "boolean silent; void f() { silent = true; }"),
            class(
                "Passes",
                "static CommandSourceStack f(CommandSourceStack s) { return s; }\n\
                 static Object g(Object s) { return (CommandSourceStack) s; }",
            ),
        ];
        let Some(compiled) = classes(&files) else {
            return;
        };
        let names = |bytes: &[u8]| {
            let mut names = Names::default();
            for entry in &ClassFile::parse(bytes).unwrap().pool {
                if let crate::runtime::Cp::Utf8(text) = entry {
                    names.text(text.as_bytes());
                }
            }
            names
        };
        let verdict = |name: &str| {
            let mut scan = PackScan::new([]);
            scan.add(name, &compiled[name]);
            scan.source_silent_unstored()
        };
        for name in ["Casts", "Calls", "Refers", "Finds", "Puts", "Opens"] {
            let name = format!("demo/{name}");
            assert!(verdict(&name).unwrap_err().contains(&name), "{name}");
        }
        for name in ["demo/Plain", "demo/Passes"] {
            verdict(name).unwrap();
        }
        // Carpet's names excuse nothing: only the files that were read do.
        let bytes = &compiled["carpet/fakes/CommandSourceStackInterface"];
        assert!(verdict("carpet/fakes/CommandSourceStackInterface").is_err());
        assert!(names(bytes).may_store_beside(bytes, &CARPET_FILES));
        assert!(!names(bytes).may_store_beside(bytes, &[sha256(bytes)]));
        // A known file excuses its own use of the setter, never a store of the field.
        let puts = &compiled["demo/Puts"];
        assert!(names(puts).may_store_beside(puts, &[sha256(puts)]));

        // One worker's find survives the join, and an unread or empty pack proves nothing.
        let mut whole = PackScan::new([]);
        whole.add("demo/Plain", &compiled["demo/Plain"]);
        let mut half = PackScan::new([]);
        half.add("demo/Calls", &compiled["demo/Calls"]);
        whole.merge(half);
        assert!(whole.source_silent_unstored().is_err());
        assert!(PackScan::new([]).source_silent_unstored().is_err());
        let mut unread = PackScan::new([]);
        unread.add("demo/Plain", &compiled["demo/Plain"]);
        unread.fail("a jar".into());
        assert!(unread.source_silent_unstored().is_err());

        // The verdict is the scan's, and a later scan can take it back.
        let mut selection = Selection::default().with_empty_field_stores();
        let mut clean = PackScan::new([]);
        clean.add("demo/Plain", &compiled["demo/Plain"]);
        assert!(!selection.source_silent_unstored);
        selection.prove_arrays(&clean);
        assert!(selection.source_silent_unstored);
        let _ = selection.prove_bootstrap(&whole);
        assert!(!selection.source_silent_unstored);
    }
}
