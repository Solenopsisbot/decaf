//! JDK members proven unable to run user code or reach state beyond their
//! operands (#603 F3/F4). One allow-list, shared by the two places that ask
//! "could this counted call have changed anything a later read observes?":
//!
//! - `reachable_taint.rs`: a counted call on this list cannot mutate what it
//!   cannot reach, so it does not taint every collection reachable from its
//!   operands and the statics. Without this, a counted `Math.clamp(FFF)F`
//!   walked every static and turned clientsort's exact config reads into
//!   counted ones.
//! - `immutable_collections.rs`: such a call cannot touch an identity
//!   collection, so it does not bump the identity epoch.
//!
//! The rule for an entry is strict: its JDK 25 body (checked with `javap -c -p`
//! on Temurin 25.0.5+8; `src.zip` is not shipped) must not call user code,
//! directly or through a virtual call a jar class could override, and must not
//! write any state a mod can observe except what the entry itself records here.
//! Members are listed whole only for `final` value-domain classes whose
//! operands are checked to be primitives, boxes, `null` or plain `String`s, so
//! no jar object, lambda, collection or array can reach the body at all.
//! Everything not on this list stays an opaque call and keeps its taint.

use super::*;

/// What a counted call on the allow-list can do to the reachable graph.
pub(crate) enum PureJdkCall {
    /// Reads only its operands and JDK-private state. Taints nothing.
    ReachesNothing,
    /// Stores its argument in one field of its receiver and nothing else.
    /// The call taints nothing, but the edge it adds must stay visible to
    /// later walks: a later opaque call on the receiver (say `Thread.start`)
    /// can run code that reaches the stored value. `key` is the receiver's
    /// instance-field key the walk follows (`{marker}|owner#nameDesc`).
    StoresField { key: String, value: Value },
}

/// `final` JDK classes whose every member, given only inert operands (see
/// [`Runtime::pure_jdk_operand`]), reaches nothing mutable a mod can see.
/// `final` rules out a jar override; inert operands rule out a callback.
///
/// - `Boolean`, `Byte`, `Short`, `Character`, `Integer`, `Long`, `Float`,
///   `Double`: arithmetic, parsing and formatting over the value itself. The
///   only shared state is JDK-private (the `IntegerCache`/`LongCache` arrays,
///   read only). `Integer.getInteger`/`Long.getLong`/`Boolean.getBoolean`
///   read `System.getProperty`, a read.
/// - `Math`, `StrictMath`: pure arithmetic. `Math.random` advances the
///   generator in the private `RandomNumberGeneratorHolder`, which no mod
///   reference can reach. `Math.clamp(FFF)F`, the clientsort call: `fcmpg`,
///   `Float.isNaN`, `Float.compare`, a `StringBuilder` for the exception
///   message, then `min(max(..))`.
/// - `String`: operations over its own `value` array; the receiver and every
///   argument must be plain `String`s here, so `valueOf(Object)` with a jar
///   object, `format(..., Object[])` and `join(..., Iterable)` never qualify.
///   `intern` writes the JVM's string table, which only identity can observe,
///   and no collection.
/// - `MathContext`, `RoundingMode`: immutable descriptors; `RoundingMode`'s
///   `valueOf(String)` reads `Class.enumConstantDirectory`, a JDK cache.
/// - `java.time`'s `Instant`, `Duration`, `LocalDate`, `LocalTime`,
///   `LocalDateTime`, `Period`, `Year`, `YearMonth`, `MonthDay`, `DayOfWeek`,
///   `Month`, `ZoneOffset`: immutable values. The `now()` family resolves
///   `ZoneId.systemDefault()`; `ZoneRulesProvider.<clinit>` loads providers
///   with `ClassLoader.getSystemClassLoader()` (both the
///   `java.time.zone.DefaultZoneRulesProvider` property and `ServiceLoader`),
///   and a mod's classes are never on the system class loader under Knot or
///   ModLauncher. `ZoneOffset.of` caches in its own private maps.
/// - `UUID`: two longs. `randomUUID` reads a private `SecureRandom`, whose
///   providers come from the `java.security` file via the system/platform
///   loaders, as above.
///
/// Instances of these classes are not inert operands, so only their static
/// members (and `String` members on a plain `String` receiver) ever match.
pub(crate) fn is_pure_value_class(owner: &str) -> bool {
    matches!(
        owner,
        "java/lang/Boolean"
            | "java/lang/Byte"
            | "java/lang/Short"
            | "java/lang/Character"
            | "java/lang/Integer"
            | "java/lang/Long"
            | "java/lang/Float"
            | "java/lang/Double"
            | "java/lang/Math"
            | "java/lang/StrictMath"
            | "java/lang/String"
            | "java/math/MathContext"
            | "java/math/RoundingMode"
            | "java/time/Instant"
            | "java/time/Duration"
            | "java/time/LocalDate"
            | "java/time/LocalTime"
            | "java/time/LocalDateTime"
            | "java/time/Period"
            | "java/time/Year"
            | "java/time/YearMonth"
            | "java/time/MonthDay"
            | "java/time/DayOfWeek"
            | "java/time/Month"
            | "java/time/ZoneOffset"
            | "java/util/UUID"
    )
}

