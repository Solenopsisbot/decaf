//! Whether `Items.POTION.craftingRemainingItem` still holds the `null` 26.3 gives it when BCLib's
//! `main` asks through its accessor Mixin.
//!
//! From javap of 26.3: `Items.<clinit>` makes the potion (bci 17417..17463) from a new
//! `Item$Properties`, `stacksTo(1)`, two `component` calls and `usingConvertsTo(GLASS_BOTTLE)`,
//! then `registerItem(ResourceKey, Function, Item$Properties)`, which calls `setId` and
//! `PotionItem::new`. The builder's constructor does not store its `craftingRemainingItem`; only
//! `craftRemainder` does, which none of these calls (`usingConvertsTo` sets the `use_remainder`
//! component). `PotionItem.<init>` only calls `Item.<init>`, the one method that stores the
//! item's private final field: a copy of the builder's. No other game class names either field.
//!
//! So the field is `null` until the accessor's own setter runs, once all of this holds
//! ([`StdHost::potion_remainder_kept`]):
//!
//! - BCLib's `ItemAccessor` is the file that was read, by SHA-256, and certainly applied to `Item`;
//! - no Mixin that may apply has code in a method that holds the potion's builder ([`METHODS`]),
//!   can store one of the fields, or runs in `Item.<init>`, but for the handlers
//!   `item_constructors.rs` pins with every class they run. Of those, Fabric API's copies the
//!   equipment slot and damage handler, Architectury's puts the item in a creative tab, and Core
//!   Lib's decides only whether `DataComponentInitializers.add` is called;
//! - every class of the pack that can store the item's field by name, or put another item in
//!   `Items.POTION`, is one that was read ([`Names`], [`READ`]), and none does before BCLib's call.
//!
//! The last one does not ask what ran: an entrypoint that Decaf refused goes on in the game, so
//! its remaining code is judged like any other. `Items.POTION` needs the question because
//! SuperMartijn642's Core Lib opens every field of `Items` with its access widener and replaces the
//! ones whose id a mod registers again.
//!
//! This says what the field held before BCLib's own calls. A caller that lets the setter run must
//! keep the value it stored, for the getter and for every other reader of the field.
//!
//! What the scan does not see is what [`crate::runtime::array_alias`] names: other reflection that lists
//! members, names built at run time, `Unsafe`, JNI and generated classes.
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::mixin_handlers::Role;
use crate::runtime::{
    ClassFile, GameMixins, Host, ITEM_CLASS, ITEM_PROPERTIES_CLASS, StdHost, graph_mixins::digest,
};

const ITEMS: &str = "net/minecraft/world/item/Items";
const POTION_ITEM: &str = "net/minecraft/world/item/PotionItem";
const FIELD: &str = "craftingRemainingItem";
const TEMPLATE: &str = "Lnet/minecraft/world/item/ItemStackTemplate;";
const ITEM: &str = "Lnet/minecraft/world/item/Item;";

/// BCLib 26.302.2: a getter and a setter of the field, both `@Mutable`.
const ACCESSOR: (&str, &str) = (
    "org/betterx/bclib/mixin/common/ItemAccessor",
    "134ec3375de14664abdb5ebadfd21ec55584468acba443efcf5ddfbf57836631",
);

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

