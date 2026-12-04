//! Immutable dispatch information for resolved constant-pool members. Cache only
//! facts about the signature. Operand types, class loading and host state are
//! checked at execution time.

use crate::runtime::{Host, HostKind, HostRef, MethodRef, NativeError, Runtime, StdHost, Value};

#[derive(Clone, Debug)]
pub(super) struct Member {
    pub method: MethodRef,
    pub arguments: usize,
    pub route: Option<Route>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Route {
    BlockCoordinate,
    RegistryContains,
    Literal,
    ForgePost,
    ListSize,
}

impl Member {
    pub fn new(method: MethodRef) -> Self {
        let route = match (
            method.owner.as_str(),
            method.name.as_str(),
            method.descriptor.as_str(),
        ) {
            (
                "net/minecraft/core/BlockPos" | "net/minecraft/core/Vec3i",
                "getX" | "getY" | "getZ",
                "()I",
            ) => Some(Route::BlockCoordinate),
            (
                "net/minecraft/core/Registry",
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
            ) => Some(Route::RegistryContains),
            (
                "net/minecraft/network/chat/Component",
                "literal",
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
            ) => Some(Route::Literal),
            (
                "net/minecraftforge/eventbus/api/IEventBus",
                "post",
                "(Lnet/minecraftforge/eventbus/api/Event;)Z",
            ) => Some(Route::ForgePost),
            ("java/util/List" | "java/util/Collection", "size", "()I") => Some(Route::ListSize),
            _ => None,
        };
        Self {
            arguments: crate::runtime::arg_count(&method.descriptor),
            method,
            route,
        }
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Only these exact typed operands have a single model. A jar receiver,
    /// wrapper, opaque operand, rewritten site, or shadowing class keeps the
    /// normal dispatch order. Both paths use the same model and post-call
    /// bookkeeping.
    #[inline(never)]
    pub(super) fn invoke_known_host_site(
        &mut self,
        route: Route,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(host) = self.host.as_std_host() else {
            return Ok(None);
        };
        if self.has_class(&r.owner)
            || self.has_any_uncertain_collection()
            || !self.mixin_index.failed_required_targets.is_empty()
            || self.has_game_member_mixins()
        {
            return Ok(None);
        }
        match (route, opcode, receiver, args) {
            (Route::Literal, 0xb8, None, [Value::Ref(Some(text))])
                if crate::runtime::value_class::is_plain_string(text) =>
            {
                Ok(Some(crate::runtime::host_component::literal(text)))
            }
            (
                Route::RegistryContains,
                0xb9,
                Some(recv @ Value::Host(registry)),
                [Value::Host(key)],
            ) if registry.kind() == HostKind::Registry && key.kind() == HostKind::Identifier => {
                self.invoke_host_instance(r, recv, args).map(Some)
            }
            (Route::BlockCoordinate, 0xb6, Some(recv @ Value::Host(pos)), [])
                if pos.kind() == HostKind::GameValue
                    && pos.key().starts_with(crate::runtime::server_values::BLOCK_POS) =>
            {
                self.invoke_host_instance(r, recv, args).map(Some)
            }
            (Route::ForgePost, 0xb9, Some(recv @ Value::Ref(Some(bus))), [Value::Host(event)])
                if bus == &r.owner && event.kind() == HostKind::PostedEvent =>
            {
                self.invoke_host_instance(r, recv, args).map(Some)
            }
            (Route::ListSize, 0xb9, Some(recv @ Value::Host(list)), [])
                if host.plain_list_size(list).is_some()
                    && !self.has_class(crate::runtime::jar_object::collection_class(list.key())) =>
            {
                self.invoke_host_instance(r, recv, args).map(Some)
            }
            _ => Ok(None),
        }
    }
}

impl StdHost {
    /// Invoke a linked instance call from an embedded JVM. These concrete
    /// registry, Forge bus and list models own their exact receiver shapes
    /// without an active game, menu, placement or render context. Everything
    /// else retains the regular host dispatch order.
    pub fn invoke_linked_instance(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let linked = self.level_clock_answer(r, receiver, args).or_else(|| {
            // The models below only read registry/list rows or append to the
            // separate posted-events log, so none consumes this call ordinal.
            (self.game_event.is_none()
                && self.client.frame.is_none()
                && self.menu_states.is_empty()
                && self.placement_contexts.is_empty()
                && self.render_objects.is_empty())
            .then(|| self.common_instance_answer(r, receiver, args))
            .flatten()
        });
        if let Some(answer) = linked {
            self.record(r, Some(receiver), args);
            return answer;
        }
        self.invoke_instance(r, receiver, args)
    }

