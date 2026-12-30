//! Whether `Items.POTION.craftingRemainingItem` still holds the `null` 26.3 gives it.
//!
//! From javap of 26.3: `Items.<clinit>` makes the potion (bci 17417..17463) from a new
//! `Item$Properties`, `stacksTo(1)`, two `component` calls and `usingConvertsTo(GLASS_BOTTLE)`,
//! then `registerItem(ResourceKey, Function, Item$Properties)`, which calls `setId` and
//! `PotionItem::new`. The builder's constructor does not store its `craftingRemainingItem`; only
//! `craftRemainder` does, which none of these calls (`usingConvertsTo` sets the `use_remainder`
//! component). `PotionItem.<init>` only calls `Item.<init>`, the one method that stores the
//! item's private final field: a copy of the builder's. No other game class names either field.
//!
//! So the field is `null` once all of this holds ([`StdHost::potion_remainder_kept`]):
//!
//! - no Mixin that may apply has code in a method that holds the potion's builder ([`METHODS`]),
//!   can store one of the fields, opens `craftingRemainingItem` via `@Accessor`/`@Mutable`, or
//!   runs in `Item.<init>`;
//! - no class of the pack can store the item's field by name, or put another item in
//!   `Items.POTION` ([`Names`]).
//!
//! What the scan does not see is what [`crate::runtime::array_alias`] names: other reflection that lists
//! members, names built at run time, JNI and generated classes.
use crate::runtime::mixin_handlers::Role;
use crate::runtime::{ClassFile, GameMixins, Host, ITEM_CLASS, ITEM_PROPERTIES_CLASS, StdHost};

const ITEMS: &str = "net/minecraft/world/item/Items";
const POTION_ITEM: &str = "net/minecraft/world/item/PotionItem";
const FIELD: &str = "craftingRemainingItem";
const TEMPLATE: &str = "Lnet/minecraft/world/item/ItemStackTemplate;";
const ITEM: &str = "Lnet/minecraft/world/item/Item;";

/// Every method that holds the potion's builder before `Item.<init>` has copied its field, and
/// `PotionItem.<init>`. `Item.<init>` itself is judged apart.
const METHODS: &[(&str, &str, &str)] = &[
    (ITEMS, "<clinit>", "()V"),
    (
        ITEMS,
        "registerItem",
        "(Lnet/minecraft/resources/ResourceKey;Ljava/util/function/Function;Lnet/minecraft/world/item/Item$Properties;)Lnet/minecraft/world/item/Item;",
    ),
    (ITEM_PROPERTIES_CLASS, "<init>", "()V"),
    (
        ITEM_PROPERTIES_CLASS,
        "stacksTo",
        "(I)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "component",
        "(Lnet/minecraft/core/component/DataComponentType;Ljava/lang/Object;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "usingConvertsTo",
        "(Lnet/minecraft/world/item/Item;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "setId",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/item/Item$Properties;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "effectiveDescriptionId",
        "()Ljava/lang/String;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "effectiveModel",
        "()Lnet/minecraft/resources/Identifier;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "finalizeInitializer",
        "(Lnet/minecraft/network/chat/Component;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/core/component/DataComponentInitializers$Initializer;",
    ),
    (
        ITEM_PROPERTIES_CLASS,
        "itemIdOrThrow",
        "()Lnet/minecraft/resources/ResourceKey;",
    ),
    (
        POTION_ITEM,
        "<init>",
        "(Lnet/minecraft/world/item/Item$Properties;)V",
    ),
];

/// Feed the scan schema version into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"potion-remainder-v2");
}

/// What the constant pool of one class names, for [`crate::runtime::PackScan`].
#[derive(Default)]
pub(crate) struct Names {
    /// The field, or a setter `@Accessor` finds it by, under any owner.
    remainder: bool,
    potion: bool,
    items: bool,
    /// The name `Class.forName` takes, reflection on a field, `MethodHandles.Lookup`, `VarHandle`,
    /// or `Unsafe`.
    reflection: bool,
}