/// The classes [`Names`] finds in the pinned pack, each read with javap.
const READ: [(&str, &str); 28] = [
    // The accessor, and BCLib's `main`: its one getter call, then its one setter call.
    (ACCESSOR.0, ACCESSOR.1),
    (
        "org/betterx/bclib/BCLib",
        "bb0d505efd55470613ba9d7084af89f67fde5e84b552eb1b3492f84e10a36827",
    ),
    // Kiwi 26.3.2: a record's own component of that name, given to a new item's builder.
    (
        "snownee/kiwi/customization/item/loader/ItemDefinitionProperties$PartialVanillaProperties",
        "44773c42b1d17c05cf21602ace86b6ea6f955262f77ae05e2b650a74563d3671",
    ),
    (
        "snownee/kiwi/customization/item/loader/KItemDefinition",
        "d489b28be2720a8b4a30d62e70c04d5a402349d90a295ce8c14002473a66ee7f",
    ),
    // Core Lib 1.1.27, down to `FormationsDev`. Its own builder has a field of that name.
    (
        "com/supermartijn642/core/item/ItemProperties",
        "fc78627cd050dfaf25ff77ce584b6cb429a2d10bb817548117cc9bf0db69f4cf",
    ),
    // Registers entries of its own namespace, none an item.
    (
        "com/supermartijn642/core/CoreLib",
        "329aa3c53ce7bd04b914cbb57c0821b611365a9b65d21faea36873fffcfcc88c",
    ),
    // These four never call a registry's `register`.
    (
        "com/supermartijn642/core/data/recipe/ConditionalRecipeSerializer",
        "4f8a37e07f4e0eae72db42a9e92c764b740133faf3e15fb1dd59de5dbcdc457f",
    ),
    (
        "com/supermartijn642/core/generator/standard/CoreLibAccessWidenerGenerator",
        "f8d38dde263f255c7b01e529992b3cf9e0cc023e91b4a606dde4557a6d0b6f90",
    ),
    (
        "com/supermartijn642/core/registry/ClientRegistrationHandler",
        "6c2decfc37b901fe7a80c54d7817336cb95fe0040aa3389c1faab277ced35626",
    ),
    (
        "com/supermartijn642/core/registry/RegistryEntryAcceptor$Handler",
        "5233c32f84182be168b1014b689fbcecb239433a451d0d6674d986ef589a3182",
    ),
    // The override itself: only for an id its caller names. `Names` looks for every caller.
    (
        "com/supermartijn642/core/registry/RegistrationHandler",
        "df550fd1069d60ea70ce9394cd4ea394ee027d6854592af92f5e071ef8646fd4",
    ),
    (
        "com/supermartijn642/core/registry/RegistrationHandler$Helper",
        "064f168aa5ea5181f6a95646176264a4ae21871876c9fea83010875912ba81a5",
    ),
    (
        "com/supermartijn642/core/registry/Registries",
        "8ecafaf2eeb414664452eec9cb4adb86ffe135ba74d5fbc11830c5a47983a0ec",
    ),
    (
        "com/supermartijn642/core/registry/Registries$1",
        "85ea5aebaf689766f7e595dcc17fbfaf53e03fd9b95710de1725a1e05ffe96f8",
    ),
    (
        "com/supermartijn642/core/registry/Registries$2",
        "9f04a1d062435052225a3ba3a7e6173155279684e846fb244d19900617df0b2d",
    ),
    (
        "com/supermartijn642/core/registry/Registries$MapBackedRegistry",
        "e491a159079f4b672c7bf1cdb27565157b9007fe107616588e649c314ff7063e",
    ),
    (
        "com/supermartijn642/core/registry/Registries$Registry",
        "933a7a22d9a41cab720c51bdfe6321061121d272c01327a8205c27b64e45b1a3",
    ),
    (
        "com/supermartijn642/core/registry/Registries$ResourceConditionRegistry",
        "b9318fe8b8a56088d533bc6c85dfa9e8262e73d47b6041880c3bdeafc4cd76ab",
    ),
    (
        "com/supermartijn642/core/registry/Registries$VanillaRegistryWrapper",
        "5b0ae1f0d0defe7978ff0acec4066067712f63aa77af1a7cf543dfe515a35070",
    ),
    (
        "com/supermartijn642/core/registry/RegistryOverrideHandlers",
        "f185b1ec29ba045812d25025678706aff29e6d4a3a87f59cfa097211251708f1",
    ),
    // Formations 1.0.4: `formations:template_editor`.
    (
        "com/supermartijn642/formations/FormationsDev",
        "5862f68e3eadf4dfc742ceea834bd83bda1285711e34e277130516edb64bd814",
    ),
    // Rechiseled 1.2.6a: items of the namespace a registration was made for. The one call that
    // makes one gives `rechiseled`.
    (
        "com/supermartijn642/rechiseled/Rechiseled",
        "551a289443c7159c21d1e971e2800e3cf5895541fb191b23e74b9d1401022ca2",
    ),
    (
        "com/supermartijn642/rechiseled/RechiseledBlocks",
        "95bc38d858c29ba42837227150be7952785e5553f3c7d6ba2a750c33e42b6dc3",
    ),
    (
        "com/supermartijn642/rechiseled/RechiseledChiselingRecipes",
        "96c0dc0f42305baeeb695d97a50d25e56716e84bae0376ae9e0c0d99993ce05e",
    ),
    (
        "com/supermartijn642/rechiseled/api/registration/RechiseledRegistration",
        "73dcb73b7b92f6f93cf78da6cf8f275458f433823e67cb05beaa15496e918f96",
    ),
    (
        "com/supermartijn642/rechiseled/registration/RechiseledBlockBuilderImpl",
        "a4ef3b3226324659c906b1d663fa7e1811b6c8b42b169bd161e36794e70469a6",
    ),
    (
        "com/supermartijn642/rechiseled/registration/RechiseledCommonBlockBuilderImpl",
        "51d0d4d327b38213b47e75b2ffc870c3b2cbb8e3d3568b3aa632a3c4cb5e92ed",
    ),
    (
        "com/supermartijn642/rechiseled/registration/RechiseledRegistrationImpl",
        "619612ca7ab310d20f8fee29359fbda109538ac1671ada54a8f42686b4624c5a",
    ),
];

