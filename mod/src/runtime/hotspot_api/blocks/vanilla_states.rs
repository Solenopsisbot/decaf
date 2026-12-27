//! `BlockState.setValue` on a vanilla block's state the host only knows by name.
//!
//! 26.3 javap `StateHolder.setValue`: it finds the property's index (a state without the
//! property throws), then the value's (a value outside its domain throws), and returns the
//! state already in `neighbors`. So the answer is one of the block's existing states, named by
//! its block and every property value ([`StdHost::live_block_state`]).
//!
//! That needs the block's whole definition and default. Only blocks read from the server
//! classes are listed. Anything unproven, a throwing call included, answers `None`: the call
//! stays on the ordinary counted path.
use super::*;

/// Blocks whose definition is exactly `properties` and whose `default` names all of them.
const STATES: &[bases::Base] = &[
    // VineBlock extends Block. createBlockStateDefinition adds these in one `add` with no
    // super call; <init> 5..81 registers any() with all five false (javap -p -c 26.3).
    bases::Base {
        class: bases::VINE,
        properties: &["UP", "NORTH", "EAST", "SOUTH", "WEST"],
        // getstatic VineBlock.UP (7), NORTH (13), EAST (19), SOUTH (25), WEST (31).
        reads: &[
            (bases::VINE, "UP", &[]),
            (bases::VINE, "NORTH", &[]),
            (bases::VINE, "EAST", &[]),
            (bases::VINE, "SOUTH", &[]),
            (bases::VINE, "WEST", &[]),
        ],
        default: &[
            ("UP", "false"),
            ("NORTH", "false"),
            ("EAST", "false"),
            ("SOUTH", "false"),
            ("WEST", "false"),
        ],
        registers: 2,
    },
];

type Rows = BTreeMap<String, StatePropertyInfo>;

/// Every property's default value, by name. `None` unless `base` gives each one.
fn default_values(base: &bases::Base, rows: &Rows) -> Option<BTreeMap<String, String>> {
    rows.iter()
        .map(|(name, info)| {
            let &(_, value) = base
                .default
                .iter()
                .find(|(field, _)| info.field == *field)?;
            info.values
                .iter()
                .any(|v| v == value)
                .then(|| (name.clone(), value.to_owned()))
        })
        .collect()
}

/// The values a state's text names, only when it names exactly the block's properties.
fn whole_values(text: &str, id: &str, rows: &Rows) -> Option<BTreeMap<String, String>> {
    let state = crate::runtime::events::ClickedState::parse(text)?;
    (state.block == id
        && state.properties.len() == rows.len()
        && state
            .properties
            .iter()
            .all(|(name, value)| rows.get(name).is_some_and(|i| i.values.contains(value))))
    .then_some(state.properties)
}

impl HostContext<'_, '_> {
    /// The definition's properties by name, each still the game's own static.
    fn vanilla_state_rows(&self, base: &bases::Base) -> Option<Rows> {
        let mixed = &self.mixed_sources();
        let mut rows = Rows::new();
        for source in bases::fields(self.runtime.host, mixed, base)? {
            let PropertySource::Captured(Value::Host(property)) = source else {
                return None;
            };
            let (name, info) = created::property_row(&property)?;
            if rows.insert(name.to_owned(), info).is_some() {
                return None;
            }
        }
        Some(rows)
    }

