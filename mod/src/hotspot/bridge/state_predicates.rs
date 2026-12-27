//! JVM-owned 26.3 `StatePropertiesPredicate`: the record, and its builder while it is empty.
//!
//! 26.3 bytecode (javap):
//!
//! * `Builder.properties()` is `new Builder()`; `Builder.<init>()` stores `ImmutableList.builder()`.
//! * `Builder.build()` is `Optional.of(new StatePropertiesPredicate(matchers.build()))`. With
//!   nothing added, Guava's `build()` returns `ImmutableList.of()`.
//! * The record's canonical constructor stores its list, and `properties()` reads it.
//!
//! `hasProperty` reads the property's name and adds a matcher. That is not modelled: it stays with
//! the host, which counts it, and the builder is no longer known to be empty. The other members of
//! the record (`matches`, `checkState`, `toString`, `hashCode`, `equals`) stay with the host too.
use super::*;

const PREDICATE: &str = "net/minecraft/advancements/predicates/StatePropertiesPredicate";
const BUILDER: &str = "net/minecraft/advancements/predicates/StatePropertiesPredicate$Builder";
const CREATE: &str = "()Lnet/minecraft/advancements/predicates/StatePropertiesPredicate$Builder;";
const LIST_DESC: &str = "Ljava/util/List;";

/// `Handles::record` kinds: a builder with no matcher, one that may hold some, and the record.
const KIND_EMPTY: u8 = 35;
const KIND_FILLED: u8 = 36;
const KIND_PREDICATE: u8 = 37;

pub(crate) enum Call {
    /// `Builder.properties()`.
    New,
    /// `build()` of a builder with no matcher.
    Build,
}

impl Call {
    /// Both constructors run through their own routes, which [`State::state_predicate_answer`]
    /// answers in turn.
    pub(super) fn run<'l>(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        match self {
            Self::New => Ok(env.new_object(BUILDER, "()V", &[])?),
            Self::Build => {
                let list = env
                    .call_static_method(
                        "com/google/common/collect/ImmutableList",
                        "of",
                        "()Lcom/google/common/collect/ImmutableList;",
                        &[],
                    )?
                    .l()?;
                let predicate =
                    env.new_object(PREDICATE, "(Ljava/util/List;)V", &[JValue::Object(&list)])?;
                Ok(env
                    .call_static_method(
                        "java/util/Optional",
                        "of",
                        "(Ljava/lang/Object;)Ljava/util/Optional;",
                        &[JValue::Object(&predicate)],
                    )?
                    .l()?)
            }
        }
    }
}

impl State {
    /// The pinned shim classes, checked once per session (`Carriers.isStatePredicateSurface`).
    fn predicate_surface(&mut self, env: &mut JNIEnv) -> Result<bool, Fail> {
        if let Some(known) = self.item_values.predicate_surface {
            return Ok(known);
        }
        let known = env
            .call_static_method("decaf/rt/Carriers", "isStatePredicateSurface", "()Z", &[])?
            .z()?;
        self.item_values.predicate_surface = Some(known);
        Ok(known)
    }

    pub(super) fn state_predicate_answer<'l>(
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
            (BUILDER, "properties" | "<init>" | "hasProperty" | "build")
                | (PREDICATE, "<init>" | "properties")
        ) || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || !self.predicate_surface(env)?
        {
            return Ok(None);
        }
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        let exact = self.backend.host().state_predicates_exact();
        if route.kind == RouteKind::Static {
            if !exact || !recv.is_null() || (owner, desc, arity) != (BUILDER, CREATE, 0) {
                return Ok(None);
            }
            self.backend.host_calls += 1;
            return Ok(Some(Produced::StatePredicate(Call::New)));
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if route.kind != RouteKind::Virtual
            || !java_allocated(receiver)
            || !self.is_instance_of(env, recv, owner)?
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
        let made = self.handles.record(id);
        if (owner, name) == (BUILDER, "hasProperty") {
            // Counted by the host. In the game this builder may now hold a matcher.
            if made == KIND_EMPTY {
                self.handles.mark_record(id, KIND_FILLED);
            }
            return Ok(None);
        }
        if !exact {
            return Ok(None);
        }
        let answer = match (owner, name, desc, arity, made) {
            (BUILDER, "<init>", "()V", 0, 0) => {
                self.handles.mark_record(id, KIND_EMPTY);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            }
            (BUILDER, "build", "()Ljava/util/Optional;", 0, KIND_EMPTY) => {
                Produced::StatePredicate(Call::Build)
            }
            (PREDICATE, "<init>", "(Ljava/util/List;)V", 1, 0) => {
                let list = self.record_operand(env, args.unwrap(), 0, LIST_DESC)?;
                env.set_field(recv, "properties", LIST_DESC, list.borrow())?;
                self.handles.mark_record(id, KIND_PREDICATE);
                Produced::Value(Value::Void, Arc::clone(&route.result))
            }
            (PREDICATE, "properties", "()Ljava/util/List;", 0, KIND_PREDICATE) => {
                Produced::GlobalObject(env.get_field(recv, "properties", LIST_DESC)?.l()?)
            }
            _ => return Ok(None),
        };
        self.backend.host_calls += 1;
        Ok(Some(answer))
    }
}