impl Names {
    pub(crate) fn text(&mut self, text: &[u8]) {
        match text {
            b"POTION" => self.potion = true,
            b"net/minecraft/world/item/Items" => self.items = true,
            b"net.minecraft.world.item.Items" => {
                self.items = true;
                self.reflection = true;
            }
            b"java/lang/reflect/Field"
            | b"java/lang/invoke/MethodHandles"
            | b"java/lang/invoke/MethodHandles$Lookup"
            | b"java/lang/invoke/VarHandle"
            | b"sun/misc/Unsafe"
            | b"jdk/internal/misc/Unsafe" => self.reflection = true,
            _ => {
                let field = FIELD.as_bytes();
                self.remainder |= text.starts_with(field)
                    || text.ends_with(field)
                    || text.ends_with(b"setCraftingRemainingItem")
                    // A selector that gives the field's type.
                    || text.ends_with(b"/ItemStackTemplate;")
                        && text.windows(field.len()).any(|part| part == field);
            }
        }
    }

    /// Whether the class `bytes` with these names may store the potion's remainder, or another
    /// item in `Items.POTION`.
    pub(crate) fn may_write(&self, bytes: &[u8]) -> bool {
        self.remainder || self.potion && (self.items && self.reflection || stores_potion(bytes))
    }
}

/// Whether the class may have a `putstatic` of `Items.POTION`: the instruction's three bytes stand
/// somewhere in it, or it cannot be read. Many classes read the field.
fn stores_potion(bytes: &[u8]) -> bool {
    let Ok(file) = ClassFile::parse(bytes) else {
        return true;
    };
    (0u16..).take(file.pool.len()).any(|index| {
        let [high, low] = index.to_be_bytes();
        file.field_ref(index).is_ok_and(|field| {
            field.name == "POTION" && (field.owner == ITEMS || field.descriptor == ITEM)
        }) && bytes.windows(3).any(|code| code == [0xb3, high, low])
    })
}

impl crate::runtime::Selection {
    /// Whether any selected Mixin on `Item` declares an `@Accessor` selecting
    /// `craftingRemainingItem` (requesting a pack writer scan).
    pub fn needs_remainder_scan(&self) -> bool {
        self.on(ITEM_CLASS).iter().any(|m| {
            m.summary.members.iter().any(|member| {
                member.role == Role::Accessor
                    && member.selectors.iter().any(|sel| sel.may_select(FIELD))
            })
        })
    }
}

