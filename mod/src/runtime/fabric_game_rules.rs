//! The unmodified BooleanRuleBuilder of fabric-game-rule-api-v1 4.0.12 and
//! registerInteger's widened, qualified bounded declaration. The argument
//! type, visitor, codec and command function stay the constructor's own.
//! An unmodelled setter loses the whole builder. No Java argument reachable
//! from a discarded call is silently treated as a usable default.
//!
//! A registered definition is immutable. It participates in the ordinary
//! Registry table and survives collection. The value in a *world* still
//! comes solely from ServerFacts. Registering a rule never writes a world.

use crate::runtime::{
    GameRuleValue, Host, HostKind, HostRef, MethodRef, NativeError, StdHost, Value, game_rules,
    host_ids, host_registry, server_values,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const CATEGORY: &str = "net/minecraft/world/level/gamerules/GameRuleCategory";
const RULE: &str = "net/minecraft/world/level/gamerules/GameRule";
const RULES: &str = "net/minecraft/world/level/gamerules/GameRules";
pub(crate) const BUILDER: &str = "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder";
pub(crate) const BOOLEAN_BUILDER: &str =
    "net/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder$BooleanRuleBuilder";
const BOOLEAN: &str = "(Z)Lnet/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder$BooleanRuleBuilder;";
const INTEGER: &str = "(Ljava/lang/String;Lnet/minecraft/world/level/gamerules/GameRuleCategory;III)Lnet/minecraft/world/level/gamerules/GameRule;";
const SET_CATEGORY: &str = "(Lnet/minecraft/world/level/gamerules/GameRuleCategory;)Lnet/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder;";
const SET_BOOLEAN_CATEGORY: &str = "(Lnet/minecraft/world/level/gamerules/GameRuleCategory;)Lnet/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder$BooleanRuleBuilder;";
const REGISTER: &str =
    "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/world/level/gamerules/GameRule;";
const CALLBACK: &str =
    "(Lnet/minecraft/world/level/gamerules/GameRule;)Lnet/fabricmc/fabric/api/event/Event;";
const REGISTRY: &str = "minecraft:game_rule";
// Only fields backed by the pinned loader surface and a known category.
// These are static singletons. The class is not modelled as an enum.
pub(crate) const CATEGORIES: &[&str] = &[
    "PLAYER", "MOBS", "SPAWNING", "DROPS", "UPDATES", "CHAT", "MISC",
];

#[derive(Debug, Clone, Copy)]
pub(crate) struct Builder {
    origin: u64,
    default: bool,
    category: Option<&'static str>,
}

#[derive(Debug, Clone)]
struct Definition {
    origin: u64,
    identifier: Value,
    category: &'static str,
    default: GameRuleValue,
    bounds: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    next: u64,
    categories: BTreeMap<&'static str, HostRef>,
    pub(crate) builders: BTreeMap<String, Builder>,
    registered: BTreeMap<String, Definition>,
    // Text only. ResourceKey.VALUES is weak and may have lost an entry.
    // Never root a pre-registration key or guess which Identifier survived.
    precreated_keys: BTreeSet<String>,
}

impl State {
    pub(crate) fn estimated_bytes(&self) -> usize {
        self.builders
            .keys()
            .map(|key| key.capacity() + 2 * size_of::<(String, Builder)>())
            .sum::<usize>()
            + self
                .registered
                .iter()
                .map(|(key, row)| {
                    key.capacity()
                        + 2 * size_of::<(String, Definition)>()
                        + host_ids::identifier_key(&row.identifier).map_or(0, str::len)
                })
                .sum::<usize>()
            + self.categories.len() * 2 * size_of::<(&str, HostRef)>()
            + self
                .precreated_keys
                .iter()
                .map(|key| key.capacity() + 2 * size_of::<String>())
                .sum::<usize>()
    }

    pub(crate) fn invalidate(&mut self, value: &Value) {
        if let Value::Host(h) = value
            && h.kind() == HostKind::FabricBooleanRuleBuilder
            && self
                .builders
                .get(h.key())
                .is_some_and(|b| b.origin == h.origin())
        {
            self.builders.remove(h.key());
        }
    }

    fn category(&mut self, name: &'static str) -> Value {
        let h = self
            .categories
            .entry(name)
            .or_insert_with(|| HostRef::new(HostKind::GameRuleCategory, name));
        Value::Host(h.clone())
    }

    fn category_name(&self, value: &Value) -> Option<&'static str> {
        let Value::Host(h) = value else { return None };
        if h.kind() != HostKind::GameRuleCategory {
            return None;
        }
        let (&name, original) = self.categories.get_key_value(h.key())?;
        (original.origin() == h.origin()).then_some(name)
    }

    fn registered(&self, h: &HostRef) -> Option<&Definition> {
        if h.kind() != HostKind::GameRegistryObject {
            return None;
        }
        self.registered
            .get(h.key().strip_prefix(server_values::GAME_RULE)?)
            .filter(|rule| rule.origin == h.origin())
    }

    pub(crate) fn identifier(&self, value: &Value) -> Option<Value> {
        let Value::Host(h) = value else { return None };
        Some(self.registered(h)?.identifier.clone())
    }

    pub(crate) fn holds_key(&self, registry: &str, id: &str) -> bool {
        registry == REGISTRY
            && self
                .registered
                .get(short(id))
                .is_some_and(|d| host_ids::identifier_key(&d.identifier) == Some(id))
    }

    pub(crate) fn key_identifier(&self, key: &Value) -> Option<Value> {
        if self.registered.is_empty() {
            return None;
        }
        let (registry, id) = host_ids::resource_key_parts(key)?;
        self.holds_key(&registry, &id)
            .then(|| self.registered[short(&id)].identifier.clone())
    }

    pub(crate) fn note_created_key(&mut self, key: &Value) {
        if self.precreated_keys.len() < crate::runtime::MAX_PROPERTY_BUILDER_ROWS
            && let Some((registry, id)) = host_ids::resource_key_parts(key)
            && registry == REGISTRY
            && !self.holds_key(&registry, &id)
        {
            self.precreated_keys.insert(id);
        }
    }

    pub(crate) fn holds_identifier(&self, h: &HostRef) -> bool {
        self.registered
            .get(short(h.key()))
            .is_some_and(|d| matches!(&d.identifier, Value::Host(id) if id.origin() == h.origin()))
    }
}

fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

fn valid_identifier(id: &str) -> Option<Value> {
    let (namespace, path) = id.split_once(':')?;
    if namespace.is_empty() || path.is_empty() {
        return None;
    }
    crate::runtime::java_identifier::checked(host_ids::IDENTIFIER, namespace, path).ok()
}

impl StdHost {
    /// A concrete carrier requires an object produced by *this* host. A
    /// reconstructed key, even a canonical one, is insufficient.
    pub fn verified_rule_handle(&self, h: &HostRef) -> bool {
        !self.is_neoforge_game_classes()
            && match h.kind() {
                HostKind::FabricBooleanRuleBuilder => self
                    .fabric_rules
                    .builders
                    .get(h.key())
                    .is_some_and(|b| b.origin == h.origin()),
                HostKind::GameRuleCategory => self
                    .fabric_rules
                    .categories
                    .get(h.key())
                    .is_some_and(|v| v.origin() == h.origin()),
                HostKind::GameRegistryObject => self.fabric_rules.registered(h).is_some(),
                _ => false,
            }
    }

    /// Vanilla fields are canonical on all loaders. Additional rules require
    /// the origin of a completed registration, even for the same text.
    pub fn known_rule_object(&self, h: &HostRef) -> bool {
        h.kind() == HostKind::GameRegistryObject
            && h.key()
                .strip_prefix(server_values::GAME_RULE)
                .is_some_and(|id| {
                    self.verified_rule_handle(h)
                        || game_rules::by_id(id)
                            .is_some_and(|rule| rule.field.to_ascii_lowercase() == id)
                })
    }