    /// A level's clock while an event fires: the facade's time for that level,
    /// which is the answer `invoke_instance` reaches through `game_event_call`.
    /// It reads the firing alone, so it is valid while the firing is active.
    fn level_clock_answer(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        if !matches!(r.name.as_str(), "getGameTime" | "getDayTime")
            || r.descriptor != "()J"
            || !args.is_empty()
            || !matches!(receiver, Value::Host(level) if level.kind() == HostKind::GameLevel)
            || self.game_event.is_none()
        {
            return None;
        }
        self.game_event_call(r, receiver, args)
    }

    /// Only a concrete list with its own storage can answer from this row.
    /// Views, detached sublists and invalidated collections keep their dispatch.
    fn plain_list_size(&self, list: &HostRef) -> Option<i32> {
        let key = list.key();
        if list.kind() != HostKind::Collection
            || !matches!(
                crate::runtime::jar_object::collection_class(key),
                "java/util/ArrayList"
                    | "java/util/LinkedList"
                    | "java/util/Collections$SingletonList"
            )
            || self.set_from_map_views.contains_key(key)
            || self.repeated_collections.contains_key(key)
            || self.view_copies.contains_key(key)
            || self.sub_lists.contains_key(key)
            || self.detached_sub_lists.contains(key)
            || self.synchronized_views.contains_key(key)
            // An immutable value owns its row (None). Only a live view has a backing key.
            || self.unmodifiable_collections.get(key).is_some_and(Option::is_some)
            || self.reversed_views.contains_key(key)
            || self.uncertain_collections.contains(key)
        {
            return None;
        }
        self.mutable_collections
            .get(key)
            .map(|row| row.len() as i32)
    }

