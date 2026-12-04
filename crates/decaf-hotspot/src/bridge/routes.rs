use horizon_native_java::hotspot_api::{Access, Routes as ModelRoutes};
use horizon_native_java::{HostKind, MethodRef, Value};
use jni::signature::TypeSignature;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RouteKind {
    Static,
    Virtual,
    StaticField,
    InstanceField,
}

/// An entry in the generator-independent link table, in route-ID order.
pub struct RouteSpec {
    pub kind: RouteKind,
    pub member: MethodRef,
}

#[derive(Clone)]
pub(super) struct Route {
    pub(super) kind: RouteKind,
    pub(super) member: MethodRef,
    pub(super) params: Vec<String>,
    /// The declared result type, shared with every answer that carries it.
    pub(super) result: Arc<str>,
    pub(super) result_code: u8,
    pub(super) param_codes: Vec<u8>,
    pub(super) direct: Direct,
    pub(super) shape_union: bool,
    pub(super) config_model: bool,
    pub(super) neoforge_listener: bool,
    /// `InterModComms.getMessages`: the host's queue, filtered by a predicate
    /// that is the mod's own code and runs once the state is released.
    pub(super) imc_read: bool,
    /// The argument a model keeps past the call. The bridge pins that
    /// argument's Java object until the model gives it up.
    pub(super) keeps: Keeps,
    /// Whether any parameter is an array: only then does a call look for a Java
    /// array to import.
    pub(super) has_array_param: bool,
    /// This route's index in H4's model table, once the session bound it. A
    /// member H4 cannot bind has none, and the model path refuses it.
    pub(super) model: Option<i32>,
    /// The index of this route's interface member (see `interface_member`) in
    /// the model table: the call the interpreter makes for a receiver of that kind.
    pub(super) interface_model: Option<i32>,
    pub(super) interface_member: Option<(HostKind, MethodRef)>,
    registration_returns_value: bool,
    /// The real member answers a `String` its receiver (or, for a static field, its class)
    /// keeps in a field, so repeated reads are one Java object. The bridge encodes such an
    /// answer once per receiver (`State::stored_string`).
    pub(super) stored_string: bool,
}

/// What a route's model keeps of its arguments: listeners, consumers, deferred
/// work, attachment handlers and IMC suppliers outlive their last Java
/// reference once they are registered. `unregister` gives the target back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keeps {
    None,
    Argument(usize),
    /// The argument, when the model accepted the call: `InterModComms.sendTo`
    /// keeps its supplier only when it answers `true`.
    Accepted(usize),
    Release(usize),
    /// A builder keeps one handler of each `role`. The argument is pinned, and
    /// the handler the same builder kept before this call is released: the
    /// model no longer holds it.
    Replace {
        argument: usize,
        role: &'static str,
    },
}

/// The classes whose attachment builders keep a handler a mod passed in.
const ATTACHMENT_TYPE: &str = "net/neoforged/neoforge/attachment/AttachmentType";
const ATTACHMENT_BUILDER: &str = "net/neoforged/neoforge/attachment/AttachmentType$Builder";