    /// Trusted bridge entry for a call whose numeric arguments are adjacent
    /// bytecode constants. Arbitrary JVM primitive arguments can themselves be
    /// neutral answers from counted calls. The ordinary invoke path deliberately
    /// does not grant this proof.
    pub fn literal_game_rule_call(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        crate::runtime::unknown_observation::check_host(self, r, None, args)?;
        self.record(r, None, args);
        if !self.is_neoforge_game_classes() {
            match (
                r.owner.as_str(),
                r.name.as_str(),
                r.descriptor.as_str(),
                args,
            ) {
                (BUILDER, "forBoolean", BOOLEAN, [Value::Int(n @ (0 | 1))])
                    if self.fabric_rules.builders.len() < crate::runtime::property_builder_row_cap() =>
                {
                    if let Some(serial) = self.fabric_rules.next.checked_add(1) {
                        self.fabric_rules.next = serial;
                        let h = HostRef::new(
                            HostKind::FabricBooleanRuleBuilder,
                            format!("game-rule-builder/{serial}"),
                        );
                        self.fabric_rules.builders.insert(
                            h.key().to_owned(),
                            Builder {
                                origin: h.origin(),
                                default: *n != 0,
                                category: Some("MISC"),
                            },
                        );
                        return Ok(Value::Host(h));
                    }
                }
                (
                    RULES,
                    "registerInteger",
                    INTEGER,
                    [
                        Value::Ref(Some(id)),
                        cat,
                        Value::Int(n),
                        Value::Int(min),
                        Value::Int(max),
                    ],
                ) if min <= n && n <= max => {
                    if let Some(category) = self.fabric_rules.category_name(cat)
                        && let Some(identifier) = valid_identifier(id)
                        && let Some(rule) = self.register_rule(
                            identifier,
                            category,
                            GameRuleValue::Int(*n),
                            Some((*min, *max)),
                        )
                    {
                        return Ok(rule);
                    }
                }
                _ => {}
            }
        }
        self.unknown_host_call(r)
    }

    fn register_rule(
        &mut self,
        identifier: Value,
        category: &'static str,
        default: GameRuleValue,
        bounds: Option<(i32, i32)>,
    ) -> Option<Value> {
        let id = host_ids::identifier_key(&identifier)?;
        valid_identifier(id)?;
        // An equal key could already retain a *different* Identifier. A
        // weak interner gives no evidence that the old key is dead. Count
        // this registration before mutation, also if the history saturated.
        if self.fabric_rules.precreated_keys.len() >= crate::runtime::MAX_PROPERTY_BUILDER_ROWS
            || self.fabric_rules.precreated_keys.contains(id)
        {
            return None;
        }
        let key = short(id).to_owned();
        let h = HostRef::new(
            HostKind::GameRegistryObject,
            format!("{}{key}", server_values::GAME_RULE),
        );
        let origin = h.origin();
        let registered = self.registry_register(&MethodRef {
            owner: "net/minecraft/core/Registry".into(), name: "register".into(),
            descriptor: "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;".into(),
        }, None, &[host_registry::registry(REGISTRY), identifier.clone(), Value::Host(h)])?;
        self.fabric_rules.registered.insert(
            key,
            Definition {
                origin,
                identifier,
                category,
                default,
                bounds,
            },
        );
        Some(registered)
    }

    pub(crate) fn rule_registration_conflict(
        &self,
        registry: &str,
        id: &str,
        value: &Value,
    ) -> bool {
        registry == REGISTRY
            && (game_rules::by_id(short(id)).is_some()
                || self.fabric_rules.registered.contains_key(short(id))
                || self.observed_registry_entry(registry, id).is_some()
                || matches!(value, Value::Host(h) if h.kind() == HostKind::GameRegistryObject
                && h.key().strip_prefix(server_values::GAME_RULE).is_some_and(|key|
                game_rules::by_id(key).is_some() || self.fabric_rules.registered.contains_key(key))))
    }

    pub(crate) fn rule_category_field(&mut self, r: &MethodRef) -> Option<Value> {
        if self.is_neoforge_game_classes()
            || r.owner != CATEGORY
            || r.descriptor != "Lnet/minecraft/world/level/gamerules/GameRuleCategory;"
        {
            return None;
        }
        let name = CATEGORIES.iter().copied().find(|name| *name == r.name)?;
        Some(self.fabric_rules.category(name))
    }

