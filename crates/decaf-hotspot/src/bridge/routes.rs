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

pub(super) struct Route {
    pub(super) kind: RouteKind,
    pub(super) member: MethodRef,
    pub(super) params: Vec<String>,
    pub(super) result: String,
    pub(super) result_code: u8,
    pub(super) param_codes: Vec<u8>,
    pub(super) direct: Direct,
    pub(super) shape_union: bool,
    pub(super) config_model: bool,
    pub(super) neoforge_listener: bool,
    interface_member: Option<(HostKind, MethodRef)>,
    registration_returns_value: bool,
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
            interface_member: (spec.kind == RouteKind::Virtual)
                .then(|| event_interface(&spec.member))
                .flatten(),
            registration_returns_value: spec.kind == RouteKind::Static
                && spec.member.owner == "net/minecraft/core/Registry"
                && spec.member.name == "register"
                && desc
                    == "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            kind: spec.kind,
            member: spec.member,
            result_code: result.as_bytes()[0],
            param_codes: params.iter().map(|p| p.as_bytes()[0]).collect(),
            params,
            result,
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
}

fn key(kind: RouteKind, method: &MethodRef) -> MemberKey {
    (
        kind,
        method.owner.clone(),
        method.name.clone(),
        method.descriptor.clone(),
    )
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