/// Feed what this module pins into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"potion-remainder-v1");
    for (name, hex) in READ {
        sink(name.as_bytes());
        sink(hex.as_bytes());
    }
}

/// What the constant pool of one class names, for [`crate::runtime::PackScan`].
#[derive(Default)]
pub(crate) struct Names {
    /// The field, or a setter `@Accessor` finds it by, under any owner.
    remainder: bool,
    potion: bool,
    items: bool,
    /// The name `Class.forName` takes, or reflection on a field.
    reflection: bool,
    /// Core Lib's item override, or a class that hands out its registration methods.
    handler: bool,
    registry: bool,
    register: bool,
    rechiseled: bool,
    get: bool,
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
            b"java/lang/reflect/Field" => self.reflection = true,
            b"registerItemOverride" => self.handler = true,
            b"register" => self.register = true,
            b"get" => self.get = true,
            _ => {
                let field = FIELD.as_bytes();
                self.remainder |= text.starts_with(field)
                    || text.ends_with(field)
                    || text.ends_with(b"setCraftingRemainingItem")
                    // A selector that gives the field's type.
                    || text.ends_with(b"/ItemStackTemplate;")
                        && text.windows(field.len()).any(|part| part == field);
                self.supermartijn(text);
            }
        }
    }

    /// A class reference, or the name `Class.forName` takes.
    fn supermartijn(&mut self, text: &[u8]) {
        let Some(rest) = text
            .strip_prefix(b"com/supermartijn642/")
            .or_else(|| text.strip_prefix(b"com.supermartijn642."))
        else {
            return;
        };
        let rest: Vec<u8> = rest
            .iter()
            .map(|&b| if b == b'.' { b'/' } else { b })
            .collect();
        match &rest[..] {
            b"core/registry/RegistrationHandler"
            | b"core/registry/RegistrationHandler$Helper"
            | b"core/registry/RegistryOverrideHandlers" => self.handler = true,
            b"rechiseled/api/registration/RechiseledRegistration" => self.rechiseled = true,
            other => self.registry |= other.starts_with(b"core/registry/Registries"),
        }
    }

    /// Whether the class `bytes` with these names may store the potion's remainder, or another
    /// item in `Items.POTION`.
    pub(crate) fn may_write(&self, bytes: &[u8]) -> bool {
        self.may_write_beside(bytes, &READ)
    }

    fn may_write_beside(&self, bytes: &[u8], known: &[(&str, &str)]) -> bool {
        let named = self.remainder
            || self.handler
            || self.registry && self.register
            || self.rechiseled && self.get
            || self.potion && (self.items && self.reflection || stores_potion(bytes));
        if !named {
            return false;
        }
        let found = Some(sha256(bytes));
        !known.iter().any(|(_, hex)| digest(hex) == found)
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
    /// A launch with the remainder accessor needs a writer audit even if there are
    /// no array accessors, watched plugin methods or graph classes to scan.
    /// This only requests the scan. The result still needs the full proof below.
    pub fn needs_remainder_scan(&self) -> bool {
        self.on(ITEM_CLASS)
            .iter()
            .any(|m| m.summary.mixin == ACCESSOR.0)
    }
}