    pub(crate) fn rule_event(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if !matches!(
            r.owner.as_str(),
            "net/fabricmc/fabric/api/gamerule/v1/GameRuleEvents"
                | "net/fabricmc/fabric/impl/gamerule/GameRuleEventsImpl"
        ) || r.name != "changeCallback"
            || r.descriptor != CALLBACK
        {
            return None;
        }
        if !self.is_neoforge_game_classes()
            && let [Value::Host(h)] = args
            && h.kind() == HostKind::GameRegistryObject
            && let Some(id) = h.key().strip_prefix(server_values::GAME_RULE)
            && self.known_rule_object(h)
        {
            return Some(Ok(crate::runtime::host_events::fabric_rule_event(id)));
        }
        Some(self.unknown_host_call(r))
    }

    pub(crate) fn rule_instance(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let Value::Host(h) = receiver else {
            return None;
        };
        if h.kind() == HostKind::GameRegistryObject && r.owner == RULE {
            let rule = self.fabric_rules.registered(h)?;
            let id = h.key().strip_prefix(server_values::GAME_RULE)?;
            let value = match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("id" | "toString", "()Ljava/lang/String;", []) => Value::Ref(Some(id.to_owned())),
                ("getIdentifier", "()Lnet/minecraft/resources/Identifier;", []) => {
                    rule.identifier.clone()
                }
                ("getDescriptionId", "()Ljava/lang/String;", []) => {
                    let name = host_ids::identifier_key(&rule.identifier)?;
                    Value::Ref(Some(format!("gamerule.{}", name.replace([':', '/'], "."))))
                }
                ("category", "()Lnet/minecraft/world/level/gamerules/GameRuleCategory;", []) => {
                    let category = rule.category;
                    self.fabric_rules.category(category)
                }
                ("requiredFeatures", "()Lnet/minecraft/world/flag/FeatureFlagSet;", [])
                    if rule.bounds.is_none() =>
                {
                    crate::runtime::host_creative_tab::empty_feature_flag_set()
                }
                // GameRule holds one box. The bridge's Integer.valueOf can
                // reproduce its identity only in Java's guaranteed cache.
                ("defaultValue", "()Ljava/lang/Object;", []) if matches!(rule.default, GameRuleValue::Int(i) if !(-128..=127).contains(&i)) =>
                {
                    return Some(self.unknown_host_call(r));
                }
                ("defaultValue", "()Ljava/lang/Object;", []) => rule.default.boxed(),
                ("serialize", "(Ljava/lang/Object;)Ljava/lang/String;", [arg]) => {
                    Value::Ref(Some(game_rules::argument(rule.default, arg)?.serialized()))
                }
                ("getCommandResult", "(Ljava/lang/Object;)I", [arg]) => {
                    Value::Int(game_rules::argument(rule.default, arg)?.command_result())
                }
                _ => return None,
            };
            return Some(Ok(value));
        }
        if h.kind() != HostKind::FabricBooleanRuleBuilder
            || !matches!(r.owner.as_str(), BUILDER | BOOLEAN_BUILDER)
        {
            return None;
        }
        if !self.verified_rule_handle(h) {
            return Some(self.unknown_host_call(r));
        }
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("category", SET_CATEGORY | SET_BOOLEAN_CATEGORY, [cat])
                if r.descriptor == SET_CATEGORY || r.owner == BOOLEAN_BUILDER =>
            {
                let category = self.fabric_rules.category_name(cat);
                if category.is_some() || *cat == Value::Ref(None) {
                    self.fabric_rules.builders.get_mut(h.key())?.category = category;
                    return Some(Ok(receiver.clone()));
                }
            }
            ("buildAndRegister", REGISTER, [identifier]) => {
                let builder = *self.fabric_rules.builders.get(h.key())?;
                let Some(category) = builder.category else {
                    return Some(Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some("GameRule category cannot be null! Consider using GameRuleCategory.MISC instead.".into()),
                        frame: None,
                    }));
                };
                let rule = self.register_rule(
                    identifier.clone(),
                    category,
                    GameRuleValue::Bool(builder.default),
                    None,
                );
                return Some(rule.map_or_else(|| self.unknown_host_call(r), Ok));
            }
            _ => {}
        }
        self.fabric_rules.invalidate(receiver);
        Some(self.unknown_host_call(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(owner: &str, name: &str, desc: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
        }
    }
    fn field(host: &mut StdHost, name: &str) -> Value {
        host.get_static(&method(CATEGORY, name, &format!("L{CATEGORY};")))
            .unwrap()
    }
    fn builder(host: &mut StdHost, enabled: bool) -> Value {
        host.literal_game_rule_call(
            &method(BUILDER, "forBoolean", BOOLEAN),
            &[Value::Int(i32::from(enabled))],
        )
        .unwrap()
    }
    fn register(host: &mut StdHost, b: &Value, id: &Value) -> Result<Value, NativeError> {
        host.invoke_instance(
            &method(BOOLEAN_BUILDER, "buildAndRegister", REGISTER),
            b,
            std::slice::from_ref(id),
        )
    }
    fn read(host: &mut StdHost, rule: &Value, name: &str, ty: &str) -> Value {
        host.invoke_instance(&method(RULE, name, &format!("(){ty}")), rule, &[])
            .unwrap()
    }
    fn handle(value: &Value) -> &HostRef {
        let Value::Host(h) = value else {
            panic!("missing handle {value:?}")
        };
        h
    }
    fn event() -> MethodRef {
        method(
            "net/fabricmc/fabric/api/gamerule/v1/GameRuleEvents",
            "changeCallback",
            CALLBACK,
        )
    }

    #[test]
    fn game_rule_builders_preserve_aliases_registered_identity_and_defaults() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let on = builder(&mut host, true);
        let off = builder(&mut host, false);
        assert_ne!(on, off);
        let misc = field(&mut host, "MISC");
        let drops = field(&mut host, "DROPS");
        assert_eq!(
            handle(&drops).origin(),
            handle(&field(&mut host, "DROPS")).origin()
        );
        let alias = host
            .invoke_instance(
                &method(BOOLEAN_BUILDER, "category", SET_BOOLEAN_CATEGORY),
                &off,
                std::slice::from_ref(&drops),
            )
            .unwrap();
        assert_eq!(handle(&alias).origin(), handle(&off).origin());
        let id = host_ids::identifier("demo", "keep_drops");
        let rule = register(&mut host, &alias, &id).unwrap();
        let other = register(&mut host, &on, &host_ids::identifier("demo", "other")).unwrap();
        let updates = field(&mut host, "UPDATES");
        host.invoke_instance(&method(BUILDER, "category", SET_CATEGORY), &off, &[updates])
            .unwrap();
        let cat = &format!("L{CATEGORY};");
        assert_eq!(read(&mut host, &rule, "category", cat), drops);
        assert_eq!(read(&mut host, &other, "category", cat), misc);
        assert_eq!(
            read(&mut host, &rule, "id", "Ljava/lang/String;"),
            Value::Ref(Some("demo:keep_drops".into()))
        );
        assert_eq!(
            read(&mut host, &rule, "getDescriptionId", "Ljava/lang/String;"),
            Value::Ref(Some("gamerule.demo.keep_drops".into()))
        );
        let default = read(&mut host, &rule, "defaultValue", "Ljava/lang/Object;");
        assert_eq!(default, GameRuleValue::Bool(false).boxed());
        assert_eq!(
            read(&mut host, &other, "defaultValue", "Ljava/lang/Object;"),
            GameRuleValue::Bool(true).boxed()
        );
        assert_eq!(
            read(
                &mut host,
                &rule,
                "requiredFeatures",
                "Lnet/minecraft/world/flag/FeatureFlagSet;"
            ),
            crate::runtime::host_creative_tab::empty_feature_flag_set()
        );
        assert_eq!(
            host.invoke_instance(
                &method(RULE, "getCommandResult", "(Ljava/lang/Object;)I"),
                &rule,
                &[default]
            )
            .unwrap(),
            Value::Int(0)
        );
        let registry = host_registry::registry(REGISTRY);
        let lookup = method(
            "net/minecraft/core/Registry",
            "getValue",
            "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;",
        );
        let back = host
            .invoke_instance(&lookup, &registry, std::slice::from_ref(&id))
            .unwrap();
        assert_eq!(handle(&back).origin(), handle(&rule).origin());
        let key = host
            .invoke_instance(
                &method(
                    "net/minecraft/core/Registry",
                    "getKey",
                    "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
                ),
                &registry,
                std::slice::from_ref(&back),
            )
            .unwrap();
        assert_eq!(handle(&key).origin(), handle(&id).origin());
        assert_eq!(
            handle(&read(
                &mut host,
                &rule,
                "getIdentifier",
                "Lnet/minecraft/resources/Identifier;"
            ))
            .origin(),
            handle(&id).origin()
        );
        assert!(host.is_strongly_reachable_handle(handle(&id)));
        assert!(
            !host.is_strongly_reachable_handle(handle(&host_ids::identifier("demo", "keep_drops")))
        );
        assert!(
            host.observed_registry_entry(REGISTRY, "demo:keep_drops")
                .unwrap()
                .declaration
                .is_none()
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        assert!(register(&mut host, &on, &id).is_err());
        assert!(
            register(
                &mut host,
                &on,
                &host_ids::identifier("minecraft", "max_minecart_speed")
            )
            .is_err()
        );
        assert!(register(&mut host, &on, &host_ids::identifier("demo", "BAD")).is_err());
        assert_eq!(host.registrations.len(), 2);
        assert_eq!(host.unknown_host_call_count(), 3);
    }

    #[test]
    fn game_rule_integer_registration_validates_qualified_ids_bounds_and_category_origins() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let misc = field(&mut host, "MISC");
        let factory = method(RULES, "registerInteger", INTEGER);
        let args = |id: &str, cat: Value, n: i32| {
            [
                Value::Ref(Some(id.into())),
                cat,
                Value::Int(n),
                Value::Int(0),
                Value::Int(1000),
            ]
        };
        let rule = host
            .literal_game_rule_call(&factory, &args("demo:radius", misc.clone(), 21))
            .unwrap();
        assert_eq!(
            host.fabric_rules.registered["demo:radius"].bounds,
            Some((0, 1000))
        );
        let default = read(&mut host, &rule, "defaultValue", "Ljava/lang/Object;");
        assert_eq!(default, GameRuleValue::Int(21).boxed());
        assert_eq!(
            host.invoke_instance(
                &method(RULE, "serialize", "(Ljava/lang/Object;)Ljava/lang/String;"),
                &rule,
                &[default]
            )
            .unwrap(),
            Value::Ref(Some("21".into()))
        );
        for input in [
            args("demo:radius", misc.clone(), 22),
            args("bare", misc.clone(), 0),
            args("demo:test", misc.clone(), -1),
            args("demo:test", misc.clone(), 1001),
            args(
                "demo:test",
                Value::Host(HostRef::new(HostKind::GameRuleCategory, "MISC")),
                1,
            ),
        ] {
            assert!(host.literal_game_rule_call(&factory, &input).is_err());
        }
        assert!(host.invoke(&factory, &args("demo:test", misc, 21)).is_err());
        assert_eq!(host.unknown_host_call_count(), 6);
        assert_eq!(host.registrations.len(), 1);
    }

    #[test]
    fn game_rule_opaque_mutations_and_stale_builders_cannot_register() {
        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let factory = method(BUILDER, "forBoolean", BOOLEAN);
        assert!(host.invoke(&factory, &[Value::Int(0)]).is_err());
        assert!(
            host.literal_game_rule_call(&factory, &[Value::Int(2)])
                .is_err()
        );
        let b = builder(&mut host, false);
        let forged = Value::Host(HostRef::new(
            HostKind::FabricBooleanRuleBuilder,
            handle(&b).key(),
        ));
        let id = host_ids::identifier("demo", "flag");
        assert!(!host.verified_rule_handle(handle(&forged)));
        assert!(register(&mut host, &forged, &id).is_err());
        assert!(host.invoke_instance(&method(BUILDER,"codec","(Lcom/mojang/serialization/Codec;)Lnet/fabricmc/fabric/api/gamerule/v1/GameRuleBuilder;"),&b,&[Value::Ref(None)]).is_err());
        assert!(register(&mut host, &b, &id).is_err());
        let tainted = builder(&mut host, true);
        host.counted_call_reached(&tainted);
        assert!(!host.verified_rule_handle(handle(&tainted)));
        let stale = builder(&mut host, false);
        host.retain(&stale);
        crate::runtime::heap::collect_unreached(&mut host);
        assert!(host.verified_rule_handle(handle(&stale)));
        host.release(&stale);
        crate::runtime::heap::collect_unreached(&mut host);
        assert!(!host.verified_rule_handle(handle(&stale)));
        assert!(register(&mut host, &stale, &id).is_err());
        let clean = builder(&mut host, true);
        let null = Value::Ref(None);
        assert_eq!(
            host.invoke_instance(&method(BUILDER, "category", SET_CATEGORY), &clean, &[null])
                .unwrap(),
            clean
        );
        assert!(
            matches!(register(&mut host,&clean,&id),Err(NativeError::UncaughtException {class,..}) if class=="java/lang/NullPointerException")
        );
        assert!(host.registrations.is_empty());
        assert_eq!(host.unknown_host_call_count(), 6);
    }

    #[test]
    fn game_rule_integer_default_value_never_reboxes_a_large_integer() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let misc = field(&mut host, "MISC");
        let factory = method(RULES, "registerInteger", INTEGER);
        let get_default = method(RULE, "defaultValue", "()Ljava/lang/Object;");
        for (index, n) in [-129, -128, 21, 127, 128, i32::MAX].into_iter().enumerate() {
            let args = [
                Value::Ref(Some(format!("demo:integer_{index}"))),
                misc.clone(),
                Value::Int(n),
                Value::Int(i32::MIN),
                Value::Int(i32::MAX),
            ];
            let rule = host.literal_game_rule_call(&factory, &args).unwrap();
            let before = host.unknown_host_call_count();
            let value = host.invoke_instance(&get_default, &rule, &[]);
            if (-128..=127).contains(&n) {
                assert_eq!(value.unwrap(), GameRuleValue::Int(n).boxed());
                assert_eq!(host.unknown_host_call_count(), before);
            } else {
                assert!(matches!(value, Err(NativeError::UnknownHostCall(r)) if r == get_default));
                assert_eq!(host.unknown_host_call_count(), before + 1);
            }
            assert_eq!(read(&mut host, &rule, "id", "Ljava/lang/String;"), args[0]);
        }
        assert_eq!(host.registrations.len(), 6);
    }

    #[test]
    fn game_rule_registry_key_and_rule_expose_one_identifier() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let b = builder(&mut host, false);
        let registry = host_registry::registry(REGISTRY);
        let via_registry = method(
            "net/minecraft/core/Registry",
            "getResourceKey",
            "(Ljava/lang/Object;)Ljava/util/Optional;",
        );
        let identifier = method(
            host_ids::RESOURCE_KEY,
            "identifier",
            "()Lnet/minecraft/resources/Identifier;",
        );
        for namespace in ["demo", "minecraft"] {
            let id = host_ids::identifier(namespace, "group/flag");
            let rule = register(&mut host, &b, &id).unwrap();
            let key = host
                .invoke_instance(&via_registry, &registry, std::slice::from_ref(&rule))
                .unwrap();
            let key = crate::runtime::host_optional::optional_payload(&key).unwrap();
            assert!(host.is_strongly_reachable_handle(handle(&key)));
            let via_rule = read(
                &mut host,
                &rule,
                "getIdentifier",
                "Lnet/minecraft/resources/Identifier;",
            );
            for _ in 0..2 {
                let via_key = host.invoke_instance(&identifier, &key, &[]).unwrap();
                assert_eq!(handle(&via_key).origin(), handle(&via_rule).origin());
                assert_eq!(handle(&via_key).origin(), handle(&id).origin());
            }
            let unrelated = host_ids::resource_key_named(
                "minecraft:item",
                host_ids::identifier_key(&id).unwrap(),
            );
            assert!(!host.is_strongly_reachable_handle(handle(&unrelated)));
            let other_id = host.invoke_instance(&identifier, &unrelated, &[]).unwrap();
            assert_ne!(handle(&other_id).origin(), handle(&id).origin());
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn game_rule_precreated_weak_key_never_changes_identifier_identity() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let b = builder(&mut host, true);
        let first = host_ids::identifier("demo", "precreated");
        let equal = host_ids::identifier("demo", "precreated");
        assert_ne!(handle(&first).origin(), handle(&equal).origin());
        let create = method(
            host_ids::RESOURCE_KEY,
            "create",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
        );
        let key = host
            .invoke(&create, &[host_ids::registry_key_of(REGISTRY), first])
            .unwrap();
        assert!(!host.is_strongly_reachable_handle(handle(&key)));
        assert!(register(&mut host, &b, &equal).is_err());
        assert!(host.registrations.is_empty());
        let other = host_ids::identifier("demo", "later");
        let registered = register(&mut host, &b, &other).unwrap();
        let duplicate = host_ids::identifier("demo", "later");
        let key = host
            .invoke(&create, &[host_ids::registry_key_of(REGISTRY), duplicate])
            .unwrap();
        assert!(host.is_strongly_reachable_handle(handle(&key)));
        let read_key = host
            .invoke_instance(
                &method(
                    host_ids::RESOURCE_KEY,
                    "identifier",
                    "()Lnet/minecraft/resources/Identifier;",
                ),
                &key,
                &[],
            )
            .unwrap();
        assert_eq!(handle(&read_key).origin(), handle(&other).origin());
        assert_eq!(host.fabric_rules.identifier(&registered), Some(other));
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    #[test]
    fn game_rule_callbacks_keep_identity_and_report_unfired_listeners() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let b = builder(&mut host, true);
        let rule = register(&mut host, &b, &host_ids::identifier("demo", "flag")).unwrap();
        let pvp = host
            .get_static(&method(RULES, "PVP", &format!("L{RULE};")))
            .unwrap();
        let callback = event();
        let ev = host.invoke(&callback, std::slice::from_ref(&rule)).unwrap();
        assert_ne!(ev, host.invoke(&callback, &[pvp]).unwrap());
        assert_ne!(ev, crate::runtime::host_events::fabric_registry_event("demo:flag"));
        assert!(host.is_strongly_reachable_handle(handle(&ev)));
        let mut implementation = event();
        implementation.owner = "net/fabricmc/fabric/impl/gamerule/GameRuleEventsImpl".into();
        assert_eq!(
            ev,
            host.invoke(&implementation, std::slice::from_ref(&rule))
                .unwrap()
        );
        let listener = crate::runtime::callback_marker::lambda_from_text(
            "demo/Mod#wire",
            0,
            "",
            "demo/Mod#update(Ljava/lang/Object;Lnet/minecraft/server/MinecraftServer;)V",
            "",
        );
        let register = method(
            "net/fabricmc/fabric/api/event/Event",
            "register",
            "(Ljava/lang/Object;)V",
        );
        assert_eq!(
            host.invoke_instance(&register, &ev, &[listener]).unwrap(),
            Value::Void
        );
        let seen = host.game_listeners_in_jvm(&crate::runtime::NativeJar::default(), true);
        assert!(seen.listeners.is_empty());
        assert_eq!(
            seen.unsupported
                .get("net/fabricmc/fabric/api/gamerule/v1/GameRuleEvents.changeCallback/demo:flag"),
            Some(&1)
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        let forged = Value::Host(HostRef::new(
            HostKind::GameRegistryObject,
            handle(&rule).key(),
        ));
        for arg in [
            forged,
            Value::Ref(None),
            Value::Ref(Some("game-rule/pvp".into())),
            ev,
        ] {
            assert!(host.invoke(&callback, &[arg]).is_err());
        }
        assert_eq!(host.unknown_host_call_count(), 4);
    }
}
