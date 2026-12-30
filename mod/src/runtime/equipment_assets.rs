//! Vanilla 26.3's `EquipmentAssets.createId(String)`.
//!
//! The interface method is `ResourceKey.create(ROOT_ID, Identifier.withDefaultNamespace(name))`,
//! so a mod's own name lands in `minecraft`, a name with a bad character throws what
//! `withDefaultNamespace` throws, and a vanilla name gives back the constant's own key
//! (`vanilla_registry_keys`). The calls below are the host's own answers for those three members.
//!
//! Calling it initializes the interface. That makes the 45 vanilla keys and reads `DyeColor`,
//! nothing a mod can see beyond the keys themselves.

use super::*;
use crate::runtime::vanilla_registry_keys::EQUIPMENT_ASSETS;

const CREATE_ID: &str = "createId";
const CREATE_ID_DESC: &str = "(Ljava/lang/String;)Lnet/minecraft/resources/ResourceKey;";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";

impl StdHost {
    /// `EquipmentAssets.createId(name)` while no selected game Mixin may change the method or
    /// `ROOT_ID`; `None` for every other call, and for this one otherwise, which then counts.
    pub(super) fn equipment_asset_static(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if r.owner != EQUIPMENT_ASSETS || r.name != CREATE_ID || r.descriptor != CREATE_ID_DESC {
            return None;
        }
        let [name] = args else {
            return None;
        };
        if self.is_neoforge_game_classes()
            || !self.game_method_exact(EQUIPMENT_ASSETS, CREATE_ID, CREATE_ID_DESC)
            || !self.game_static_exact(EQUIPMENT_ASSETS, "ROOT_ID", KEY)
        {
            return None;
        }
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let root = member(EQUIPMENT_ASSETS, "ROOT_ID", KEY);
        let identifier = member(
            "net/minecraft/resources/Identifier",
            "withDefaultNamespace",
            "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
        );
        let create = member(
            "net/minecraft/resources/ResourceKey",
            "create",
            hotspot_api::RESOURCE_KEY_CREATE,
        );
        Some(self.get_static(&root).and_then(|root| {
            let id = self.invoke(&identifier, std::slice::from_ref(name))?;
            self.invoke(&create, &[root, id])
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, Selection};
    use std::collections::{BTreeMap, BTreeSet};

    const REGISTRY: &str = "minecraft:equipment_asset";

    fn create_id() -> MethodRef {
        MethodRef {
            owner: EQUIPMENT_ASSETS.into(),
            name: CREATE_ID.into(),
            descriptor: CREATE_ID_DESC.into(),
        }
    }

    fn text(name: &str) -> Value {
        Value::Ref(Some(name.to_owned()))
    }

    fn field(host: &mut StdHost, name: &str) -> Value {
        host.get_static(&MethodRef {
            owner: EQUIPMENT_ASSETS.into(),
            name: name.into(),
            descriptor: KEY.into(),
        })
        .unwrap()
    }

    #[test]
    fn a_mods_name_makes_the_interned_minecraft_key() {
        let mut host = StdHost::with_counted_history()
            .with_neoforge_game_classes(false)
            .with_strict_unknown_host_calls();
        let key = host.invoke(&create_id(), &[text("demo_crown")]).unwrap();
        assert_eq!(
            host_ids::resource_key_parts(&key),
            Some((REGISTRY.into(), "minecraft:demo_crown".into()))
        );
        assert!(!vanilla_registry_keys::is_static_resource_key(
            REGISTRY,
            "minecraft:demo_crown",
            false
        ));
        assert_eq!(
            host.invoke(&create_id(), &[text("demo_crown")]).unwrap(),
            key
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_vanilla_name_gives_back_the_constant() {
        let mut host = StdHost::with_counted_history()
            .with_neoforge_game_classes(false)
            .with_strict_unknown_host_calls();
        for (name, id) in [
            ("ELYTRA", "elytra"),
            ("TURTLE_SCUTE", "turtle_scute"),
            ("TRADER_LLAMA_BABY", "trader_llama_baby"),
        ] {
            let constant = field(&mut host, name);
            assert_eq!(host.invoke(&create_id(), &[text(id)]).unwrap(), constant);
            let location = host.key_location(&constant).unwrap();
            assert_eq!(
                host_ids::identifier_key(&location).map(str::to_owned),
                Some(format!("minecraft:{id}"))
            );
        }
        for (id, vanilla) in [
            ("light_blue_carpet", true),
            ("black_harness", true),
            ("silver_carpet", false),
            ("light_blue", false),
            ("_harness", false),
        ] {
            assert_eq!(
                vanilla_registry_keys::is_static_resource_key(
                    REGISTRY,
                    &format!("minecraft:{id}"),
                    false
                ),
                vanilla,
                "{id}"
            );
        }
        assert!(!vanilla_registry_keys::is_static_resource_key(
            REGISTRY,
            "demo:black_harness",
            false
        ));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_bad_name_throws_what_the_identifier_throws() {
        let mut host = StdHost::with_counted_history()
            .with_neoforge_game_classes(false)
            .with_strict_unknown_host_calls();
        // The default namespace takes the whole text as the path.
        let Err(NativeError::UncaughtException { class, message, .. }) =
            host.invoke(&create_id(), &[text("demo:crown")])
        else {
            panic!("a colon is not a path character");
        };
        assert_eq!(class, "net/minecraft/IdentifierException");
        assert_eq!(
            message.as_deref(),
            Some("Non [a-z0-9/._-] character in path of location: minecraft:demo:crown")
        );
    }

    /// A selected Mixin that may change the method, or `ROOT_ID`, leaves the call counted. One
    /// that only adds a member of its own does not.
    #[test]
    fn a_mixin_in_the_method_leaves_it_counted() {
        const HEAD: &str = "package demo; import org.spongepowered.asm.mixin.*; \
             import org.spongepowered.asm.mixin.injection.*; \
             import org.spongepowered.asm.mixin.injection.callback.*; \
             @Mixin(targets = \"net.minecraft.world.item.equipment.EquipmentAssets\") public class ";
        let on = |class: &str, method: &str| {
            format!(
                "{HEAD} {class} {{ @Inject(method = \"{method}\", at = @At(\"RETURN\")) \
                 private static void h(CallbackInfo info) {{}} }}"
            )
        };
        let sources = [
            ("demo/OnCreate.java", on("OnCreate", "createId")),
            ("demo/OnInit.java", on("OnInit", "<clinit>")),
            (
                "org/spongepowered/asm/mixin/Unique.java",
                "package org.spongepowered.asm.mixin; public @interface Unique {}".into(),
            ),
            (
                "demo/Elsewhere.java",
                format!(
                    "{HEAD} Elsewhere {{ @Unique private static int demo$own() {{ return 1; }} }}"
                ),
            ),
        ];
        let sources = sources
            .each_ref()
            .map(|(path, body)| (*path, body.as_str()));
        let Some(classes) = javac("equipment-asset-mixins", &sources) else {
            return;
        };
        let classes: BTreeMap<_, _> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        for (mixin, counted) in [
            ("demo/OnCreate", 1),
            ("demo/OnInit", 1),
            ("demo/Elsewhere", 0),
        ] {
            let rows: BTreeMap<String, BTreeSet<String>> =
                [(mixin.to_owned(), [EQUIPMENT_ASSETS.to_owned()].into())].into();
            let mut host = StdHost::with_counted_history().with_neoforge_game_classes(false);
            host.install_game_mixins(GameMixins::Selected(
                Selection::build(&rows, vec![], &|name| classes.get(name))
                    .with_empty_field_stores()
                    .into(),
            ));
            let _ = host.invoke(&create_id(), &[text("demo_crown")]);
            assert_eq!(host.unknown_host_call_count(), counted, "{mixin}");
        }
    }
}