impl Keeps {
    fn new(kind: RouteKind, m: &MethodRef, params: &[String]) -> Self {
        let reference = |i: usize| params.get(i).is_some_and(|p| p.starts_with('L'));
        let last = params.len().checked_sub(1);
        let bus = matches!(
            m.owner.as_str(),
            "net/neoforged/bus/api/IEventBus"
                | "net/neoforged/bus/EventBus"
                | "net/minecraftforge/eventbus/api/IEventBus"
        );
        if kind == RouteKind::Virtual && bus {
            return match (m.name.as_str(), params.len()) {
                ("addListener", 1) if reference(0) => Self::Argument(0),
                ("addListener", 2) if reference(1) => Self::Argument(1),
                ("register", 1) if reference(0) => Self::Argument(0),
                ("unregister", 1) if reference(0) => Self::Release(0),
                ("enqueueWork", 1) if reference(0) => Self::Argument(0),
                _ => Self::None,
            };
        }
        // Work a lifecycle event queues. The host runs it at the next stage.
        if kind == RouteKind::Virtual
            && m.name == "enqueueWork"
            && m.owner.starts_with("net/neoforged/fml/event/lifecycle/")
            && let Some(last) = last
            && reference(last)
        {
            return Self::Argument(last);
        }
        // A `DeferredRegister` entry's supplier. The host records it; a loader
        // that runs mod bytecode may run it later.
        if kind == RouteKind::Virtual
            && m.owner == "net/neoforged/neoforge/registries/DeferredRegister"
            && m.name == "register"
            && let Some(last) = last
            && params[last].starts_with("Ljava/util/function/")
        {
            return Self::Argument(last);
        }
        // Every Fabric API event registers its listener through one `register`.
        if m.name == "register"
            && params.len() == 1
            && reference(0)
            && (m.owner.starts_with("net/fabricmc/fabric/api/")
                || m.owner == "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent")
        {
            return Self::Argument(0);
        }
        if let Some(last) = last
            && kind == RouteKind::Static
            && m.owner == "net/neoforged/fml/InterModComms"
            && matches!(m.name.as_str(), "send" | "sendTo")
            && params[last] == "Ljava/util/function/Supplier;"
        {
            return Self::Accepted(last);
        }
        // A NeoForge attachment type keeps its default supplier and, through
        // the builder, the handlers a mod gives it. A holder's `getData`,
        // `hasData` or `removeData` keeps nothing: its argument is the type.
        // Fabric's `AttachmentRegistry` keeps only a codec's label, so it
        // pins nothing either.
        let function = |i: usize| {
            params
                .get(i)
                .is_some_and(|p| p.starts_with("Ljava/util/function/"))
        };
        if kind == RouteKind::Static
            && m.owner == ATTACHMENT_TYPE
            && params.len() == 1
            && function(0)
            && matches!(m.name.as_str(), "builder" | "serializable")
        {
            return Self::Argument(0);
        }
        if kind == RouteKind::Virtual && m.owner == ATTACHMENT_BUILDER {
            let is = |i: usize, ty: &str| params.get(i).is_some_and(|p| p == ty);
            let handler = match (m.name.as_str(), params.len()) {
                ("serialize", 2)
                    if is(0, "Lcom/mojang/serialization/MapCodec;")
                        && is(1, "Ljava/util/function/Predicate;") =>
                {
                    Some((1, "predicate"))
                }
                ("copyHandler", 1) => Some((0, "copyHandler")),
                ("sync", 1) => Some((0, "sync")),
                ("sync", 2)
                    if is(0, "Ljava/util/function/BiPredicate;")
                        && params[1].starts_with("Lnet/minecraft/network/codec/StreamCodec") =>
                {
                    Some((1, "sync"))
                }
                _ => None,
            };
            return handler.map_or(Self::None, |(argument, role)| Self::Replace {
                argument,
                role,
            });
        }
        Self::None
    }
}

impl Route {
    fn new(spec: RouteSpec) -> Result<Self, String> {
        let desc = &spec.member.descriptor;
        let (params, result) = match spec.kind {
            RouteKind::Static | RouteKind::Virtual => {
                if !desc.starts_with('(') {
                    return Err(format!("invalid method descriptor {desc}"));
                }
                TypeSignature::from_str(desc).map_err(|e| e.to_string())?;
                crate::facts::split_method(desc)
            }
            RouteKind::StaticField | RouteKind::InstanceField => {
                TypeSignature::from_str(format!("(){desc}")).map_err(|e| e.to_string())?;
                (Vec::new(), desc.clone())
            }
        };
        Ok(Self {
            direct: Direct::new(spec.kind, &spec.member),
            shape_union: spec.kind == RouteKind::Static
                && spec.member.owner == "net/minecraft/world/phys/shapes/Shapes"
                && spec.member.name == "or"
                && desc
                    == "(Lnet/minecraft/world/phys/shapes/VoxelShape;[Lnet/minecraft/world/phys/shapes/VoxelShape;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
            config_model: spec.member.owner == "net/neoforged/neoforge/common/ModConfigSpec"
                || spec
                    .member
                    .owner
                    .starts_with("net/neoforged/neoforge/common/ModConfigSpec$")
                || (spec.member.owner == "net/neoforged/fml/ModContainer"
                    && spec.member.name == "registerConfig"),
            neoforge_listener: spec.kind == RouteKind::Virtual
                && matches!(
                    spec.member.owner.as_str(),
                    "net/neoforged/bus/api/IEventBus" | "net/neoforged/bus/EventBus"
                )
                && matches!(
                    spec.member.name.as_str(),
                    "addListener" | "register" | "unregister"
                ),
            imc_read: spec.kind == RouteKind::Static
                && spec.member.owner == "net/neoforged/fml/InterModComms"
                && spec.member.name == "getMessages"
                && matches!(
                    desc.as_str(),
                    "(Ljava/lang/String;)Ljava/util/stream/Stream;"
                        | "(Ljava/lang/String;Ljava/util/function/Predicate;)Ljava/util/stream/Stream;"
                ),
            keeps: Keeps::new(spec.kind, &spec.member, &params),
            has_array_param: params.iter().any(|p| p.starts_with('[')),
            model: None,
            interface_model: None,
            interface_member: (spec.kind == RouteKind::Virtual)
                .then(|| event_interface(&spec.member))
                .flatten(),
            registration_returns_value: spec.kind == RouteKind::Static
                && spec.member.owner == "net/minecraft/core/Registry"
                && spec.member.name == "register"
                && desc
                    == "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            stored_string: stored_string(spec.kind, &spec.member),
            kind: spec.kind,
            member: spec.member,
            result_code: result.as_bytes()[0],
            param_codes: params.iter().map(|p| p.as_bytes()[0]).collect(),
            params,
            result: result.into(),
        })
    }