    /// `state.setValue(property, Boolean)` on a listed vanilla block's state. Counts nothing:
    /// `None` leaves the call to the route that does.
    pub fn vanilla_state_set(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        if !matches!(r.owner.as_str(), HOLDER | STATE)
            || r.name != "setValue"
            || r.descriptor != SET
        {
            return None;
        }
        let (Value::Host(state), [Value::Host(property), Value::Boxed(Boxed::Boolean(value))]) =
            (receiver, args)
        else {
            return None;
        };
        if state.kind() != HostKind::GameRegistryObject
            || property.kind() != HostKind::BlockStateProperty
        {
            return None;
        }
        let key = state.key();
        let default = key.strip_prefix(crate::runtime::server_values::DEFAULT_BLOCK_STATE);
        let named = key.strip_prefix(crate::runtime::server_values::BLOCK_STATE);
        let id = default.or_else(|| named?.split('[').next())?.to_owned();
        let class = crate::runtime::vanilla_blocks::block_class(&id)?;
        let base = STATES.iter().find(|base| base.class == class)?;
        if !self.runtime.host.game_block_class_exact(&id) {
            return None;
        }
        let hooks = self.vanilla_block_hooks(class);
        let rows = self.vanilla_state_rows(base)?;
        // As in `BlockDeclaration::finish`: the guarded registerDefaultState handler returns at
        // once for a state without its property.
        let noop = hooks
            .conditional_property
            .as_ref()
            .is_some_and(|name| !rows.contains_key(name));
        if hooks.graph || ((hooks.register || hooks.guarded_unknown) && !noop) {
            return None;
        }
        let (name, _) = created::property_row(property)?;
        let info = rows.get(name)?;
        let value = value.to_string();
        if info.field != property.key() || info.kind != "boolean" || !info.values.contains(&value) {
            return None;
        }
        let defaults = default_values(base, &rows)?;
        let mut values = match named {
            Some(text) => whole_values(text, &id, &rows)?,
            None => defaults.clone(),
        };
        if values.get(name) == Some(&value) {
            // `neighbors` holds the state itself under its own value.
            return Some(receiver.clone());
        }
        values.insert(name.to_owned(), value);
        if values == defaults {
            values.clear();
        }
        self.runtime.host.live_block_state(&id, &values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VINE: &str = "game/default-block-state/minecraft:vine";

    fn session(host: StdHost) -> HostSession {
        HostSession::new(
            NativeJar::from_classes(std::iter::empty::<ClassFile>()),
            host,
            std::sync::Arc::new(Routes::default()),
        )
    }

    fn state(key: &str) -> Value {
        crate::runtime::game_object::server_value(key.into())
    }

    fn property(field: &str) -> Value {
        Value::Host(HostRef::new(HostKind::BlockStateProperty, field))
    }

    fn boolean(value: bool) -> Value {
        Value::Boxed(Boxed::Boolean(value))
    }

    fn set_value() -> MethodRef {
        MethodRef {
            owner: STATE.into(),
            name: "setValue".into(),
            descriptor: SET.into(),
        }
    }

    /// The answer, and that it was never counted here.
    fn set(session: &mut HostSession, r: &MethodRef, on: &Value, args: &[Value]) -> Option<Value> {
        let mut ctx = session.enter();
        let answer = ctx.vanilla_state_set(r, on, args);
        assert_eq!(ctx.runtime.host.unknown_host_call_count(), 0);
        answer
    }

    /// LostCities' `getVine`, for its four directions.
    #[test]
    fn a_vine_turned_to_each_side_is_that_state() {
        let mut session = session(StdHost::with_counted_history());
        let r = set_value();
        let vine = state(VINE);
        for (field, name) in [
            ("WEST", "west"),
            ("EAST", "east"),
            ("SOUTH", "south"),
            ("NORTH", "north"),
        ] {
            let listed = ["east", "north", "south", "up", "west"]
                .map(|n| format!("{n}={}", n == name))
                .join(",");
            let turned = set(&mut session, &r, &vine, &[property(field), boolean(true)]).unwrap();
            assert_eq!(
                turned,
                state(&format!("game/block-state/minecraft:vine[{listed}]"))
            );
            // Setting what it already has is the same object, and undoing it the default.
            for (on, value, expected) in [
                (&turned, true, &turned),
                (&turned, false, &vine),
                (&vine, false, &vine),
            ] {
                let args = [property(field), boolean(value)];
                assert_eq!(set(&mut session, &r, on, &args).as_ref(), Some(expected));
            }
        }
    }

    #[test]
    fn a_state_change_not_proved_is_left_to_the_counted_path() {
        let mut session = session(StdHost::with_counted_history());
        let r = set_value();
        let vine = state(VINE);
        let west = [property("WEST"), boolean(true)];
        assert!(set(&mut session, &r, &vine, &west).is_some());
        for args in [
            vec![],
            vec![property("WEST")],
            // Real `setValue` throws for a property the vine lacks.
            vec![property("DOWN"), boolean(true)],
            vec![property("WATERLOGGED"), boolean(true)],
            // The wall's `west` is another property of the same name.
            vec![property("WEST_WALL"), boolean(true)],
            vec![property("NOT_A_PROPERTY"), boolean(true)],
            vec![Value::Ref(Some("WEST".into())), boolean(true)],
            vec![property("WEST"), Value::Ref(None)],
            vec![property("WEST"), Value::Ref(Some("true".into()))],
            vec![property("WEST"), Value::Int(1)],
            vec![property("WEST"), Value::Boxed(Boxed::Integer(1))],
        ] {
            assert_eq!(set(&mut session, &r, &vine, &args), None, "{args:?}");
        }
        let all = "east=false,north=false,south=false,up=false";
        for key in [
            "game/block/minecraft:vine".to_owned(),
            "game/default-block-state/minecraft:stone".to_owned(),
            "game/default-block-state/minecraft:glow_lichen".to_owned(),
            "game/default-block-state/demo:vine".to_owned(),
            "game/block-state/minecraft:vine".to_owned(),
            "game/block-state/minecraft:vine[west=false]".to_owned(),
            format!("game/block-state/minecraft:vine[{all},west=maybe]"),
            format!("game/block-state/minecraft:vine[{all},down=false]"),
            format!("game/block-state/minecraft:vine[{all},west=false,down=false]"),
        ] {
            assert_eq!(set(&mut session, &r, &state(&key), &west), None, "{key}");
        }
        assert_eq!(set(&mut session, &r, &Value::Ref(None), &west), None);
        for (owner, name, descriptor) in [
            (BLOCK_CLASS, "setValue", SET),
            (STATE, "cycle", SET),
            (STATE, "trySetValue", SET),
            (STATE, "setValue", ANY),
        ] {
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert_eq!(set(&mut session, &r, &vine, &west), None, "{owner}.{name}");
        }
    }

    #[test]
    fn a_state_change_needs_the_games_own_property_statics() {
        let west = [property("WEST"), boolean(true)];
        for host in [
            StdHost::with_counted_history().with_neoforge_game_classes(true),
            // A pack map naming any class on the copy path.
            mixed(bases::VINE),
            mixed(bases::PIPE),
            mixed(PROPERTIES),
        ] {
            let mut session = session(host);
            assert_eq!(set(&mut session, &set_value(), &state(VINE), &west), None);
        }
    }

    fn mixed(class: &str) -> StdHost {
        StdHost::with_counted_history().with_pack_mixin_targets(BTreeMap::from([(
            class.to_owned(),
            vec![("sample.mixins.json".into(), true)],
        )]))
    }

    #[test]
    fn listed_defaults_name_every_property_once() {
        for base in STATES {
            assert_eq!(base.properties.len(), base.reads.len(), "{}", base.class);
            assert!(
                base.properties
                    .iter()
                    .eq(base.default.iter().map(|(field, _)| field)),
                "{}",
                base.class
            );
        }
    }

    /// `PROPERTY_BY_DIRECTION` is a map, and the vine declares no DOWN.
    #[test]
    fn the_vine_has_no_other_alias() {
        let host = StdHost::new();
        for (name, descriptor) in [
            ("DOWN", bases::BOOLEAN),
            ("PROPERTY_BY_DIRECTION", "Ljava/util/Map;"),
        ] {
            let field = MethodRef {
                owner: bases::VINE.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert_eq!(vanilla_static_alias(&host, &field), None, "{name}");
        }
    }
}
