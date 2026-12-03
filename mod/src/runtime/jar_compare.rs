//! Natural order (`Comparable.compareTo`) of jar objects, for every modelled
//! comparator, sort and priority queue.
//!
//! The modelled comparators compared jar objects by their marker strings
//! (construction order) or refused them as "not modelled". A record that
//! implements `Comparable` sorts by its own `compareTo` on a JVM, which may
//! count, log or throw: [`Runtime::natural_order`] runs it through the
//! interpreter (javac's `compareTo(Object)` bridge, so the checkcast to the
//! record's type happens as it does on a JVM). An enum constant compares by
//! ordinal (`Enum.compareTo`). A jar object with no `compareTo` body, or a
//! platform value compared with a jar object, is counted as
//! `Comparable#compareTo` and answers `0`.

use super::*;

/// `Comparable.compareTo(Object)`, the erased bridge every implementer has.
const COMPARE_TO: &str = "(Ljava/lang/Object;)I";

impl<H: Host> Runtime<'_, H> {
    pub(crate) fn is_enum_object(&self, value: &Value) -> bool {
        let Some(marker) = crate::runtime::jar_object::object_key(value) else {
            return matches!(value, Value::Ref(Some(text)) if text.starts_with("enum/"));
        };
        self.enum_constants.contains_key(marker)
            || crate::runtime::jar_object::object_class(value)
                .and_then(|class| self.class(class))
                .map(|file| file.super_name.as_str())
                == Some("java/lang/Enum")
    }

    /// `((Comparable) a).compareTo(b)`.
    pub(crate) fn natural_order(&mut self, a: &Value, b: &Value) -> Result<i32, NativeError> {
        // A host handle's natural order is its kind's row (`host_ref.rs`);
        // a kind with none, or a pair it cannot compare, is counted.
        // An object compares by its class's own `compareTo`, below.
        if let Value::Host(handle) = a
            && !crate::runtime::jar_object::is_object_handle(handle)
        {
            // A kind known not to be `Comparable` (an array) fails the
            // `(Comparable)` cast, as `ComparableTimSort` does.
            if handle.instance_of("java/lang/Comparable", self) == Some(false)
                && let Some(class) = handle.class()
            {
                return Err(crate::runtime::checkcast::class_cast_exception(
                    class,
                    "java/lang/Comparable",
                ));
            }
            return match self.host_ref_compare(handle, b)? {
                Some(order) => Ok(order),
                None => self.count_compare_to(),
            };
        }
        // A jar's own `BlockPos`: `Vec3i.compareTo` of its fields
        // (`jar_server_values.rs`), counted where they are not known.
        if let Some(order) = self.jar_server_value_compare(a, b) {
            return order;
        }
        // A jar's `new UUID(msb, lsb)`: `UUID.compareTo` of the halves the host kept
        // (`host_jdk_value.rs`), counted where it kept none.
        if crate::runtime::host_jdk_value::is_uuid_object(a) {
            let theirs =
                crate::runtime::host_jdk_value::uuid_bits_of(b).or_else(|| self.host.constructed_uuid(b));
            return match (self.host.constructed_uuid(a), theirs) {
                (Some(own), Some(theirs)) => Ok(crate::runtime::host_jdk_value::uuid_order(own, theirs)),
                _ => self.count_compare_to(),
            };
        }
        // A JDK object a jar built: Java 25's table says whether its class is `Comparable`
        // (`jdk_object_methods.rs`). One that is not fails `ComparableTimSort`'s cast; one
        // that is runs a body the host does not have: counted.
        if self.interpreted_object_class(a).is_none()
            && let Some(base) = self.jdk_base_class(a)
        {
            if crate::runtime::jdk_object_methods::overrides(
                &base,
                crate::runtime::jdk_object_methods::Member::CompareTo,
            ) == Some(false)
                && let Some(class) = crate::runtime::jar_object::object_class(a)
            {
                return Err(crate::runtime::checkcast::class_cast_exception(
                    class,
                    "java/lang/Comparable",
                ));
            }
            return self.count_compare_to();
        }
        // Enum.compareTo casts the argument to the receiver's exact enum class,
        // then subtracts ordinals. The marker is runtime-owned; a jar String
        // with the same text is classified as String by natural_compare below.
        let enum_info = |value: &Value| {
            let marker = crate::runtime::jar_object::object_key(value)
                .or_else(|| crate::runtime::expect_ref(value).map(|text| text.as_str()))?;
            let class = match value {
                Value::Host(_) => crate::runtime::jar_object::object_class(value)?.to_owned(),
                // A String is never an enum merely because its text has the
                // old marker spelling. Only a marker recorded by the runtime
                // or a known game enum can enter this path.
                Value::Ref(_) => {
                    let class = marker.strip_prefix("enum/")?.rsplit_once('/')?.0;
                    if !self.enum_constants.contains_key(marker)
                        && crate::runtime::game_enum_constants(class).is_none()
                    {
                        return None;
                    }
                    class.to_owned()
                }
                _ => return None,
            };
            let class = self.enum_declaring_class(&class);
            let ordinal = self
                .enum_constants
                .get(marker)
                .map(|(_, ordinal)| *ordinal)
                .or_else(|| {
                    crate::runtime::game_enum_constants(&class)
                        .and_then(|constants| {
                            constants
                                .iter()
                                .position(|name| marker.ends_with(&format!("/{name}")))
                        })
                        .map(|ordinal| ordinal as i32)
                })?;
            Some((class, ordinal))
        };
        if let Some((own_class, own_ordinal)) = enum_info(a) {
            let Some((other_class, other_ordinal)) = enum_info(b) else {
                return self.count_compare_to();
            };
            if own_class != other_class {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/ClassCastException".into(),
                    message: None,
                    frame: None,
                });
            }
            return Ok(own_ordinal - other_ordinal);
        }

        let Some(class) = self.interpreted_object_class(a) else {
            if self.interpreted_object_class(b).is_some() {
                // A platform value's `compareTo` of a jar object: a JVM throws
                // `ClassCastException` or runs code the host does not hold.
                return self.count_compare_to();
            }
            if matches!(b, Value::Ref(None)) && jdk_stream::null_compare_message(a).is_none() {
                return self.count_compare_to();
            }
            return jdk_stream::natural_compare(a, b);
        };
        if let Some((owner, true)) = self.member_owner(&class, "compareTo", COMPARE_TO)
            && self
                .class(&owner)
                .and_then(|file| file.method("compareTo", COMPARE_TO))
                .is_some_and(|method| method.code.is_some())
        {
            return match self.invoke(
                &owner,
                "compareTo",
                COMPARE_TO,
                Some(a.clone()),
                std::slice::from_ref(b),
            )? {
                Value::Int(order) => Ok(order),
                other => Err(NativeError::Metadata(format!(
                    "{owner}.compareTo answered {}",
                    describe_value(&other)
                ))),
            };
        }
        // `Enum.compareTo` is `ordinal - other.ordinal` (same enum class).
        let ordinal = |value: &Value| {
            expect_ref(value)
                .and_then(|marker| self.enum_constants.get(marker))
                .map(|(_, ordinal)| *ordinal)
        };
        if let (Some(left), Some(right)) = (ordinal(a), ordinal(b)) {
            return Ok(left - right);
        }
        self.count_compare_to()
    }

    /// `Enum.compareTo` uses `getDeclaringClass`, so a constant-specific
    /// class body (`E$1`) still compares with ordinary constants of `E`.
    pub(crate) fn enum_declaring_class(&self, class: &str) -> String {
        let mut current = class.to_owned();
        for _ in 0..8 {
            let Some(file) = self.class(&current) else {
                break;
            };
            if file.super_name == "java/lang/Enum" {
                break;
            }
            if file.super_name.is_empty() || file.super_name == current {
                break;
            }
            current = file.super_name.clone();
        }
        current
    }

    /// Count `Comparable.compareTo` as unknown and answer "equal".
    pub(crate) fn count_compare_to(&mut self) -> Result<i32, NativeError> {
        self.host.unknown_operand_call(&MethodRef {
            owner: "java/lang/Comparable".into(),
            name: "compareTo".into(),
            descriptor: COMPARE_TO.into(),
        })?;
        Ok(0)
    }
}