/// `Thread#setUncaughtExceptionHandler(UncaughtExceptionHandler)V`. JDK 25:
///
/// ```text
/// aload_0; aload_1; invokevirtual uncaughtExceptionHandler(UncaughtExceptionHandler)V; return
/// // the package-private `uncaughtExceptionHandler(..)`:
/// aload_0; aload_1; putfield uncaughtExceptionHandler; return
/// ```
///
/// No security-manager check is left in 25, and the handler is stored, never
/// invoked. The setter is not `final`, so this only holds when the receiver
/// is exactly `java.lang.Thread` (a plain `new Thread(...)`); a jar subclass
/// stays opaque even if it inherits the setter. This is the call entityculling
/// makes on its `CullThread` before the reads that #603 started counting.
const THREAD_SET_HANDLER: (&str, &str, &str) = (
    "java/lang/Thread",
    "setUncaughtExceptionHandler",
    "(Ljava/lang/Thread$UncaughtExceptionHandler;)V",
);

/// The private field the setter writes, as the walk keys instance fields.
const THREAD_HANDLER_FIELD: (&str, &str, &str) = (
    "java/lang/Thread",
    "uncaughtExceptionHandler",
    "Ljava/lang/Thread$UncaughtExceptionHandler;",
);

impl<H: Host> Runtime<'_, H> {
    /// An operand that carries no reference to anything mutable or callable:
    /// a primitive, a box, `null`, or a plain `String` that is not a live
    /// stream, builder, collection or view marker.
    pub(crate) fn pure_jdk_operand(&self, value: &Value) -> bool {
        !jar_object::is_object(value)
            && match value {
                Value::Void
                | Value::Int(_)
                | Value::Long(_)
                | Value::Float(_)
                | Value::Boxed(_)
                | Value::Ref(None) => true,
                Value::Ref(Some(text)) => {
                    !self.is_live_stream(text)
                        && !self.string_builders.contains_key(text)
                        && !self.host.holds_collection(value)
                        && !self.host.is_unmodifiable_collection(text)
                        && self.host.view_copy_source(text).is_none()
                        && self.host.reversed_view_source(text).is_none()
                        && self.host.sub_list_link(text).is_none()
                        && value_class::string_shape(text) == value_class::Shape::String
                        && matches!(
                            class_of_text(text).as_deref(),
                            None | Some("java/lang/String")
                        )
                }
                Value::Host(_) => false,
            }
    }

    /// Whether a counted call is a member on the shared allow-list above, and
    /// what it can do. `None` means the call stays fully opaque.
    pub(crate) fn pure_jdk_call(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Option<PureJdkCall> {
        // A class the jar (or a linked jar) defines under a JDK name is not
        // the JDK's class.
        if self.has_class(&r.owner) || self.linked.contains_key(&r.owner) {
            return None;
        }
        if is_pure_value_class(&r.owner)
            && receiver.is_none_or(|value| self.pure_jdk_operand(value))
            && args.iter().all(|value| self.pure_jdk_operand(value))
        {
            return Some(PureJdkCall::ReachesNothing);
        }
        if (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) == THREAD_SET_HANDLER
            && let (Some(thread), [handler]) = (receiver, args)
            && jar_object::object_class(thread) == Some(THREAD_SET_HANDLER.0)
        {
            let (owner, name, descriptor) = THREAD_HANDLER_FIELD;
            let field = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            return instance_field_key(thread, &field).map(|key| PureJdkCall::StoresField {
                key,
                value: handler.clone(),
            });
        }
        None
    }
}