    pub(super) fn reference_result(&self) -> bool {
        matches!(self.result_code, b'L' | b'[')
    }

    pub(super) fn host_member(&self, receiver: Option<&Value>) -> &MethodRef {
        match (&self.interface_member, receiver) {
            (Some((kind, member)), Some(Value::Host(handle))) if handle.kind() == *kind => member,
            _ => &self.member,
        }
    }

    pub(super) fn returns_registered_object(&self, answer: &Value, args: &[Value]) -> bool {
        self.registration_returns_value
            && matches!(
                (answer, args),
                (Value::Host(answer), [Value::Host(registry), Value::Host(id), Value::Host(object)])
                    if registry.kind() == HostKind::Registry && id.kind() == HostKind::Identifier
                        && answer.origin() == object.origin()
            )
    }
}

fn event_interface(member: &MethodRef) -> Option<(HostKind, MethodRef)> {
    let (kind, owner) = match (
        member.owner.as_str(),
        member.name.as_str(),
        member.descriptor.as_str(),
    ) {
        (
            "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent",
            "register",
            "(Ljava/lang/Object;)V" | "(Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)V",
        )
        | (
            "net/fabricmc/fabric/impl/base/event/ArrayBackedEvent",
            "invoker",
            "()Ljava/lang/Object;",
        ) => (HostKind::FabricEvent, "net/fabricmc/fabric/api/event/Event"),
        ("net/neoforged/bus/EventBus", "addListener" | "register" | "unregister", _) => {
            (HostKind::NeoForgeBus, "net/neoforged/bus/api/IEventBus")
        }
        _ => return None,
    };
    Some((
        kind,
        MethodRef {
            owner: owner.into(),
            ..member.clone()
        },
    ))
}

/// These exact operand shapes are owned by StdHost. Other shapes keep the
/// runtime model path, including receiver types that a mod could override.
#[derive(Clone)]
pub(super) enum Direct {
    None,
    Coordinate,
    RegistryContains,
    ForgePost,
    ListSize,
    LevelTime,
}

impl Direct {
    fn new(kind: RouteKind, m: &MethodRef) -> Self {
        if kind != RouteKind::Virtual {
            return Self::None;
        }
        match (m.owner.as_str(), m.name.as_str(), m.descriptor.as_str()) {
            (
                "net/minecraft/core/BlockPos" | "net/minecraft/core/Vec3i",
                "getX" | "getY" | "getZ",
                "()I",
            ) => Self::Coordinate,
            (
                "net/minecraft/core/Registry",
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
            ) => Self::RegistryContains,
            (
                "net/minecraftforge/eventbus/api/IEventBus",
                "post",
                "(Lnet/minecraftforge/eventbus/api/Event;)Z",
            ) => Self::ForgePost,
            ("java/util/List" | "java/util/Collection", "size", "()I") => Self::ListSize,
            (
                "net/minecraft/server/level/ServerLevel"
                | "net/minecraft/world/level/Level"
                | "net/minecraft/world/level/LevelAccessor",
                "getGameTime" | "getDayTime",
                "()J",
            ) => Self::LevelTime,
            _ => Self::None,
        }
    }