impl StdHost {
    /// Whether `Items.POTION` is 26.3's own potion, its `craftingRemainingItem` was `null` when
    /// BCLib's `main` first asked, and BCLib's `ItemAccessor` is what reads and stores it there
    /// (module docs). `false` says only that it is not known.
    pub fn potion_remainder_kept(&self) -> bool {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let accessor = |mixin: &str| {
            let (name, hex) = ACCESSOR;
            name == mixin && digest(hex).is_some_and(|digest| self.launch_mixin_is(name, &digest))
        };
        // By the files in the mods' own jars, which real Fabric weaves: Fabric API's Mixin has a
        // Decaf shim of its name on the parent class path.
        let constructor = |mixin: &str| self.item_constructor_pinned(ITEM_CLASS, mixin);
        // Every Mixin that may apply to the four classes is listed.
        let listed = [ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEMS, POTION_ITEM]
            .iter()
            .all(|owner| self.possible_mixins(owner).is_some());
        let applied = self.launch_mixin_decisions().is_some_and(|launch| {
            launch
                .mixins_targeting(ITEM_CLASS)
                .iter()
                .any(|(mixin, certain)| *certain && accessor(mixin))
        }) && selection
            .on(ITEM_CLASS)
            .iter()
            .any(|m| accessor(&m.summary.mixin) && m.summary.opaque.is_none());
        !self.is_neoforge_game_classes()
            && selection.potion_remainder_unwritten
            && listed
            && applied
            && METHODS.iter().all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &|_| false)
            })
            && self.game_method_untouched(
                ITEM_CLASS,
                "<init>",
                "(Lnet/minecraft/world/item/Item$Properties;)V",
                &constructor,
            )
            && self.game_field_untouched_beside(ITEM_CLASS, FIELD, TEMPLATE, &accessor)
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
                        member.walked.read().is_ok_and(|effects| {
                            !effects.calls.iter().any(|c| c.name == "craftRemainder")
                        })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, MixinInterfaces};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{LaunchMixinDecisions, PackScan, Selection};
    use std::collections::BTreeMap;

    const LEVEL: &str = "net/minecraft/world/level/Level";
    const ACCESSOR_BODY: &str = "@Mutable @Accessor(\"craftingRemainingItem\") \
         abstract Object bcl_craftingRemainingItem(); \
         @Mutable @Accessor(\"craftingRemainingItem\") \
         abstract void bcl_setCraftingRemainingItem(Object value);";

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
        /// The digest the launch has for its file.
        digest: Option<&'a str>,
        certain: bool,
    }

    fn accessor() -> Row<'static> {
        Row {
            name: ACCESSOR.0,
            target: ITEM_CLASS,
            body: ACCESSOR_BODY,
            digest: Some(ACCESSOR.1),
            certain: true,
        }
    }

    fn other<'a>(name: &'a str, target: &'a str, body: &'a str) -> Row<'a> {
        Row {
            name,
            target,
            body,
            digest: None,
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
        let mut selection = Selection::build(&selected, vec![], &|name| classes.get(name))
            .with_empty_field_stores();
        let mut launch = LaunchClasses::default();
        for row in rows {
            if let Some(hex) = row.digest {
                let edges = MixinInterfaces {
                    is_interface: false,
                    accessor: false,
                    declared: vec![],
                    soft: vec![],
                };
                launch
                    .mixins
                    .insert(row.name.to_owned(), (digest(hex).unwrap(), edges));
            }
        }
        selection.launch_classes = Some(launch);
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
    fn any_class_that_can_store_the_remainder_and_was_not_read_ends_the_proof() {
        const HANDLER: &str = "com/supermartijn642/core/registry/RegistrationHandler";
        const REGISTRY: &str = "com/supermartijn642/core/registry/Registries$Registry";
        const RECHISELED: &str =
            "com/supermartijn642/rechiseled/api/registration/RechiseledRegistration";
        for texts in [
            &["craftingRemainingItem"][..],
            &["craftingRemainingItem:Lnet/minecraft/world/item/ItemStackTemplate;"],
            &[
                "Lnet/minecraft/world/item/Item;craftingRemainingItem:Lnet/minecraft/world/item/ItemStackTemplate;",
            ],
            // BCLib's own setter, called by another class.
            &["bcl_setCraftingRemainingItem"],
            // `@Accessor` without a value.
            &["setCraftingRemainingItem"],
            &["demo$setCraftingRemainingItem"],
            &["registerItemOverride"],
            &[HANDLER],
            &["com.supermartijn642.core.registry.RegistrationHandler"],
            &["com/supermartijn642/core/registry/RegistryOverrideHandlers"],
            &[REGISTRY, "register"],
            &[RECHISELED, "get"],
            &["net.minecraft.world.item.Items", "POTION"],
            &[ITEMS, "POTION", "java/lang/reflect/Field"],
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
            // Another mod's own getter.
            &["getCraftingRemainingItem"],
            // A builder's method: the potion's builder is out of reach.
            &["craftRemainder"],
            &[TEMPLATE],
            &[ITEMS],
            &["register", "get"],
            &[REGISTRY],
            &[RECHISELED],
        ] {
            pack(texts).potion_remainder_unwritten().unwrap();
        }
        // Only the very file that was read is excused.
        let bytes = class(&["craftingRemainingItem"]);
        let mut names = Names::default();
        names.text(b"craftingRemainingItem");
        let hex: String = sha256(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        assert!(names.may_write(&bytes));
        assert!(!names.may_write_beside(&bytes, &[("demo/Mod", hex.as_str())]));
        let changed = class(&["craftingRemainingItem", "x"]);
        assert!(names.may_write_beside(&changed, &[("demo/Mod", hex.as_str())]));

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
    }

    #[test]
    fn the_pins_are_whole_and_distinct() {
        let mut seen = std::collections::BTreeSet::new();
        for (name, hex) in READ {
            assert!(digest(hex).is_some(), "{name}");
            assert!(seen.insert(hex), "{name}");
        }
    }

    #[test]
    fn the_remainder_needs_the_read_accessor_certainly_applied_and_a_clean_scan() {
        let clean = pack(&["demo"]);
        let Some(answer) = kept(&[accessor()], &clean) else {
            return;
        };
        assert!(answer);
        assert!(
            selection(&[accessor()], &clean)
                .unwrap()
                .needs_remainder_scan()
        );
        assert!(!selection(&[], &clean).unwrap().needs_remainder_scan());
        let refused = |row: Row<'_>| assert_eq!(kept(&[row], &clean), Some(false));
        refused(Row {
            digest: Some(READ[1].1),
            ..accessor()
        });
        refused(Row {
            digest: None,
            ..accessor()
        });
        refused(Row {
            certain: false,
            ..accessor()
        });
        refused(Row {
            target: LEVEL,
            ..accessor()
        });
        assert_eq!(
            kept(&[accessor()], &pack(&["craftingRemainingItem"])),
            Some(false)
        );
        assert_eq!(kept(&[accessor()], &PackScan::new([])), Some(false));
        // No selection, one not read yet, one that may lack a Mixin and one that changed.
        let mut host = StdHost::new();
        assert!(!host.potion_remainder_kept());
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.potion_remainder_kept());
        for owner in [ITEM_CLASS, ITEM_PROPERTIES_CLASS, ITEMS, POTION_ITEM] {
            let mut selection = selection(&[accessor()], &clean).unwrap();
            selection.mark_incomplete(&[owner.to_owned()].into());
            assert!(
                !launched(&[accessor()], selection).potion_remainder_kept(),
                "{owner}"
            );
        }
        let mut host = launched(&[accessor()], selection(&[accessor()], &clean).unwrap());
        assert!(host.potion_remainder_kept());
        host.note_late_selection();
        assert!(!host.potion_remainder_kept());
        // The answer is the same from the persistent cache.
        let cold = selection(&[accessor()], &clean).unwrap();
        let mut warm = Selection::from_bytes(&cold.to_bytes()).unwrap();
        assert!(warm.potion_remainder_unwritten);
        warm.launch_classes = cold.launch_classes;
        assert!(launched(&[accessor()], warm).potion_remainder_kept());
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
            let rows = [accessor(), other("demo/Edit", target, &body)];
            let Some(answer) = kept(&rows, &clean) else {
                return;
            };
            assert_eq!(answer, want, "{target} {body}");
        }
    }

    /// The verdict on a constructor handler is that of `item_constructors.rs`, which read its files
    /// and those of what it runs. Its name alone, or the digest of its own file, is not enough.
    #[test]
    fn a_constructor_mixin_passes_only_as_a_pin() {
        let clean = pack(&["demo"]);
        let name = "dev/architectury/mixin/inject/MixinItem";
        let body = "@Inject(method = \"<init>\", at = @At(\"RETURN\")) \
                    private void h(CallbackInfo ci) {}";
        let rows = [
            accessor(),
            Row {
                digest: Some("b396a1d29a04b059969994151079ec8884d187d367cbc6459e328a3eb972b957"),
                ..other(name, ITEM_CLASS, body)
            },
        ];
        let Some(unpinned) = selection(&rows, &clean) else {
            return;
        };
        assert!(!launched(&rows, unpinned).potion_remainder_kept());
        let mut pinned = selection(&rows, &clean).unwrap();
        pinned.replace_mixins(|_, mixin| {
            (mixin.summary.mixin == name).then(|| {
                let mut mixin = (**mixin).clone();
                mixin.item_constructor_pinned = true;
                mixin.into()
            })
        });
        let mut host = launched(&rows, pinned);
        assert!(host.potion_remainder_kept());
        assert!(host.potion_remainder_known());
        // The answer ends with an access that may have stored the field.
        host.note_state_access(&crate::runtime::MethodRef {
            owner: ITEM_CLASS.into(),
            name: FIELD.into(),
            descriptor: TEMPLATE.into(),
        });
        assert!(!host.potion_remainder_known());
    }

    /// A refused use of BCLib's accessor by another class is a write the game makes.
    #[test]
    fn a_refused_use_of_the_accessor_ends_the_answer() {
        let clean = pack(&["demo"]);
        let Some(selection) = selection(&[accessor()], &clean) else {
            return;
        };
        let mut host = launched(&[accessor()], selection);
        assert!(host.potion_remainder_known());
        host.note_refused_access(
            "unwoven game interface: mod=bclib mixin=org.betterx.bclib.mixin.common.ItemAccessor \
             target=net.minecraft.world.item.Item observation=demo/Other",
        );
        assert!(!host.potion_remainder_known());
    }

    /// The four classes the module docs describe, and that no other game class names the field.
    #[test]
    #[ignore = "requires DECAF_VANILLA_JAR, the 26.3 client jar"]
    fn the_real_game_classes_are_the_ones_that_were_read() {
        let path = std::env::var_os("DECAF_VANILLA_JAR").unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let read = [
            (
                ITEM_CLASS,
                "867aecf8c2f0ba85c51ca7100835b6a980dff24c176a2dd6ab3780605c24b9e6",
            ),
            (
                ITEM_PROPERTIES_CLASS,
                "da3706f036ed1d53ebf16c3dc1bb926092c57d68c6a1a6cf5565db58804dab8d",
            ),
            (
                ITEMS,
                "cf7c261ee18d6bb55af7da16adc51fbbb7994fa09f9f8f13bec2d159bb9c9a37",
            ),
            (
                POTION_ITEM,
                "f82c90783d8aff403ec7001b8844633644a3f4316f476a42ad3d54ca580504ed",
            ),
        ];
        let (mut pinned, mut named) = (0, Vec::new());
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let Some(name) = name.strip_suffix(".class") else {
                continue;
            };
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            if let Some((_, hex)) = read.iter().find(|(class, _)| *class == name) {
                assert_eq!(digest(hex), Some(sha256(&bytes)), "{name}");
                pinned += 1;
            }
            if bytes
                .windows(FIELD.len())
                .any(|part| part == FIELD.as_bytes())
            {
                named.push(name.to_owned());
            }
        }
        named.sort();
        assert_eq!(pinned, read.len());
        assert_eq!(named, [ITEM_CLASS, ITEM_PROPERTIES_CLASS]);
    }
}