    /// At this point the normal pre-record hooks and random-draw boundary have
    /// run. These three concrete receivers have no intervening library model.
    /// Keep the client hook for the two calls whose original route visits it.
    #[inline(never)]
    pub(super) fn common_instance_answer(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        match (r.name.as_str(), receiver, args) {
            ("containsKey", Value::Host(registry), [Value::Host(key)])
                if registry.kind() == HostKind::Registry
                    && key.kind() == HostKind::Identifier
                    && r.owner == "net/minecraft/core/Registry"
                    && r.descriptor == "(Lnet/minecraft/resources/Identifier;)Z" =>
            {
                crate::runtime::host_registry_holder::instance_call(self, r, receiver, args)
            }
            ("post", Value::Ref(Some(bus)), [event @ Value::Host(tag)])
                if bus == "net/minecraftforge/eventbus/api/IEventBus"
                    && bus == &r.owner
                    && tag.kind() == HostKind::PostedEvent
                    && r.descriptor == "(Lnet/minecraftforge/eventbus/api/Event;)Z"
                    && self.game_event.is_none()
                    && self.client.frame.is_none() =>
            {
                Some(
                    self.client_call(r, receiver, args)
                        .unwrap_or_else(|| Ok(Value::Int(i32::from(self.post_event(event))))),
                )
            }
            ("size", Value::Host(list), [])
                if matches!(r.owner.as_str(), "java/util/List" | "java/util/Collection")
                    && r.descriptor == "()I"
                    && self.game_event.is_none()
                    && self.client.frame.is_none() =>
            {
                let size = self.plain_list_size(list)?;
                Some(
                    self.client_call(r, receiver, args)
                        .unwrap_or(Ok(Value::Int(size))),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, FacadeLevel, GameEvent};
    use std::sync::Arc;

    #[test]
    fn linked_level_clock_is_the_general_paths_answer_in_every_firing_state() {
        let dimension = "minecraft:overworld";
        let mut host = StdHost::new();
        let level = StdHost::server_level_handle(dimension);
        for (name, game_time, day_time) in [("getGameTime", 11, 13), ("getDayTime", 17, 19)] {
            let member = MethodRef {
                owner: "net/minecraft/server/level/ServerLevel".into(),
                name: name.into(),
                descriptor: "()J".into(),
            };
            let both = |host: &mut StdHost| {
                let general = format!("{:?}", host.invoke_instance(&member, &level, &[]));
                let linked = format!("{:?}", host.invoke_linked_instance(&member, &level, &[]));
                (general, linked)
            };
            // Without a firing the linked call takes the general path.
            let (general, linked) = both(&mut host);
            assert_eq!(general, linked, "{name} without a firing");
            // A firing that names the level: the linked call reads its clock, and so
            // does the general path.
            let level_fact = FacadeLevel {
                id: dimension.into(),
                game_time,
                day_time,
                ..FacadeLevel::default()
            };
            host.set_game_event_firing(Some(EventFiring::new(
                GameEvent::LevelTickStart,
                Arc::new(EventFacade {
                    levels: vec![level_fact],
                    ..EventFacade::default()
                }),
                EventContext::default(),
            )));
            let expected = if name == "getGameTime" {
                game_time
            } else {
                day_time
            };
            assert_eq!(
                format!("{:?}", host.invoke_linked_instance(&member, &level, &[])),
                format!("{:?}", Ok::<_, NativeError>(Value::Long(expected))),
                "{name} in a firing"
            );
            let (general, linked) = both(&mut host);
            assert_eq!(general, linked, "{name} in a firing");
            // A firing that does not name the level answers the same as the general path.
            host.set_game_event_firing(Some(EventFiring::new(
                GameEvent::LevelTickStart,
                Arc::new(EventFacade::default()),
                EventContext::default(),
            )));
            let (general, linked) = both(&mut host);
            assert_eq!(general, linked, "{name} in a firing without the level");
            host.set_game_event_firing(None);
        }
    }

    /// The rows `invoke_linked_instance` answers itself (a registry's `containsKey`, the Forge
    /// bus's `post` and a plain list's `size`) give `invoke_instance`'s answers, and leave the
    /// host as it does: the same recorded calls, counted calls and posted events.
    #[test]
    fn linked_common_rows_are_the_general_paths_answer() {
        let member = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        const FORGE_BUS: &str = "net/minecraftforge/eventbus/api/IEventBus";
        let contains = member(
            "net/minecraft/core/Registry",
            "containsKey",
            "(Lnet/minecraft/resources/Identifier;)Z",
        );
        let post = member(
            FORGE_BUS,
            "post",
            "(Lnet/minecraftforge/eventbus/api/Event;)Z",
        );
        let size = member("java/util/List", "size", "()I");
        let singleton = member(
            "java/util/Collections",
            "singletonList",
            "(Ljava/lang/Object;)Ljava/util/List;",
        );
        // Two hosts built the same way: one takes the general path, one the linked rows.
        let build = || {
            let mut host = StdHost::with_counted_history();
            let list = host.invoke(&singleton, &[Value::Ref(None)]).unwrap();
            (host, list)
        };
        let (mut general, list) = build();
        let (mut linked, linked_list) = build();
        assert_eq!(list, linked_list);
        let entity_types = crate::runtime::host_registry::registry("minecraft:entity_type");
        let blocks = crate::runtime::host_registry::registry("minecraft:block");
        let id = |path: &str| vec![crate::runtime::host_ids::identifier("minecraft", path)];
        let bus = Value::Ref(Some(FORGE_BUS.into()));
        let cases = [
            (&contains, &entity_types, id("pig")),
            (&contains, &entity_types, id("no_such_mob")),
            (&contains, &blocks, id("stone")),
            (&contains, &blocks, id("no_such_block")),
            (
                &post,
                &bus,
                vec![crate::runtime::host_events::posted_event("linked", false)],
            ),
            (
                &post,
                &bus,
                vec![crate::runtime::host_events::posted_event("linked", true)],
            ),
            (&size, &list, Vec::new()),
        ];
        let mut answers = Vec::new();
        for (member, receiver, args) in &cases {
            let expected = format!("{:?}", general.invoke_instance(member, receiver, args));
            let actual = format!(
                "{:?}",
                linked.invoke_linked_instance(member, receiver, args)
            );
            assert_eq!(
                actual, expected,
                "{}#{} {args:?}",
                member.owner, member.name
            );
            answers.push(actual);
        }
        // The vanilla ids and the list answer; an id outside the vanilla tables is counted
        // on both paths, never answered false.
        let int = |value| format!("{:?}", Ok::<_, NativeError>(Value::Int(value)));
        assert_eq!(answers[0], int(1));
        assert_eq!(answers[2], int(1));
        assert_eq!(answers[6], int(1));
        assert_eq!(
            linked.unknown_host_call_count(),
            2,
            "{:?}",
            linked.unknown_host_calls()
        );
        assert_eq!(linked.calls(), general.calls());
        assert_eq!(linked.unknown_host_calls(), general.unknown_host_calls());
        assert_eq!(linked.posted_event_count(), general.posted_event_count());
        assert_eq!(linked.posted_event_count(), 2);
    }
}