    pub(super) fn accepts(&self, receiver: &Value, args: &[Value]) -> bool {
        match (self, receiver, args) {
            (Self::Coordinate, Value::Host(pos), []) => {
                pos.kind() == HostKind::GameValue && pos.key().starts_with("block-pos/")
            }
            (Self::RegistryContains, Value::Host(registry), [Value::Host(key)]) => {
                registry.kind() == HostKind::Registry && key.kind() == HostKind::Identifier
            }
            (Self::ForgePost, Value::Ref(Some(bus)), [Value::Host(event)]) => {
                bus == "net/minecraftforge/eventbus/api/IEventBus"
                    && event.kind() == HostKind::PostedEvent
            }
            (Self::ListSize, Value::Host(list), []) => {
                list.kind() == HostKind::Collection
                    && list.class() == Some("java/util/Collections$SingletonList")
            }
            (Self::LevelTime, Value::Host(level), []) => level.kind() == HostKind::GameLevel,
            _ => false,
        }
    }
}

type MemberKey = (RouteKind, String, String, String);

#[derive(Default)]
pub(super) struct Routes {
    entries: Vec<Arc<Route>>,
    by_member: HashMap<MemberKey, i32>,
}

impl Routes {
    pub(super) fn from_table(table: impl IntoIterator<Item = RouteSpec>) -> Result<Self, String> {
        let mut routes = Self::default();
        for spec in table {
            routes.append(spec)?;
        }
        Ok(routes)
    }

    pub(super) fn get(&self, id: i32) -> Option<&Arc<Route>> {
        self.entries.get(id as usize)
    }

    /// How many routes the table holds.
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    fn append(&mut self, spec: RouteSpec) -> Result<i32, String> {
        let id = i32::try_from(self.entries.len()).map_err(|e| e.to_string())?;
        let route = Route::new(spec)?;
        self.by_member
            .entry(key(route.kind, &route.member))
            .or_insert(id);
        self.entries.push(Arc::new(route));
        Ok(id)
    }

    pub(super) fn link(&mut self, spec: RouteSpec) -> Result<i32, String> {
        if let Some(id) = self.by_member.get(&key(spec.kind, &spec.member)) {
            return Ok(*id);
        }
        self.append(spec)
    }

    /// Bind every route into H4's model table and remember each one's index
    /// there. Reads bind as field reads: a write has no model route yet.
    pub(super) fn bind_models(
        &mut self,
        models: &mut ModelRoutes,
        interface: impl Fn(&str) -> bool,
    ) {
        for entry in &mut self.entries {
            let route = std::sync::Arc::make_mut(entry);
            let access = match route.kind {
                RouteKind::Static => Access::Static,
                RouteKind::Virtual if route.member.name == "<init>" => Access::Constructor,
                RouteKind::Virtual if interface(&route.member.owner) => Access::Interface,
                RouteKind::Virtual => Access::Virtual,
                RouteKind::StaticField => Access::GetStatic,
                RouteKind::InstanceField => Access::GetField,
            };
            route.model = models
                .bind(access, route.member.clone())
                .ok()
                .map(|id| id.index());
            if let Some((_, member)) = &route.interface_member {
                route.interface_model = models
                    .bind(access, member.clone())
                    .ok()
                    .map(|id| id.index());
            }
        }
    }

    /// The table's first row for a declared method, static or virtual: the ID a
    /// generated stub carries. Used when an inherited call's site is linked.
    pub(super) fn declared(&self, owner: &str, name: &str, descriptor: &str) -> Option<i32> {
        [RouteKind::Static, RouteKind::Virtual]
            .into_iter()
            .find_map(|kind| {
                self.by_member
                    .get(&key_text(kind, owner, name, descriptor))
                    .copied()
            })
    }
}

fn key_text(kind: RouteKind, owner: &str, name: &str, descriptor: &str) -> MemberKey {
    (
        kind,
        owner.to_owned(),
        name.to_owned(),
        descriptor.to_owned(),
    )
}

fn key(kind: RouteKind, method: &MethodRef) -> MemberKey {
    key_text(kind, &method.owner, &method.name, &method.descriptor)
}

