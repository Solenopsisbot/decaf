//! JVM-owned 26.3 `EntityTypeTest.forClass(Class)`.
//!
//! 26.3 bytecode (javap): `forClass(cls)` is `new EntityTypeTest$1(cls)`, whose constructor stores
//! the class. `tryCast(entity)` is `cls.isInstance(entity) ? entity : null` and `getBaseClass()`
//! reads the class back. The product here is that very shim class with the class in its real
//! field, made through its own constructor route, so its identity and `Object` members are the
//! game's too.
//!
//! `tryCast` asks `Carriers.classIsInstance`, what a mod's own `Class.isInstance` is rewritten to:
//! a counted placeholder, an interface only an unwoven Mixin adds and a host object of unknown
//! class are refused there. `forExactClass` compares `getClass()`, which a host object cannot
//! always answer: it stays with the host, which counts it. So does `tryCast` of a test for `null`,
//! where the game throws a `NullPointerException`.
use super::*;

const TEST: &str = "net/minecraft/world/level/entity/EntityTypeTest";
const FOR_CLASS: &str = "net/minecraft/world/level/entity/EntityTypeTest$1";
const CREATE: &str = "(Ljava/lang/Class;)Lnet/minecraft/world/level/entity/EntityTypeTest;";
const CLASS_DESC: &str = "Ljava/lang/Class;";
/// The field javac made for the captured class.
const CLASS_FIELD: &str = "val$cls";

/// `Handles::record`: this object's class was stored by its answered constructor.
const KIND_TEST: u8 = 39;

pub(crate) enum Call<'l> {
    /// `forClass(cls)`, through the constructor's own route.
    New(JObject<'l>),
    /// `tryCast(entity)`: the test's class and the entity.
    TryCast(JObject<'l>, JObject<'l>),
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::New(class) => {
                Ok(env.new_object(FOR_CLASS, "(Ljava/lang/Class;)V", &[JValue::Object(&class)])?)
            }
            Self::TryCast(class, entity) => {
                let hit = env
                    .call_static_method(
                        "decaf/rt/Carriers",
                        "classIsInstance",
                        "(Ljava/lang/Class;Ljava/lang/Object;)Z",
                        &[JValue::Object(&class), JValue::Object(&entity)],
                    )?
                    .z()?;
                Ok(if hit { entity } else { JObject::null() })
            }
        }
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isEntityTypeTestSurface`).
    fn entity_type_test_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.entity_type_test_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isEntityTypeTestSurface", "()Z", &[])?
            .z()?;
        self.item_values.entity_type_test_surface = Some(known);
        Ok(known)
    }

    /// `None` leaves the call to the host, which counts it.
    pub(super) fn entity_type_test_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        let (owner, name, desc) = (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str());
        if !matches!(
            (owner, name),
            (TEST, "forClass") | (FOR_CLASS, "<init>" | "tryCast" | "getBaseClass")
        ) || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.backend.host().entity_type_tests_exact()
            || !self.entity_type_test_surface(env)?
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if route.kind == RouteKind::Static {
            if !recv.is_null() || (owner, desc, arity) != (TEST, CREATE, 1) {
                return Ok(None);
            }
            let class = self
                .record_operand(env, args.unwrap(), 0, CLASS_DESC)?
                .l()?;
            self.backend.host_calls += 1;
            return Ok(Some(Produced::EntityTypeTest(Call::New(class))));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || owner != FOR_CLASS
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, FOR_CLASS)?
        {
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            return Ok(None);
        };
        let answer = match (name, desc, arity, self.handles.record(id)) {
            ("<init>", "(Ljava/lang/Class;)V", 1, 0) => {
                let class = self.record_operand(env, args.unwrap(), 0, CLASS_DESC)?;
                env.set_field(recv, CLASS_FIELD, CLASS_DESC, class.borrow())?;
                self.handles.mark_record(id, KIND_TEST);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            }
            ("getBaseClass", "()Ljava/lang/Class;", 0, KIND_TEST) => {
                Produced::GlobalObject(env.get_field(recv, CLASS_FIELD, CLASS_DESC)?.l()?)
            }
            ("tryCast", "(Ljava/lang/Object;)Ljava/lang/Object;", 1, KIND_TEST) => {
                let class = env.get_field(recv, CLASS_FIELD, CLASS_DESC)?.l()?;
                if class.is_null() {
                    return Ok(None);
                }
                let entity = env.get_object_array_element(args.unwrap(), 0)?;
                Produced::EntityTypeTest(Call::TryCast(class, entity))
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}