impl StdHost {
    /// Whether `Items.POTION` is 26.3's own potion and its `craftingRemainingItem` is still `null`
    /// (module docs). `false` whenever any Mixin or pack class could touch or open the field.
    pub fn potion_remainder_kept(&self) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let none = |_: &str| false;
        // Every Mixin that may apply to the four classes is listed.
        let listed = [ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEMS, POTION_ITEM]
            .iter()
            .all(|owner| self.possible_mixins(owner).is_some());
        !self.is_neoforge_game_classes()
            && selection.potion_remainder_unwritten
            && listed
            && METHODS.iter().all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &none)
            })
            && self.game_method_untouched(
                ITEM_CLASS,
                "<init>",
                "(Lnet/minecraft/world/item/Item$Properties;)V",
                &none,
            )
            && self.game_field_untouched(ITEM_CLASS, FIELD, TEMPLATE)
            && self.game_field_untouched(ITEM_PROPERTIES_CLASS, FIELD, TEMPLATE)
            && self.game_field_never_stored(ITEMS, "POTION", ITEM)
            && [ITEM_CLASS, ITEM_PROPERTIES_CLASS, POTION_ITEM]
                .iter()
                .all(|owner| self.game_initializers_leave(owner, FIELD, TEMPLATE))
            && self.builder_initializers_known()
    }

    /// Whether every Mixin's field initializer in `Item$Properties` was read to its end and never
    /// calls `craftRemainder`. It runs in the builder's constructor, so it holds the builder.
    fn builder_initializers_known(&self) -> bool {
        self.possible_mixins(ITEM_PROPERTIES_CLASS)
            .is_some_and(|mixins| {
                mixins
                    .iter()
                    .flat_map(|m| &m.summary.members)
                    .filter(|member| member.role == Role::Initializer)
                    .all(|member| {
                        let effects = &member.effects;
                        effects.complete()
                            && !effects.reflective()
                            && !effects.may_call("craftRemainder")
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{LaunchMixinDecisions, PackScan, Selection};
    use std::collections::BTreeMap;

    const LEVEL: &str = "net/minecraft/world/level/Level";

    /// A class whose constant pool holds `texts`, all the scan reads of most classes.
    fn class(texts: &[&str]) -> Vec<u8> {
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 69];
        class.extend(u16::try_from(texts.len() + 1).unwrap().to_be_bytes());
        for text in texts {
            class.push(1);
            class.extend(u16::try_from(text.len()).unwrap().to_be_bytes());
            class.extend(text.as_bytes());
        }
        class
    }

    fn pack(texts: &[&str]) -> PackScan {
        let mut scan = PackScan::new([]);
        scan.add("demo/Mod.class", &class(texts));
        scan
    }

    /// One selected Mixin of a test launch.
    struct Row<'a> {
        name: &'a str,
        target: &'a str,
        body: &'a str,
        certain: bool,
    }

    fn other<'a>(name: &'a str, target: &'a str, body: &'a str) -> Row<'a> {
        Row {
            name,
            target,
            body,
            certain: true,
        }
    }

    /// The selection of `rows`, compiled, after a scan of `scan`. `None` without a javac.
    fn selection(rows: &[Row<'_>], scan: &PackScan) -> Option<Selection> {
        let sources: Vec<(String, String)> = rows
            .iter()
            .map(|row| {
                let (package, simple) = row.name.rsplit_once('/').unwrap();
                let source = format!(
                    "package {}; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.gen.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     @Mixin(targets = \"{}\") public abstract class {simple} {{ {} }}",
                    package.replace('/', "."),
                    row.target.replace('/', "."),
                    row.body
                );
                (format!("{}.java", row.name), source)
            })
            .collect();
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .chain([(
                "net/minecraft/world/item/Item.java",
                "package net.minecraft.world.item; public class Item {}",
            )])
            .collect();
        let classes: BTreeMap<String, ClassFile> = javac("potion-remainder", &sources)?
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let selected = rows
            .iter()
            .map(|row| (row.name.to_owned(), [row.target.to_owned()].into()))
            .collect();
        let mut selection = Selection::build(&selected, vec![], &|name| classes.get(name));
        let _ = selection.prove_bootstrap(scan);
        Some(selection)
    }

    fn launched(rows: &[Row<'_>], selection: Selection) -> StdHost {
        let decisions: Vec<String> = rows
            .iter()
            .map(|row| format!("{}\t{}\t{}", row.name, u8::from(row.certain), row.target))
            .collect();
        let mut host = StdHost::new();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&decisions).unwrap());
        host.install_game_mixins(GameMixins::Selected(selection.into()));
        host
    }

    fn kept(rows: &[Row<'_>], scan: &PackScan) -> Option<bool> {
        Some(launched(rows, selection(rows, scan)?).potion_remainder_kept())
    }

    #[test]
    fn any_class_that_can_store_the_remainder_ends_the_proof() {
        for texts in [
            &["craftingRemainingItem"][..],
            &["craftingRemainingItem:Lnet/minecraft/world/item/ItemStackTemplate;"],
            &[
                "Lnet/minecraft/world/item/Item;craftingRemainingItem:Lnet/minecraft/world/item/ItemStackTemplate;",
            ],
            &["setCraftingRemainingItem"],
            &["demo$setCraftingRemainingItem"],
            &["net.minecraft.world.item.Items", "POTION"],
            &[ITEMS, "POTION", "java/lang/reflect/Field"],
            &[ITEMS, "POTION", "java/lang/invoke/MethodHandles$Lookup"],
            &[ITEMS, "POTION", "java/lang/invoke/VarHandle"],
            &[ITEMS, "POTION", "sun/misc/Unsafe"],
            // Not a class this can read, so its code may store the field.
            &[ITEMS, "POTION"],
            // An unreadable class can name an inherited field through a subclass.
            &["POTION", "java/lang/reflect/Field"],
        ] {
            let why = pack(texts).potion_remainder_unwritten().unwrap_err();
            assert!(why.contains("demo/Mod"), "{texts:?}: {why}");
        }
        for texts in [
            &["getCraftingRemainder"][..],
            &["getCraftingRemainingItem"],
            &["craftRemainder"],
            &[TEMPLATE],
            &[ITEMS],
        ] {
            pack(texts).potion_remainder_unwritten().unwrap();
        }
        // One worker's find survives the join. An unread or empty pack proves nothing.
        let mut whole = pack(&["demo"]);
        whole.merge(pack(&["craftingRemainingItem"]));
        assert!(whole.potion_remainder_unwritten().is_err());
        assert!(PackScan::new([]).potion_remainder_unwritten().is_err());
        let mut unread = pack(&["demo"]);
        unread.fail("a jar".into());
        assert!(unread.potion_remainder_unwritten().is_err());
    }

    #[test]
    fn only_a_store_of_the_potion_field_counts() {
        let Some(classes) = javac(
            "potion-remainder-store",
            &[
                (
                    "net/minecraft/world/item/Items.java",
                    "package net.minecraft.world.item; \
                     public class Items { public static Item POTION; public static Object BOWL; }",
                ),
                (
                    "net/minecraft/world/item/Item.java",
                    "package net.minecraft.world.item; public class Item {}",
                ),
                (
                    "demo/Derived.java",
                    "package demo; public class Derived extends net.minecraft.world.item.Items { static void set() { Derived.POTION = null; } }",
                ),
                (
                    "demo/Reads.java",
                    "package demo; import net.minecraft.world.item.Items; class Reads { \
                     static Object POTION; static void run() { POTION = Items.POTION; Items.BOWL = null; } }",
                ),
                (
                    "demo/Stores.java",
                    "package demo; import net.minecraft.world.item.Items; class Stores { \
                     static void run() { Items.POTION = null; } }",
                ),
                (
                    "demo/VarHandleStore.java",
                    "package demo; import java.lang.invoke.*; import net.minecraft.world.item.Items; \
                     class VarHandleStore { static void run() throws Throwable { \
                       VarHandle vh = MethodHandles.privateLookupIn(Items.class, MethodHandles.lookup()) \
                         .findStaticVarHandle(Items.class, \"POTION\", net.minecraft.world.item.Item.class); \
                       vh.set((Object) null); } }",
                ),
            ],
        ) else {
            return;
        };
        let scan = |name: &str| {
            let mut scan = PackScan::new([]);
            scan.add(name, &classes[name]);
            scan.potion_remainder_unwritten()
        };
        scan("demo/Reads").unwrap();
        assert!(scan("demo/Stores").is_err());
        assert!(scan("demo/Derived").is_err());
        assert!(scan("demo/VarHandleStore").is_err());
    }

    #[test]
    fn clean_pack_without_accessor_is_kept_and_accessor_is_counted() {
        let clean = pack(&["demo"]);
        let Some(answer) = kept(&[], &clean) else {
            return;
        };
        assert!(answer);
        assert!(!selection(&[], &clean).unwrap().needs_remainder_scan());
        let acc = other(
            "demo/ItemAccessor",
            ITEM_CLASS,
            "@Mutable @Accessor(\"craftingRemainingItem\") abstract void setRem(Object v);",
        );
        assert!(selection(&[acc], &clean).unwrap().needs_remainder_scan());
        assert_eq!(
            kept(
                &[other(
                    "demo/ItemAccessor",
                    ITEM_CLASS,
                    "@Mutable @Accessor(\"craftingRemainingItem\") abstract void setRem(Object v);",
                )],
                &clean,
            ),
            Some(false)
        );
        assert_eq!(kept(&[], &pack(&["craftingRemainingItem"])), Some(false));
        assert_eq!(kept(&[], &PackScan::new([])), Some(false));
        let mut host = StdHost::new();
        assert!(!host.potion_remainder_kept());
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.potion_remainder_kept());
        for owner in [ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEMS, POTION_ITEM] {
            let mut selection = selection(&[], &clean).unwrap();
            selection.mark_incomplete(&[owner.to_owned()].into());
            assert!(!launched(&[], selection).potion_remainder_kept(), "{owner}");
        }
        let mut host = launched(&[], selection(&[], &clean).unwrap());
        assert!(host.potion_remainder_kept());
        host.note_late_selection();
        assert!(!host.potion_remainder_kept());
        let cold = selection(&[], &clean).unwrap();
        let warm = Selection::from_bytes(&cold.to_bytes()).unwrap();
        assert!(warm.potion_remainder_unwritten);
        assert!(launched(&[], warm).potion_remainder_kept());
    }

    /// Each Mixin that may come between the builder and the field ends the proof.
    #[test]
    fn a_mixin_on_the_way_ends_the_proof() {
        let clean = pack(&["demo"]);
        let inject = |method: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\")) \
                 private void h(CallbackInfo ci) {{}}"
            )
        };
        let setter = |field: &str| format!("@Accessor(\"{field}\") abstract void demo(Object v);");
        let mut cases: Vec<(&str, String, bool)> = METHODS
            .iter()
            .map(|(owner, name, _)| (*owner, inject(name), false))
            .collect();
        cases.extend([
            (ITEM_CLASS, inject("<init>"), false),
            (ITEM_CLASS, setter(FIELD), false),
            (ITEM_PROPERTIES_CLASS, setter(FIELD), false),
            (ITEMS, setter("POTION"), false),
            (ITEMS, "@Shadow static net.minecraft.world.item.Item POTION; static { POTION = null; }".into(), false),
            (ITEMS, r#"@Shadow static net.minecraft.world.item.Item POTION; @Inject(method="other",at=@At("HEAD")) private static void change(CallbackInfo ci) { POTION = null; }"#.into(), false),
            (ITEMS, "private static net.minecraft.world.item.Item own; static { own = null; }".into(), true),
            (
                ITEM_PROPERTIES_CLASS,
                "Object own = make(); @Shadow abstract Object craftRemainder(Object o); \
                 private Object make() { return craftRemainder(null); }"
                    .to_owned(),
                false,
            ),
            (ITEM_PROPERTIES_CLASS, "Object own = null;".to_owned(), true),
            (ITEM_PROPERTIES_CLASS, inject("rarity"), true),
            (ITEM_CLASS, inject("useOn"), true),
            (ITEM_CLASS, setter("descriptionId"), true),
            (POTION_ITEM, inject("useOn"), true),
            (LEVEL, inject("<init>"), true),
        ]);
        for (target, body, want) in cases {
            let rows = [other("demo/Edit", target, &body)];
            let Some(answer) = kept(&rows, &clean) else {
                return;
            };
            assert_eq!(answer, want, "{target} {body}");
        }
    }

    #[test]
    fn a_state_access_ends_the_answer() {
        let clean = pack(&["demo"]);
        let Some(selection) = selection(&[], &clean) else {
            return;
        };
        let mut host = launched(&[], selection);
        assert!(host.potion_remainder_known());
        host.note_state_access(&crate::runtime::MethodRef {
            owner: ITEM_CLASS.into(),
            name: FIELD.into(),
            descriptor: TEMPLATE.into(),
        });
        assert!(!host.potion_remainder_known());
    }

    /// A refused access to an unwoven game interface on `Item` ends the answer.
    #[test]
    fn a_refused_use_of_the_accessor_ends_the_answer() {
        let clean = pack(&["demo"]);
        let Some(sel) = selection(&[], &clean) else {
            return;
        };
        let mut host = launched(&[], sel);
        assert!(host.potion_remainder_known());
        host.note_refused_access(
            "unwoven game interface: mod=demo mixin=demo.ItemAccessor \
             target=net.minecraft.world.item.Item observation=demo/Other",
        );
        assert!(!host.potion_remainder_known());
    }

    /// Verify against the 26.3 server/client jar that only `Item` and `Item$Properties` name
    /// `craftingRemainingItem`.
    #[test]
    #[ignore = "requires DECAF_VANILLA_JAR, the 26.3 server or client jar"]
    fn the_real_game_classes_are_the_ones_that_were_read() {
        let path = std::env::var_os("DECAF_VANILLA_JAR").unwrap();
        let raw_bytes = std::fs::read(&path).unwrap();
        let inner_bytes = {
            let mut outer = zip::ZipArchive::new(std::io::Cursor::new(&raw_bytes)).unwrap();
            if let Ok(mut nested) = outer.by_name("META-INF/versions/26.3/server-26.3.jar") {
                let mut buf = Vec::new();
                std::io::Read::read_to_end(&mut nested, &mut buf).unwrap();
                buf
            } else {
                raw_bytes
            }
        };
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(inner_bytes)).unwrap();
        let mut named = Vec::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let Some(name) = name.strip_suffix(".class") else {
                continue;
            };
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            if bytes
                .windows(FIELD.len())
                .any(|part| part == FIELD.as_bytes())
            {
                named.push(name.to_owned());
            }
        }
        named.sort();
        assert_eq!(named, [ITEM_CLASS, ITEM_PROPERTIES_CLASS]);
    }
}