/// Accessors whose real body is `getfield; areturn` of a `String` field, so every call on one
/// receiver answers the same object. Each was checked with `javap -c -p` on the 26.3 server jar.
/// An accessor that builds its answer (`Identifier#toString`, `toLanguageKey`, `Component#getString`)
/// answers a new `String` on each call, as the bridge already does, and is not listed.
const STORED_STRING_ACCESSORS: &[(&str, &str)] = &[
    ("net/minecraft/resources/Identifier", "getPath"),
    ("net/minecraft/resources/Identifier", "getNamespace"),
];

/// Whether a route's answer is a `String` the real JVM keeps in a field (see
/// `Route::stored_string`): a `String` field read, or a listed accessor.
fn stored_string(kind: RouteKind, member: &MethodRef) -> bool {
    match kind {
        RouteKind::StaticField | RouteKind::InstanceField => {
            member.descriptor == "Ljava/lang/String;"
        }
        RouteKind::Virtual => {
            member.descriptor == "()Ljava/lang/String;"
                && STORED_STRING_ACCESSORS.contains(&(member.owner.as_str(), member.name.as_str()))
        }
        RouteKind::Static => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn virtual_route(name: &str, descriptor: &str) -> RouteSpec {
        RouteSpec {
            kind: RouteKind::Virtual,
            member: MethodRef {
                owner: "probe/Owner".into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        }
    }

    #[test]
    fn routes_that_keep_a_callback_name_its_argument() {
        let keeps = |owner: &str, name: &str, descriptor: &str, kind| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap()
            .keeps
        };
        let bus = "net/neoforged/bus/api/IEventBus";
        assert_eq!(
            keeps(
                bus,
                "addListener",
                "(Ljava/util/function/Consumer;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                bus,
                "addListener",
                "(Ljava/lang/Class;Ljava/util/function/Consumer;)V",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        assert_eq!(
            keeps(
                bus,
                "unregister",
                "(Ljava/lang/Object;)V",
                RouteKind::Virtual
            ),
            Keeps::Release(0)
        );
        assert_eq!(
            keeps(
                bus,
                "post",
                "(Lnet/neoforged/bus/api/Event;)Z",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "net/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents",
                "register",
                "(Lnet/fabricmc/fabric/api/event/lifecycle/v1/ServerTickEvents$StartTick;)V",
                RouteKind::Static
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                "net/neoforged/fml/InterModComms",
                "sendTo",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/util/function/Supplier;)Z",
                RouteKind::Static
            ),
            Keeps::Accepted(2)
        );
        // Work a lifecycle event queues, and a `DeferredRegister` entry's supplier.
        assert_eq!(
            keeps(
                "net/neoforged/fml/event/lifecycle/ParallelDispatchEvent",
                "enqueueWork",
                "(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;",
                RouteKind::Virtual
            ),
            Keeps::Argument(0)
        );
        assert_eq!(
            keeps(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "register",
                "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;",
                RouteKind::Virtual
            ),
            Keeps::Argument(1)
        );
        // A registration without a callback keeps nothing.
        assert_eq!(
            keeps(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "register",
                "(Lnet/neoforged/bus/api/IEventBus;)V",
                RouteKind::Virtual
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "net/neoforged/fml/InterModComms",
                "getMessages",
                "(Ljava/lang/String;Ljava/util/function/Predicate;)Ljava/util/stream/Stream;",
                RouteKind::Static
            ),
            Keeps::None
        );
        // A primitive-only call, and a registration outside the loader APIs, keep nothing.
        assert_eq!(
            keeps(
                "net/minecraft/core/BlockPos",
                "register",
                "(I)V",
                RouteKind::Static
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                "com/example/Mod",
                "register",
                "(Ljava/lang/Object;)V",
                RouteKind::Static
            ),
            Keeps::None
        );
    }

    #[test]
    fn attachment_calls_pin_only_what_a_model_stores() {
        let keeps = |owner: &str, name: &str, descriptor: &str, kind| {
            Route::new(RouteSpec {
                kind,
                member: MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            })
            .unwrap()
            .keeps
        };
        let virtual_ = RouteKind::Virtual;
        let static_ = RouteKind::Static;
        let holder = "net/neoforged/neoforge/attachment/IAttachmentHolder";
        let r#type = "net/neoforged/neoforge/attachment/AttachmentType";
        let builder = "net/neoforged/neoforge/attachment/AttachmentType$Builder";
        let attachment_type = "Lnet/neoforged/neoforge/attachment/AttachmentType;";
        // A holder's calls keep nothing: their argument is the type, not a callback.
        for name in ["getData", "getExistingDataOrNull", "hasData", "removeData"] {
            assert_eq!(
                keeps(
                    holder,
                    name,
                    &format!("({attachment_type})Ljava/lang/Object;"),
                    virtual_
                ),
                Keeps::None,
                "{name}"
            );
        }
        assert_eq!(
            keeps(
                holder,
                "setData",
                &format!("({attachment_type}Ljava/lang/Object;)Ljava/lang/Object;"),
                virtual_
            ),
            Keeps::None
        );
        // Fabric's registry keeps a codec's label, not the serializer object.
        let fabric = "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry";
        assert_eq!(
            keeps(
                fabric,
                "createPersistent",
                "(Lnet/minecraft/resources/Identifier;Lnet/fabricmc/fabric/api/attachment/v1/IAttachmentSerializer;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
                static_
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(
                fabric,
                "create",
                "(Lnet/minecraft/resources/Identifier;Ljava/util/function/Consumer;)Lnet/fabricmc/fabric/api/attachment/v1/AttachmentType;",
                static_
            ),
            Keeps::None
        );
        // NeoForge's builder family keeps the default supplier and its handlers.
        for name in ["builder", "serializable"] {
            for function in [
                "Ljava/util/function/Supplier;",
                "Ljava/util/function/Function;",
            ] {
                assert_eq!(
                    keeps(r#type, name, &format!("({function})L{builder};"), static_),
                    Keeps::Argument(0),
                    "{name}{function}"
                );
            }
        }
        let builder_type = format!("L{builder};");
        assert_eq!(
            keeps(
                builder,
                "serialize",
                &format!("(Lcom/mojang/serialization/MapCodec;){builder_type}"),
                virtual_
            ),
            Keeps::None,
            "a codec's key is stored, not the codec object"
        );
        let replace = |name: &str, descriptor: &str, argument, role| {
            assert_eq!(
                keeps(builder, name, descriptor, virtual_),
                Keeps::Replace { argument, role },
                "{name}{descriptor}"
            );
        };
        replace(
            "serialize",
            &format!(
                "(Lcom/mojang/serialization/MapCodec;Ljava/util/function/Predicate;){builder_type}"
            ),
            1,
            "predicate",
        );
        replace(
            "copyHandler",
            &format!("(Lnet/neoforged/neoforge/attachment/IAttachmentCopyHandler;){builder_type}"),
            0,
            "copyHandler",
        );
        replace(
            "sync",
            &format!("(Lnet/neoforged/neoforge/attachment/AttachmentSyncHandler;){builder_type}"),
            0,
            "sync",
        );
        replace(
            "sync",
            &format!("(Lnet/minecraft/network/codec/StreamCodec;){builder_type}"),
            0,
            "sync",
        );
        replace(
            "sync",
            &format!(
                "(Ljava/util/function/BiPredicate;Lnet/minecraft/network/codec/StreamCodec;){builder_type}"
            ),
            1,
            "sync",
        );
        // A serializer object is kept by its class name only.
        assert_eq!(
            keeps(
                builder,
                "serialize",
                &format!(
                    "(Lnet/neoforged/neoforge/attachment/IAttachmentSerializer;){builder_type}"
                ),
                virtual_
            ),
            Keeps::None
        );
        assert_eq!(
            keeps(builder, "build", &format!("(){attachment_type}"), virtual_),
            Keeps::None
        );
    }

    #[test]
    fn preserves_row_ids_and_links_new_members_once() {
        let mut routes = Routes::from_table([
            virtual_route("first", "()J"),
            virtual_route("first", "()J"),
            virtual_route("unknown", "([D)Ljava/lang/Object;"),
        ])
        .unwrap();
        assert_eq!(routes.get(1).unwrap().member.name, "first");
        let unknown = routes.get(2).unwrap();
        assert_eq!(unknown.param_codes, [b'[']);
        assert!(unknown.reference_result());
        assert_eq!(routes.link(virtual_route("first", "()J")).unwrap(), 0);
        assert_eq!(routes.link(virtual_route("external", "()I")).unwrap(), 3);
        assert_eq!(routes.link(virtual_route("external", "()I")).unwrap(), 3);
        assert!(routes.link(virtual_route("bad", "I")).is_err());
    }
}
