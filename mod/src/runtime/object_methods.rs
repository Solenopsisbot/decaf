//! `equals` and `hashCode` as the JVM runs them, for the values the JDK's
//! collections and `Objects` helpers compare.
//!
//! The interpreter keeps values untyped: a `String` is its text, a box is a
//! number, an object is its `class#n` marker. Comparing two values by their
//! marker is Java's answer only for a value whose class keeps `Object.equals`.
//! A record, or a jar class with its own `equals`, compares by value on a JVM,
//! and its `hashCode` is whatever its body computes. This module answers both
//! the JVM way:
//!
//! * [`Runtime::java_equals`] is `a.equals(b)`: the jar's own body when the
//!   class has one (run through the interpreter, so a side effect or an
//!   exception happens as it would), the value's own equality for a string or
//!   a box, and identity for everything else.
//! * [`Runtime::java_hash`] is `Objects.hashCode(o)`: the jar's body, the
//!   JDK's formula for a string, a box and a host list/set/map, and `None`
//!   when the answer is an identity hash (`Object.hashCode`, `Enum.hashCode`,
//!   `System.identityHashCode`), which no run can reproduce.
//! * A record's generated `equals`/`hashCode`/`toString` follow
//!   `java.lang.runtime.ObjectMethods` (JDK 25) exactly: the components are
//!   read from the record's **fields** (the bootstrap's getter handles, never
//!   the accessors), `hashCode` folds `31 * h + hash(c)` over the components
//!   in declaration order starting from `0`, and `equals` is `this == o`, then
//!   `o instanceof R`, then the components compared **last to first** (the
//!   bootstrap nests one `guardWithTest` per component around the previous
//!   ones), each reference component with `Objects.equals`.
//! * `Objects.equals`/`hashCode`/`hash` and `Arrays.hashCode(Object[])` use
//!   the two above, and a direct read of an identity hash is counted instead
//!   of answered with a made-up number.
//!
//! [`Runtime::pure_equality`] says whether running a value's `equals` and
//! `hashCode` can have an observable effect. A string, a box, an identity
//! object and a record whose components are all pure cannot, so a model may
//! ask about them in any order and as often as it likes; anything else must
//! be asked exactly when and as often as the JDK asks.

use super::*;

/// `Object.equals(Object)`.
pub(crate) const EQUALS: &str = "(Ljava/lang/Object;)Z";
/// `Object.hashCode()`.
pub(crate) const HASH_CODE: &str = "()I";
/// How deep [`Runtime::pure_equality`] follows record components.
const MAX_PURITY_DEPTH: usize = 8;

/// Whose `equals` and `hashCode` a value runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Equality {
    Null,
    /// A `String` or a box: compared and hashed by value, with no jar code.
    Platform,
    /// `Object`'s `equals` and `hashCode`: an enum constant, or a jar object
    /// whose class overrides neither.
    Identity,
    /// A jar object with a body of its own for `equals` and/or `hashCode`
    /// (`None` keeps `Object`'s member for that one).
    Jar {
        equals: Option<String>,
        hash_code: Option<String>,
    },
    /// A value the host models (a collection, a builder, a game object): the
    /// host keeps comparing it by marker, as before.
    Host,
}

/// Whether `class` is a fastutil entry class (`AbstractObject2BooleanMap$BasicEntry`,
/// `Object2BooleanMap$Entry`).
pub(crate) fn fastutil_entry_class(class: &str) -> bool {
    class.starts_with("it/unimi/dsi/fastutil/")
        && class
            .rsplit(['/', '$'])
            .next()
            .is_some_and(|simple| simple.contains("Entry"))
}

/// `hashCode()` of a box: `Boolean`'s 1231/1237, the value of an
/// `Integer`/`Short`/`Byte`, the code unit of a `Character`, a `Float`'s
/// `floatToIntBits`.
fn boxed_hash(boxed: Boxed) -> i32 {
    match boxed {
        Boxed::Boolean(true) => 1231,
        Boxed::Boolean(false) => 1237,
        Boxed::Float(bits) => java_float_bits(f64::from(f32::from_bits(bits))) as i32,
        other => other.int(),
    }
}

/// `hashCode()` of a value the runtime holds as itself (a box): `None` for
/// a reference, whose hash its own class decides.
pub(crate) fn platform_hash(value: &Value) -> Option<i32> {
    match value {
        // An `Integer` (a `Boolean` stored as an int hashes 1231/1237 on a
        // JVM: the runtime cannot tell the two apart).
        Value::Int(value) => Some(*value),
        Value::Long(value) => Some(long_hash(*value)),
        // A bare floating-point value is a `Double` (a `Float` is boxed).
        Value::Float(value) => Some(double_hash(*value)),
        Value::Boxed(boxed) => Some(boxed_hash(*boxed)),
        _ => None,
    }
}

/// `Long.hashCode(v)`.
pub(crate) fn long_hash(value: i64) -> i32 {
    (value ^ ((value as u64) >> 32) as i64) as i32
}

/// `Double.hashCode(v)`: the canonical bits, folded like a `long`.
pub(crate) fn double_hash(value: f64) -> i32 {
    long_hash(java_double_bits(value) as i64)
}

/// The host's unmodifiable-collection and value markers keep `Object`'s
/// owner names; these are the JDK classes whose `equals` and `hashCode` are
/// `Object`'s identity members.
fn keeps_object_members(owner: &str) -> bool {
    matches!(
        owner,
        "java/lang/Object" | "java/lang/Record" | "java/lang/Enum"
    )
}

/// A generated record member's `invokedynamic` index: javac compiles a
/// record's implicit `equals`/`hashCode`/`toString` to `aload_0 [aload_1]
/// invokedynamic #i 0 0 <return>`, with `ObjectMethods.bootstrap` behind `#i`.
pub(crate) fn generated_record_site(file: &ClassFile, name: &str, descriptor: &str) -> Option<u16> {
    let code = file.method(name, descriptor)?.code.as_deref()?;
    let rest = code.strip_prefix(&[0x2a])?;
    let rest = rest.strip_prefix(&[0x2b]).unwrap_or(rest);
    let [0xba, high, low, 0, 0, 0xac | 0xb0] = rest else {
        return None;
    };
    let index = u16::from_be_bytes([*high, *low]);
    file.record_component_names(index).map(|_| index)
}

/// One record component as `ObjectMethods` sees it: its name and the field
/// its getter handle reads.
struct Component {
    name: String,
    field: MethodRef,
}

/// The components an `ObjectMethods.bootstrap` call site names: the
/// `;`-separated names (its second static argument) paired with the
/// `REF_getField` handles that follow.
fn record_components(file: &ClassFile, index: u16) -> Option<Vec<Component>> {
    let names = file.record_component_names(index)?;
    let bootstrap = match file.pool.get(index as usize) {
        Some(Cp::InvokeDynamic { bootstrap, .. }) => {
            file.bootstrap_methods.get(*bootstrap as usize)?
        }
        _ => return None,
    };
    // `names` is `""` for a record without components.
    let names = names.into_iter().filter(|name| !name.is_empty());
    let getters = bootstrap.arguments.get(2..)?;
    let mut components = Vec::new();
    for (name, getter) in names.zip(getters) {
        let field = match file.pool.get(*getter as usize) {
            Some(Cp::MethodHandle {
                reference_index, ..
            }) => file.field_ref(*reference_index).ok()?,
            _ => return None,
        };
        components.push(Component {
            name: name.clone(),
            field,
        });
    }
    Some(components)
}

impl<H: Host> Runtime<'_, H> {
    /// The jar class of an object this run built whose class the interpreter
    /// runs (not a host- or library-modelled copy).
    pub(crate) fn interpreted_object_class(&self, value: &Value) -> Option<String> {
        let class = crate::runtime::jar_object::object_class(value)?;
        (!self.host.models_class(class)
            && !jvm_dispatch::library_modelled(class)
            && self.class(class).is_some())
        .then(|| class.to_owned())
    }

    /// Whether `value` is an object of a fastutil entry class (`new BasicEntry<>(k, v)`) this
    /// runtime does not run: the library's own `equals` and `hashCode` (`BasicEntry` compares
    /// and hashes by its key and value, equal to any entry that holds the same ones) are not
    /// modelled, and the identity answer an object of an unknown class gets would be wrong.
    pub(crate) fn fastutil_library_entry(&self, value: &Value) -> bool {
        crate::runtime::jar_object::object_class(value).is_some_and(fastutil_entry_class)
            && self.interpreted_object_class(value).is_none()
    }

    /// Whose `equals` and `hashCode` `value` runs.
    pub(crate) fn equality_of(&self, value: &Value) -> Equality {
        let marker = match value {
            Value::Ref(None) => return Equality::Null,
            Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Boxed(_) => {
                return Equality::Platform;
            }
            // An object runs its class's members, read below by its key.
            Value::Host(handle) if crate::runtime::jar_object::is_object_handle(handle) => handle.key(),
            Value::Void | Value::Host(_) => return Equality::Host,
            Value::Ref(Some(marker)) => marker,
        };
        if let Some(class) = self.interpreted_object_class(value) {
            let member = |name: &str, descriptor: &str| -> Result<Option<String>, ()> {
                match self.member_owner(&class, name, descriptor) {
                    Some((owner, true)) => Ok(Some(owner)),
                    Some((owner, false)) if keeps_object_members(&owner) => Ok(None),
                    // A JDK superclass with its own members (`extends
                    // AbstractList`, `extends HashMap`): the host's model.
                    _ => Err(()),
                }
            };
            return match (member("equals", EQUALS), member("hashCode", HASH_CODE)) {
                (Ok(None), Ok(None)) => Equality::Identity,
                (Ok(equals), Ok(hash_code)) => Equality::Jar { equals, hash_code },
                _ => Equality::Host,
            };
        }
        if self.enum_constants.contains_key(marker) {
            return Equality::Identity;
        }
        if matches!(value, Value::Ref(_)) && value_class::is_plain_string(marker) {
            return Equality::Platform;
        }
        Equality::Host
    }

    /// Whether running `value`'s `equals` and `hashCode` has no observable
    /// effect: a string, a box, `null`, an identity object, and a record whose
    /// generated members compare only pure components.
    pub(crate) fn pure_equality(&self, value: &Value) -> bool {
        self.pure_equality_at(value, 0)
    }

    fn pure_equality_at(&self, value: &Value, depth: usize) -> bool {
        match self.equality_of(value) {
            Equality::Null | Equality::Platform | Equality::Identity => true,
            Equality::Host => {
                // A game id compares and hashes by its key (`host_ids.rs`).
                crate::runtime::host_ids::pure_equality(value)
                    || is_map_entry(value)
                        && self
                            .host
                            .map_entry_parts(value)
                            .is_some_and(|(key, entry)| {
                                self.pure_equality_at(&key, depth + 1)
                                    && self.pure_equality_at(&entry, depth + 1)
                            })
            }
            Equality::Jar { equals, hash_code } => {
                if depth >= MAX_PURITY_DEPTH {
                    return false;
                }
                let Some(class) = self.interpreted_object_class(value) else {
                    return false;
                };
                // Both members must be the record's generated ones.
                if equals.as_deref() != Some(class.as_str())
                    || hash_code.as_deref() != Some(class.as_str())
                {
                    return false;
                }
                let Some(file) = self.class(&class) else {
                    return false;
                };
                let (Some(index), Some(_)) = (
                    generated_record_site(file, "equals", EQUALS),
                    generated_record_site(file, "hashCode", HASH_CODE),
                ) else {
                    return false;
                };
                let Some(components) = record_components(file, index) else {
                    return false;
                };
                components.iter().all(|component| {
                    let field = self.record_field(value, &component.field);
                    self.pure_equality_at(&field, depth + 1)
                })
            }
        }
    }

    /// A record field's value, read as the bootstrap's getter handle reads it.
    pub(crate) fn record_field(&self, receiver: &Value, field: &MethodRef) -> Value {
        instance_field_key(receiver, field)
            .and_then(|key| self.fields.get(&key).cloned())
            .unwrap_or_else(|| Value::default_for(&field.descriptor))
    }

    /// `Objects.hashCode(value)` as the JVM computes it, running the jar's
    /// `hashCode` body when the class has one. `None` when the answer is an
    /// identity hash, or a value whose class the runtime cannot tell (a
    /// `Value::Float` is a `Float` or a `Double`).
    /// A jar's `new TypeToken<T>() {}` (Gson's or Guava's) keeps `TypeToken`'s `equals`: the
    /// two types (#209). `None` for any other `a`; `Some(None)` where it cannot be told (a
    /// `TypeToken` subclass whose type is not modelled).
    fn subclass_token_equals(&self, a: &Value, b: &Value) -> Option<Option<bool>> {
        crate::runtime::jar_object::object_key(a)?;
        let (own, theirs, token) = if let Some(own) = self.gson_token_type(a) {
            let theirs = crate::runtime::host_gson_type::token_type(b).or_else(|| self.gson_token_type(b));
            (own, theirs, crate::runtime::host_gson_type::TOKEN)
        } else {
            let own = self.token_type(a)?;
            let theirs = crate::runtime::host_type_token::token_type(b).or_else(|| {
                crate::runtime::jar_object::object_key(b)?;
                self.token_type(b)
            });
            (own, theirs, "com/google/common/reflect/TypeToken")
        };
        Some(match theirs {
            Some(theirs) => {
                if token == crate::runtime::host_gson_type::TOKEN {
                    crate::runtime::host_gson_type::types_equal(&own, &theirs)
                } else {
                    crate::runtime::host_type_token::types_equal(&own, &theirs)
                }
            }
            // Another of the token's subclasses whose type is not modelled.
            None if crate::runtime::jar_object::object_class(b)
                .is_some_and(|class| self.class_is_instance(class, token)) =>
            {
                None
            }
            None => Some(false),
        })
    }

    #[inline(never)]
    #[cold]
    fn count_uncertain_hash(&mut self, value: &Value) -> Result<bool, NativeError> {
        let hash_ref = MethodRef {
            owner: "java/lang/Object".into(),
            name: "hashCode".into(),
            descriptor: HASH_CODE.into(),
        };
        if self.uncertain_reachable(value, &hash_ref).is_some() {
            self.host.unknown_operand_call(&hash_ref)?;
            return Ok(true);
        }
        Ok(false)
    }

    #[inline(never)]
    #[cold]
    fn count_uncertain_equals(&mut self, a: &Value, b: &Value) -> Result<bool, NativeError> {
        if identical(a, b) {
            return Ok(false);
        }
        let eq_ref = MethodRef {
            owner: "java/lang/Object".into(),
            name: "equals".into(),
            descriptor: EQUALS.into(),
        };
        if self.uncertain_reachable(a, &eq_ref).is_some()
            || self.uncertain_reachable(b, &eq_ref).is_some()
        {
            self.host.unknown_operand_call(&eq_ref)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn java_hash(&mut self, value: &Value) -> Result<Option<i32>, NativeError> {
        crate::runtime::unknown_observation::value(&*self.host, value)?;
        if self.has_any_uncertain_collection() && self.count_uncertain_hash(value)? {
            return Ok(None);
        }
        // A stream's marker is an internal capability, not a Java String. Its
        // Object.hashCode is an identity hash no run can reproduce, so any
        // collection/table path must stay unknown and be counted by its caller.
        if self.is_live_stream_value(value) {
            return Ok(None);
        }
        if matches!(value, Value::Host(handle) if matches!(handle.kind(), crate::runtime::host_ref::HostKind::GuavaTable | crate::runtime::host_ref::HostKind::GuavaCell))
        {
            return self.guava_table_hash(value);
        }
        if let Value::Host(handle) = value
            && crate::runtime::recipe_models::is_recipe_object_kind(handle.kind())
        {
            return Ok(self
                .host
                .as_std_host()
                .and_then(|host| crate::runtime::recipe_models::object_hash_code(host, handle)));
        }
        // The same for `hashCode`: the library's (key ^ value), not an identity hash.
        if self.fastutil_library_entry(value) {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "hashCode".into(),
                descriptor: HASH_CODE.into(),
            })?;
            return Ok(None);
        }
        // One level of a nested `hashCode` (#250): a list holding itself recurses on the JVM
        // too, and ends in a `StackOverflowError` the jar can catch.
        let _level = crate::runtime::host_recursion::enter()?;
        self.count_fastutil_hash(value)?;
        // A Gson tree element hashes as `JsonElement.hashCode` (`gson_tree::element_hash`,
        // Gson 2.14's bytecode: an integral `JsonPrimitive` by its `long`, any other number by
        // `doubleToLongBits`), consistent with the `equals` `java_equals` answers for it: equal
        // elements with different hashes (`1` and `1.0`) stay two keys, as in Java (#221 re-check
        // 4, B9). An element it cannot hash (`JsonNull`'s identity hash) is unknown.
        if crate::runtime::gson_tree::is_tree_element(value) {
            return self.element_hash(value);
        }
        match self.equality_of(value) {
            Equality::Null => Ok(Some(0)),
            Equality::Identity
            | Equality::Jar {
                hash_code: None, ..
            } => Ok(None),
            Equality::Platform => Ok(match value {
                Value::Ref(Some(marker)) => Some(hash_map_order::java_string_hash(marker)),
                other => platform_hash(other),
            }),
            Equality::Jar {
                hash_code: Some(owner),
                ..
            } => {
                if let Some(components) = self.generated_record(&owner, "hashCode", HASH_CODE) {
                    return self.record_hash(value, &components);
                }
                match self.invoke(&owner, "hashCode", HASH_CODE, Some(value.clone()), &[])? {
                    Value::Int(hash) => Ok(Some(hash)),
                    other => Err(NativeError::Metadata(format!(
                        "{owner}.hashCode answered {}",
                        describe_value(&other)
                    ))),
                }
            }
            Equality::Host => self.host_value_hash(value),
        }
    }

    /// The hash of a host-modelled value: a list, set or map by the JDK's
    /// formula over its elements, a handle by its kind's row.
    fn host_value_hash(&mut self, value: &Value) -> Result<Option<i32>, NativeError> {
        // A jar's own `BlockPos`/`LevelResource`: `Vec3i.hashCode` or the
        // record's, by its fields (`jar_server_values.rs`).
        if let Some(hash) = self.jar_server_value_hash(value)? {
            return Ok(hash);
        }
        // A jar's `new UUID(msb, lsb)`: `UUID.hashCode` of its fields.
        if crate::runtime::host_jdk_value::is_uuid_object(value) {
            return Ok(self
                .host
                .constructed_uuid(value)
                .map(|(msb, lsb)| crate::runtime::host_jdk_value::uuid_hash_of(msb, lsb)));
        }
        if let Some(hash) = self.identity_collection_hash(value)? {
            return Ok(hash);
        }
        // A handle's `hashCode` is its kind's row, a held value's own
        // `hashCode` run here (`host_ref.rs`).
        if let Value::Host(handle) = value
            && !crate::runtime::jar_object::is_object_handle(handle)
        {
            return handle.hash_code(&mut RuntimeNested::new(self));
        }
        if expect_ref(value).is_none() {
            return Ok(None);
        }
        if let Some(path) = self.file_path(value) {
            return Ok(Some(file_hash(path)));
        }
        let Some(kind) = self.host_collection_kind(value) else {
            return Ok(None);
        };
        if !self.sync_sub_list_hash(value)? {
            return Ok(None);
        }
        let elements = self.collection_elements(value)?;
        match kind {
            CollectionKind::List => {
                // `AbstractList.hashCode`/`ArrayList.hashCodeRange`.
                let mut hash = 1_i32;
                for element in &elements {
                    let Some(element) = self.java_hash(element)? else {
                        return Ok(None);
                    };
                    hash = hash.wrapping_mul(31).wrapping_add(element);
                }
                Ok(Some(hash))
            }
            CollectionKind::Set => {
                // `AbstractSet.hashCode`: the sum, `null` adding nothing.
                let mut hash = 0_i32;
                for element in &elements {
                    let Some(element) = self.java_hash(element)? else {
                        return Ok(None);
                    };
                    hash = hash.wrapping_add(element);
                }
                Ok(Some(hash))
            }
            CollectionKind::Map => {
                // `AbstractMap.hashCode`: the sum of `hash(key) ^ hash(value)`.
                let mut hash = 0_i32;
                for pair in elements.chunks(2) {
                    let [key, entry] = pair else {
                        return Ok(None);
                    };
                    let (Some(key), Some(entry)) = (self.java_hash(key)?, self.java_hash(entry)?)
                    else {
                        return Ok(None);
                    };
                    hash = hash.wrapping_add(key ^ entry);
                }
                Ok(Some(hash))
            }
        }
    }

    /// `Arrays.deepHashCode(array)`: `1`, then `31 * h + e`, where `e` is a nested `Object[]`'s
    /// own deep hash, a primitive array's `Arrays.hashCode`, or `Objects.hashCode(element)`.
    /// `None` where a part is unknown.
    fn deep_hash(&mut self, array: &Value) -> Result<Option<i32>, NativeError> {
        if *array == Value::Ref(None) {
            return Ok(Some(0));
        }
        let _level = crate::runtime::host_recursion::enter()?;
        let Ok(elements) = self.array(array).map(std::borrow::Cow::into_owned) else {
            return Ok(None);
        };
        let mut hash = 1_i32;
        for element in &elements {
            let part = match array_shape(element) {
                ArrayShape::NotArray => self.java_hash(element)?,
                ArrayShape::Objects => self.deep_hash(element)?,
                ArrayShape::Primitive(kind) => {
                    let Ok(values) = self.array(element) else {
                        return Ok(None);
                    };
                    primitive_array_hash(kind, &values)
                }
            };
            let Some(part) = part else {
                return Ok(None);
            };
            hash = hash.wrapping_mul(31).wrapping_add(part);
        }
        Ok(Some(hash))
    }

    /// `Arrays.deepToString(array)`: `[e, e...]`, a nested `Object[]` printed the same way
    /// unless it is already being printed further up (`[...]`), a primitive array as
    /// `Arrays.toString` prints it, anything else `String.valueOf`. `path` holds the arrays
    /// being printed. `None` where a part is unknown (a `float[]`/`double[]`'s text).
    fn deep_text(
        &mut self,
        array: &Value,
        path: &mut Vec<String>,
    ) -> Result<Option<String>, NativeError> {
        if *array == Value::Ref(None) {
            return Ok(Some("null".into()));
        }
        let _level = crate::runtime::host_recursion::enter()?;
        let Some(key) = crate::runtime::host_array::array_key(array).map(str::to_owned) else {
            return Ok(None);
        };
        let Ok(elements) = self.array(array).map(std::borrow::Cow::into_owned) else {
            return Ok(None);
        };
        path.push(key);
        let mut parts = Vec::with_capacity(elements.len());
        for element in &elements {
            let part = match array_shape(element) {
                ArrayShape::NotArray if *element == Value::Ref(None) => Some("null".to_owned()),
                ArrayShape::NotArray => {
                    Some(self.value_of_text(element, "Ljava/lang/Object;", "", "")?)
                }
                ArrayShape::Objects => {
                    let nested = crate::runtime::host_array::array_key(element).unwrap_or_default();
                    if path.iter().any(|on| on == nested) {
                        Some("[...]".to_owned())
                    } else {
                        self.deep_text(element, path)?
                    }
                }
                ArrayShape::Primitive(kind) => match self.array(element) {
                    Ok(values) => primitive_array_text(kind, &values),
                    Err(_) => None,
                },
            };
            let Some(part) = part else {
                path.pop();
                return Ok(None);
            };
            parts.push(part);
        }
        path.pop();
        Ok(Some(format!("[{}]", parts.join(", "))))
    }

    /// `a.equals(b)` for a non-null `a`, as the JVM runs it.
    pub(crate) fn java_equals(&mut self, a: &Value, b: &Value) -> Result<bool, NativeError> {
        crate::runtime::unknown_observation::value(&*self.host, a)?;
        crate::runtime::unknown_observation::value(&*self.host, b)?;
        if let Some(equal) = self.unknown_contents_equals(a, b)? {
            return Ok(equal);
        }
        if self.has_any_uncertain_collection() && self.count_uncertain_equals(a, b)? {
            return Ok(false);
        }
        if matches!(a, Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::ShapeProbe)
            || matches!(b, Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::ShapeProbe)
        {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
            return Ok(false);
        }
        if matches!(a, Value::Host(handle) if matches!(handle.kind(), crate::runtime::host_ref::HostKind::GuavaTable | crate::runtime::host_ref::HostKind::GuavaCell))
        {
            return match self.guava_table_equals(a, b)? {
                Some(equal) => Ok(equal),
                None => {
                    self.host.unknown_operand_call(&MethodRef {
                        owner: "java/lang/Object".into(),
                        name: "equals".into(),
                        descriptor: EQUALS.into(),
                    })?;
                    Ok(false)
                }
            };
        }
        if let Value::Host(handle) = a
            && crate::runtime::recipe_models::is_recipe_object_kind(handle.kind())
        {
            return match crate::runtime::recipe_models::runtime_object_equals(self, handle, b)? {
                Some(equal) => Ok(equal),
                None => {
                    self.host.unknown_operand_call(&MethodRef {
                        owner: "java/lang/Object".into(),
                        name: "equals".into(),
                        descriptor: EQUALS.into(),
                    })?;
                    Ok(false)
                }
            };
        }
        // A fastutil entry object whose class this runtime does not run: its `equals` is the
        // library's (equal to any entry with the same key and value), not identity: counted.
        if self.fastutil_library_entry(a) {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
            return Ok(false);
        }
        self.count_fastutil_equals(a, b)?;
        if self.equals_skips_override(a, b, false) {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
        }
        // One level of a nested `equals` (#250).
        let _level = crate::runtime::host_recursion::enter()?;
        // A stream is an identity object. Its marker is an internal capability,
        // never a String whose text can participate in Java equality.
        if expect_ref(a).is_some_and(|text| crate::runtime::stream_pipeline::is_stream_marker(text))
            || expect_ref(b).is_some_and(|text| crate::runtime::stream_pipeline::is_stream_marker(text))
        {
            return Ok(a == b);
        }
        if let Some(equal) = self.subclass_token_equals(a, b) {
            return match equal {
                Some(equal) => Ok(equal),
                None => {
                    self.host.unknown_operand_call(&MethodRef {
                        owner: "java/lang/Object".into(),
                        name: "equals".into(),
                        descriptor: EQUALS.into(),
                    })?;
                    Ok(false)
                }
            };
        }
        match self.equality_of(a) {
            Equality::Null => Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            }),
            Equality::Platform => Ok(platform_equal(a, b)),
            Equality::Identity | Equality::Jar { equals: None, .. } => Ok(a == b),
            Equality::Jar {
                equals: Some(owner),
                ..
            } => {
                if let Some(components) = self.generated_record(&owner, "equals", EQUALS) {
                    return self.record_equals(&owner, a, b, &components);
                }
                match self.invoke(
                    &owner,
                    "equals",
                    EQUALS,
                    Some(a.clone()),
                    std::slice::from_ref(b),
                )? {
                    Value::Int(flag) => Ok(flag != 0),
                    other => Err(NativeError::Metadata(format!(
                        "{owner}.equals answered {}",
                        describe_value(&other)
                    ))),
                }
            }
            Equality::Host => {
                // A handle's `equals` is its kind's row, a held value's own
                // `equals` run here (`host_ref.rs`). An answer the row cannot
                // give (two equal keys from different constructions of an
                // identity-`equals` kind) is counted and never replaced by
                // key equality: the two stay distinct (§2.1).
                if let Value::Host(handle) = a
                    && !crate::runtime::jar_object::is_object_handle(handle)
                {
                    return match handle.equals(b, &mut RuntimeNested::new(self))? {
                        Some(equal) => Ok(equal),
                        None => {
                            self.host.unknown_operand_call(&MethodRef {
                                owner: "java/lang/Object".into(),
                                name: "equals".into(),
                                descriptor: EQUALS.into(),
                            })?;
                            Ok(false)
                        }
                    };
                }
                // A jar's own `BlockPos`/`LevelResource`: `Vec3i.equals` or
                // the record's, by its fields (`jar_server_values.rs`).
                if let Some(equal) = self.jar_server_value_equals(a, b)? {
                    return Ok(equal);
                }
                // A jar's `new UUID(msb, lsb)`: `UUID.equals` of its fields.
                if crate::runtime::host_jdk_value::is_uuid_object(a) {
                    let own = self.host.constructed_uuid(a);
                    let theirs = crate::runtime::host_jdk_value::uuid_bits_of(b)
                        .or_else(|| self.host.constructed_uuid(b));
                    let unknown = crate::runtime::host_jdk_value::is_uuid_object(b) && theirs.is_none();
                    return match own {
                        Some(own) if !unknown => Ok(theirs == Some(own)),
                        _ => {
                            self.host.unknown_operand_call(&MethodRef {
                                owner: "java/util/UUID".into(),
                                name: "equals".into(),
                                descriptor: EQUALS.into(),
                            })?;
                            Ok(false)
                        }
                    };
                }
                let kotlin_collection = |value: &Value| {
                    matches!(
                        value,
                        Value::Host(handle)
                            if matches!(
                                handle.kind(),
                                crate::runtime::host_ref::HostKind::KotlinEnumEntries
                                    | crate::runtime::host_ref::HostKind::KotlinEmptyCollection
                            )
                    )
                };
                if (kotlin_collection(a) || kotlin_collection(b))
                    && let (Some(left_kind), Some(right_kind)) =
                        (self.host_collection_kind(a), self.host_collection_kind(b))
                    && left_kind == right_kind
                {
                    let left = self.collection_elements(a)?;
                    let right = self.collection_elements(b)?;
                    if left_kind == CollectionKind::List {
                        if left.len() != right.len() {
                            return Ok(false);
                        }
                        for (left, right) in left.iter().zip(&right) {
                            if !self.objects_equals(left, right)? {
                                return Ok(false);
                            }
                        }
                        return Ok(true);
                    }
                    return Ok(left.is_empty() && right.is_empty());
                }
                if let Some(equal) = self.identity_collection_equals(
                    a,
                    b,
                    &MethodRef {
                        owner: "java/lang/Object".into(),
                        name: "equals".into(),
                        descriptor: EQUALS.into(),
                    },
                )? {
                    return Ok(equal);
                }
                if self.compares_as_list(a) {
                    if self.compares_as_list(b) {
                        return self.list_equals(a, b);
                    }
                    if *b == Value::Ref(None)
                        || self.known_instance_of(b, "java/util/List") == Some(false)
                    {
                        return Ok(false);
                    }
                }
                if self.host_collection_kind(a) == Some(CollectionKind::Set)
                    && (self.host_collection_kind(b) == Some(CollectionKind::Set)
                        // A jar `Set` is walked by its own members.
                        || self.stateless_jar_object(b).is_some()
                            && self.known_instance_of(b, "java/util/Set") == Some(true))
                {
                    return self.abstract_set_equals(a, b);
                }
                // A Gson tree element (`JsonObject`, `JsonArray`, `JsonPrimitive`...):
                // `JsonElement.equals` by contents (`gson_tree.rs`), wherever a collection
                // compares its elements (a `LinkedHashMap` keyed by equal `JsonObject`s merges
                // them, #221 review B7). One it cannot type is counted.
                if crate::runtime::gson_tree::is_tree_element(a) {
                    return match self.element_equals(a, b)? {
                        Some(equal) => Ok(equal),
                        None => {
                            self.host.unknown_operand_call(&MethodRef {
                                owner: "com/google/gson/JsonElement".into(),
                                name: "equals".into(),
                                descriptor: EQUALS.into(),
                            })?;
                            Ok(false)
                        }
                    };
                }
                // `File.equals`: the same path text (`UnixFileSystem.compare`).
                if let Some(path) = self.file_path(a) {
                    return Ok(self.file_path(b) == Some(path));
                }
                // `AbstractMap.equals` between two host maps whose keys and values
                // the host compares as Java does (`list_equality.rs`).
                if let (Some(left), Some(right)) = (self.exact_map_rows(a), self.exact_map_rows(b))
                {
                    return Ok(left == right);
                }
                // A JDK object a jar built (`new BigDecimal(..)`), or a jar object whose chain
                // leaves the jar at a JDK class: identity only where Java 25's table shows the
                // class keeps `Object.equals`; otherwise the JDK skeleton's body (a map
                // entry's, `AbstractList`'s), the host's model of the class's `equals`, or
                // counted (`jdk_object_methods.rs`, #217).
                // The very same object: every JDK `equals` is reflexive.
                if a == b && crate::runtime::jar_object::object_key(a).is_some() {
                    return Ok(true);
                }
                if let Some(base) = self.jdk_base_class(a)
                    && crate::runtime::jdk_object_methods::overrides(
                        &base,
                        crate::runtime::jdk_object_methods::Member::Equals,
                    ) != Some(false)
                {
                    let equals = MethodRef {
                        owner: base,
                        name: "equals".into(),
                        descriptor: EQUALS.into(),
                    };
                    let other = std::slice::from_ref(b);
                    let answer = match self.invoke_jdk_skeleton(&equals, 0xb6, Some(a), other)? {
                        Some(answer) => answer,
                        None => self.host.invoke_instance(&equals, a, other)?,
                    };
                    return Ok(matches!(answer, Value::Int(flag) if flag != 0));
                }
                Ok(a == b)
            }
        }
    }

    /// `AbstractSet.equals` between two sets the host holds, wherever a collection compares
    /// its elements (`List.contains`, a `HashSet`'s or `HashMap`'s bins, `Set.of`'s duplicate
    /// check): `o == this`, then the sizes, then `containsAll(o)`, `this.contains(e)` run
    /// through the dispatch for each of `o`'s elements, a `ClassCastException` or
    /// `NullPointerException` answering `false`. Two sets with their own handles (two maps'
    /// `entrySet()` views, #221 review B5) compare by contents, as a direct `equals` does.
    pub(crate) fn abstract_set_equals(
        &mut self,
        a: &Value,
        b: &Value,
    ) -> Result<bool, NativeError> {
        // A wrapper's `equals` is that of the set behind it.
        if identical(a, b) || identical(&self.unwrapped(a), b) {
            return Ok(true);
        }
        let is_set = match self.host_collection_kind(b) {
            Some(CollectionKind::Set) => Some(true),
            Some(_) => Some(false),
            None => self.known_instance_of(b, "java/util/Set"),
        };
        let Some(true) = is_set else {
            if is_set.is_none() {
                self.host.unknown_operand_call(&MethodRef {
                    owner: "java/util/Set".into(),
                    name: "equals".into(),
                    descriptor: EQUALS.into(),
                })?;
            }
            return Ok(false);
        };
        let size = |runtime: &mut Self, value: &Value| {
            runtime.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Set",
                "size",
                "()I",
                value,
                &[],
            )
        };
        use crate::runtime::override_calls::SetEquals;
        // A set that asks no size compares what the host holds. A jar argument
        // holds what its own members answer, so those are run instead.
        let reads = self.set_equals(a);
        let own = reads != SetEquals::Sized && self.has_set_members(b);
        let held = (reads != SetEquals::Sized && !own)
            .then(|| self.host.collection_len(a).zip(self.host.collection_len(b)))
            .flatten();
        if let Some((mine, theirs)) = held {
            if mine != theirs {
                return Ok(false);
            }
        } else if !own {
            let mine = match size(self, a)? {
                Value::Int(size) => size,
                other => {
                    return Err(NativeError::Metadata(format!(
                        "Set.size answered {other:?}"
                    )));
                }
            };
            let theirs = match size(self, b)? {
                Value::Int(size) => size,
                other => {
                    return Err(NativeError::Metadata(format!(
                        "Set.size answered {other:?}"
                    )));
                }
            };
            if mine != theirs {
                return Ok(false);
            }
        }
        // `containsAll(b)` asks `a.contains(e)` for `b`'s elements in `b`'s
        // order: an identity set of two or more keys has no reproducible order
        // (the elements' `hashCode` and `equals` calls show it). Another
        // identity set's `contains` is `==` and shows nothing.
        if self.identity_set_from_map_root(a).is_none() && self.identity_set_order_unknown(b) {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/util/Set".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
            return Ok(false);
        }
        // An identity set finds strings by identity, which the rows the host
        // holds keep better than what a jar iterator hands out.
        let own_iterator = self.identity_set_from_map_root(a).is_none()
            && self
                .concrete_subclass_hooks(b)
                .is_some_and(|(_, hooks)| hooks.iter().any(|hook| hook == "iterator"));
        // Only a jar argument shows which of a copy-on-write set's elements it
        // was given twice.
        let mut unmatched = match reads {
            SetEquals::Iterated if own => Some(self.collection_elements(a)?),
            _ => None,
        };
        if self.host_collection_kind(b).is_some() && !own_iterator {
            // Host-backed JDK/Guava collections already expose their exact
            // iteration order and contents.  Walking those values directly
            // avoids turning an otherwise modelled `iterator()` into a
            // counted call.  A jar Set takes the interpreter path below.
            for element in self.collection_elements(b)? {
                if !self.set_takes(a, &element, &mut unmatched, own)? {
                    return Ok(false);
                }
            }
        } else {
            let iterator = match self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Set",
                "iterator",
                "()Ljava/util/Iterator;",
                b,
                &[],
            ) {
                Ok(iterator) => iterator,
                Err(error) => return self.set_equals_threw(error, own),
            };
            let iterator = iterator;
            loop {
                let has_next = match self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "hasNext",
                    "()Z",
                    &iterator,
                    &[],
                ) {
                    Ok(value) => value,
                    Err(error) => return self.set_equals_threw(error, own),
                };
                if !matches!(has_next, Value::Int(flag) if flag != 0) {
                    break;
                }
                let element = match self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "next",
                    "()Ljava/lang/Object;",
                    &iterator,
                    &[],
                ) {
                    Ok(value) => value,
                    Err(error) => return self.set_equals_threw(error, own),
                };
                if !self.set_takes(a, &element, &mut unmatched, own)? {
                    return Ok(false);
                }
            }
        }
        if let Some(rows) = unmatched {
            return Ok(rows.is_empty());
        }
        if !own || reads != SetEquals::Walked {
            return Ok(true);
        }
        // The other way round, for a set that asks no size. A set class's
        // `containsAll` that the jar keeps is a loop of `contains`; a
        // copy-on-write set's compares the array it holds.
        let hooks = self.concrete_subclass_hooks(b);
        let kept = self.host_collection_kind(b).is_some()
            && !hooks
                .as_ref()
                .is_some_and(|(_, hooks)| hooks.iter().any(|hook| hook == "containsAll"));
        if kept {
            let mut array = match hooks {
                Some((base, _)) if base == "java/util/concurrent/CopyOnWriteArraySet" => {
                    Some(self.collection_elements(b)?)
                }
                _ => None,
            };
            for element in self.collection_elements(a)? {
                if !self.set_takes(b, &element, &mut array, own)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        let found = self.call_virtual(
            crate::runtime::jdk_call::Site::Interface,
            "java/util/Set",
            "containsAll",
            "(Ljava/util/Collection;)Z",
            b,
            std::slice::from_ref(a),
        );
        match found {
            Ok(found) => Ok(found != Value::Int(0)),
            Err(error) => self.set_equals_threw(error, own),
        }
    }

    /// One element of the `containsAll` that `equals` of the set `a` runs:
    /// `a.contains(element)`. A copy-on-write set, which walks its argument
    /// alone, instead takes the element of its own that the argument's equals.
    fn set_takes(
        &mut self,
        a: &Value,
        element: &Value,
        unmatched: &mut Option<Vec<Value>>,
        own: bool,
    ) -> Result<bool, NativeError> {
        if let Some(rows) = unmatched {
            for index in 0..rows.len() {
                if self.objects_equals(element, &rows[index])? {
                    rows.remove(index);
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        let found = self.call_virtual(
            crate::runtime::jdk_call::Site::Interface,
            "java/util/Set",
            "contains",
            "(Ljava/lang/Object;)Z",
            a,
            std::slice::from_ref(element),
        );
        match found {
            Ok(found) => Ok(found != Value::Int(0)),
            Err(error) => self.set_equals_threw(error, own),
        }
    }

    /// The `equals` of a set answers `false` for a `ClassCastException` or
    /// `NullPointerException`. A `ConcurrentHashMap`'s and a copy-on-write set
    /// throw it instead, so with a jar argument's `own` members it is counted.
    fn set_equals_threw(&mut self, error: NativeError, own: bool) -> Result<bool, NativeError> {
        let NativeError::UncaughtException { class, .. } = &error else {
            return Err(error);
        };
        if class != "java/lang/ClassCastException" && class != "java/lang/NullPointerException" {
            return Err(error);
        }
        if own {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/util/Set".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
        }
        Ok(false)
    }

    /// `Objects.equals(a, b)`: `a == b || a != null && a.equals(b)`.
    pub(crate) fn objects_equals(&mut self, a: &Value, b: &Value) -> Result<bool, NativeError> {
        crate::runtime::unknown_observation::value(&*self.host, a)?;
        crate::runtime::unknown_observation::value(&*self.host, b)?;
        if matches!(a, Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::ShapeProbe)
            || matches!(b, Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::ShapeProbe)
        {
            self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "equals".into(),
                descriptor: EQUALS.into(),
            })?;
            return Ok(false);
        }
        if identical(a, b) {
            return Ok(true);
        }
        if *a == Value::Ref(None) {
            return Ok(false);
        }
        // No buffer or coder equals `null`; comparing two of them is not modelled.
        if *b == Value::Ref(None) && crate::runtime::charset_coder::is_coder_or_buffer(a) {
            return Ok(false);
        }
        let is_kotlin_collection = |value: &Value| {
            matches!(
                value,
                Value::Host(handle)
                    if matches!(
                        handle.kind(),
                        crate::runtime::host_ref::HostKind::KotlinEnumEntries
                            | crate::runtime::host_ref::HostKind::KotlinEmptyCollection
                    )
            )
        };
        if (is_kotlin_collection(a) || is_kotlin_collection(b))
            && let (Some(left_kind), Some(right_kind)) =
                (self.host_collection_kind(a), self.host_collection_kind(b))
            && left_kind == right_kind
        {
            let left = self.collection_elements(a)?;
            let right = self.collection_elements(b)?;
            if left_kind == CollectionKind::List {
                if left.len() != right.len() {
                    return Ok(false);
                }
                for (left, right) in left.iter().zip(&right) {
                    if !self.objects_equals(left, right)? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            return Ok(left.is_empty() && right.is_empty());
        }
        self.java_equals(a, b)
    }

    /// The components of `class`'s generated record member `name`, or `None`
    /// when the member is hand-written (or `class` is not a record).
    fn generated_record(
        &self,
        class: &str,
        name: &str,
        descriptor: &str,
    ) -> Option<Vec<Component>> {
        let file = self.class(class)?;
        let index = generated_record_site(file, name, descriptor)?;
        record_components(file, index)
    }

    /// `ObjectMethods`' `hashCode`: `0`, then `31 * h + hash(component)` in
    /// declaration order, each component read from its field.
    fn record_hash(
        &mut self,
        receiver: &Value,
        components: &[Component],
    ) -> Result<Option<i32>, NativeError> {
        let mut hash = 0_i32;
        for component in components {
            let value = self.record_field(receiver, &component.field);
            let Some(part) = self.component_hash(&value, &component.field.descriptor)? else {
                return Ok(None);
            };
            hash = hash.wrapping_mul(31).wrapping_add(part);
        }
        Ok(Some(hash))
    }

    /// The hasher `ObjectMethods` picks for one component type: the boxed
    /// class's static `hashCode` for a primitive, `Objects.hashCode` for a
    /// reference.
    fn component_hash(
        &mut self,
        value: &Value,
        descriptor: &str,
    ) -> Result<Option<i32>, NativeError> {
        Ok(match (descriptor, value) {
            ("Z", Value::Int(flag)) => Some(if *flag != 0 { 1231 } else { 1237 }),
            ("B" | "S" | "C" | "I", Value::Int(int)) => Some(*int),
            ("J", Value::Long(long)) => Some(long_hash(*long)),
            ("F", Value::Float(float)) => Some(java_float_bits(*float) as i32),
            ("D", Value::Float(double)) => Some(double_hash(*double)),
            (descriptor, value) if descriptor.starts_with(['L', '[']) => self.java_hash(value)?,
            _ => None,
        })
    }

    /// `ObjectMethods`' `equals`: `this == o`, then `o instanceof R`, then the
    /// components from the last to the first.
    fn record_equals(
        &mut self,
        class: &str,
        receiver: &Value,
        other: &Value,
        components: &[Component],
    ) -> Result<bool, NativeError> {
        if receiver == other {
            return Ok(true);
        }
        // A record class is final, so `isInstance` is "of exactly this class".
        if self.interpreted_object_class(other).as_deref() != Some(class) {
            return Ok(false);
        }
        for component in components.iter().rev() {
            let left = self.record_field(receiver, &component.field);
            let right = self.record_field(other, &component.field);
            let equal = match component.field.descriptor.as_str() {
                // `Float.compare(a, b) == 0` / `Double.compare(a, b) == 0`.
                "F" | "D" => match (&left, &right) {
                    (Value::Float(a), Value::Float(b)) => {
                        java_double_bits(*a) == java_double_bits(*b)
                    }
                    _ => left == right,
                },
                descriptor if descriptor.starts_with(['L', '[']) => {
                    self.objects_equals(&left, &right)?
                }
                _ => left == right,
            };
            if !equal {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `ObjectMethods`' `toString`: `Simple[a=.., b=..]`, each component as
    /// `String.valueOf` of its field, in declaration order.
    fn record_text(
        &mut self,
        file: &ClassFile,
        class: &str,
        receiver: &Value,
        components: &[Component],
    ) -> Result<String, NativeError> {
        // `getSimpleName()`: `Point`, not `Probe$Point`.
        let mut text = match file.nested_simple_name() {
            Some(Some(simple)) => simple,
            _ => class.rsplit('/').next().unwrap_or(class).to_owned(),
        };
        text.push('[');
        for (position, component) in components.iter().enumerate() {
            if position > 0 {
                text.push_str(", ");
            }
            let value = self.record_field(receiver, &component.field);
            text.push_str(&component.name);
            text.push('=');
            text.push_str(&self.value_of_text(
                &value,
                &component.field.descriptor,
                class,
                "toString",
            )?);
        }
        text.push(']');
        Ok(text)
    }

    /// Answer a record's generated `toString`/`equals`/`hashCode` call site
    /// (`java.lang.runtime.ObjectMethods.bootstrap`), as JDK 25 computes them.
    /// A hash that is an identity hash (a component of a class keeping
    /// `Object.hashCode`) is counted as `Object#hashCode` and answers `0`.
    pub(crate) fn invoke_record_object_method(
        &mut self,
        file: &ClassFile,
        index: u16,
        class: &str,
        name: &str,
        captured: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(components) = record_components(file, index) else {
            return Ok(None);
        };
        let Some(receiver) = captured.first() else {
            return Ok(None);
        };
        match (name, captured.len()) {
            ("toString", 1) => {
                let to_string = crate::runtime::jar_text::object_to_string();
                if self.has_any_uncertain_collection()
                    && self.uncertain_reachable(receiver, &to_string).is_some()
                {
                    return self.counted_unknown(&to_string).map(Some);
                }
                let text = self.record_text(file, class, receiver, &components)?;
                Ok(Some(Value::Ref(Some(text))))
            }
            ("hashCode", 1) => {
                if self.has_any_uncertain_collection() && self.count_uncertain_hash(receiver)? {
                    return Ok(Some(Value::Int(0)));
                }
                match self.record_hash(receiver, &components)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.count_identity_hash().map(Some),
                }
            }
            ("equals", 2) => {
                let other = captured.get(1).cloned().unwrap_or(Value::Ref(None));
                let equal = self.record_equals(class, receiver, &other, &components)?;
                Ok(Some(Value::Int(i32::from(equal))))
            }
            _ => Ok(None),
        }
    }

    /// Count a read of an identity hash, which no run can reproduce.
    fn count_identity_hash(&mut self) -> Result<Value, NativeError> {
        self.host.mark_nondeterministic("java-identity-hash");
        self.host.unknown_operand_call(&MethodRef {
            owner: "java/lang/Object".into(),
            name: "hashCode".into(),
            descriptor: HASH_CODE.into(),
        })
    }
    /// `toString()`, `hashCode()`, `equals(Object)` and `compareTo` on a host handle,
    /// whatever class the call names: the kind's row (`host_ref.rs`), with a
    /// held jar object's own methods run through the interpreter
    /// (`Optional.of(node).hashCode()` is `node.hashCode()`). An answer only
    /// the JVM has (a held object's identity hash) is counted.
    pub(crate) fn invoke_host_object_method(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        let Some(Value::Host(handle)) = receiver else {
            return Ok(None);
        };
        // A tainted Guava multimap invalidates every derived handle before
        // Object-method modelling gets a chance to return a stale snapshot.
        if let Some(counted) = crate::runtime::guava_multimap::guard_tainted_call(self, r, receiver) {
            return counted;
        }
        if matches!(
            handle.kind(),
            crate::runtime::host_ref::HostKind::GuavaTable | crate::runtime::host_ref::HostKind::GuavaCell
        ) {
            return match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("toString", "()Ljava/lang/String;", []) => Ok(self
                    .guava_table_text(&Value::Host(handle.clone()))?
                    .map(|text| Value::Ref(Some(text)))),
                ("hashCode", "()I", []) => Ok(self
                    .guava_table_hash(&Value::Host(handle.clone()))?
                    .map(Value::Int)),
                ("equals", "(Ljava/lang/Object;)Z", [other]) => Ok(self
                    .guava_table_equals(&Value::Host(handle.clone()), other)?
                    .map(|equal| Value::Int(i32::from(equal)))),
                _ => Ok(None),
            };
        }
        if handle.kind() == crate::runtime::host_ref::HostKind::ItemStack {
            let stack = Value::Host(handle.clone());
            let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("toString", "()Ljava/lang/String;", []) => self
                    .item_stack_to_string_opt(&stack, class, method)?
                    .map(|text| Value::Ref(Some(text))),
                ("hashCode", HASH_CODE, []) => None,
                ("equals", EQUALS, [other]) => match other {
                    Value::Host(other) => handle
                        .same_object(other)
                        .map(|equal| Value::Int(i32::from(equal))),
                    _ => Some(Value::Int(0)),
                },
                _ => return Ok(None),
            };
            return match answer {
                Some(answer) => Ok(Some(answer)),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        if crate::runtime::recipe_models::is_recipe_object_kind(handle.kind()) {
            let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("toString", "()Ljava/lang/String;", []) => self
                    .host
                    .as_std_host()
                    .and_then(|host| crate::runtime::recipe_models::object_to_string(host, handle))
                    .map(|text| Value::Ref(Some(text))),
                ("hashCode", HASH_CODE, []) => self
                    .host
                    .as_std_host()
                    .and_then(|host| crate::runtime::recipe_models::object_hash_code(host, handle))
                    .map(Value::Int),
                ("equals", EQUALS, [other]) => {
                    crate::runtime::recipe_models::runtime_object_equals(self, handle, other)?
                        .map(|equal| Value::Int(i32::from(equal)))
                }
                _ => return Ok(None),
            };
            return match answer {
                Some(answer) => Ok(Some(answer)),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        // An object's methods are its class's: dispatched like any call.
        if !matches!(opcode, 0xb6 | 0xb9) || crate::runtime::jar_object::is_object_handle(handle) {
            return Ok(None);
        }
        // Annotation proxies dispatch their interface members through the reflection model,
        // which has the held annotation values and Java's proxy contract.
        if handle.kind() == crate::runtime::host_ref::HostKind::AnnotationProxy {
            return Ok(None);
        }
        // SetFromMap's `equals` is AbstractSet.equals, including an argument
        // that is a jar class implementing Set. Let the collection contract
        // below run it instead of HostRef's concrete-kind equality gate.
        if matches!(r.name.as_str(), "equals" | "hashCode")
            && ((r.name == "equals"
                && r.descriptor == EQUALS
                && receiver.is_some_and(|value| {
                    self.host.is_set_from_map(value)
                        || matches!(
                            self.host_collection_kind(value),
                            Some(CollectionKind::List | CollectionKind::Set | CollectionKind::Map)
                        )
                }))
                || (r.name == "hashCode"
                    && r.descriptor == HASH_CODE
                    && receiver.is_some_and(|value| {
                        matches!(
                            self.host_collection_kind(value),
                            Some(CollectionKind::List | CollectionKind::Set | CollectionKind::Map)
                        )
                    })))
        {
            return Ok(None);
        }
        if handle.kind() == crate::runtime::host_ref::HostKind::KotlinLazy
            && let Some(value) =
                crate::runtime::kotlin_stdlib::instance(self, r, receiver.unwrap_or(&Value::Ref(None)), args)
        {
            return value.map(Some);
        }
        // A callback's `toString`: counted, a text answered (`host_ref_text`).
        if handle.kind() == crate::runtime::host_ref::HostKind::Callback
            && r.name == "toString"
            && r.descriptor == "()Ljava/lang/String;"
            && args.is_empty()
        {
            let text = self.host_ref_text(handle, class, method)?;
            return Ok(text.map(|text| Value::Ref(Some(text))));
        }
        let mut nested = RuntimeNested {
            runtime: self,
            class,
            method,
        };
        let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("toString", "()Ljava/lang/String;", []) => handle
                .to_string(&mut nested)?
                .map(|text| Value::Ref(Some(text))),
            ("hashCode", HASH_CODE, []) => handle.hash_code(&mut nested)?.map(Value::Int),
            ("equals", EQUALS, [other]) => handle
                .equals(other, &mut nested)?
                .map(|equal| Value::Int(i32::from(equal))),
            // `Comparable.compareTo`, whatever the declared parameter type.
            ("compareTo", descriptor, [other]) if is_compare_to(descriptor) => {
                handle.compare_to(other, &mut nested)?.map(Value::Int)
            }
            _ => return Ok(None),
        };
        match answer {
            Some(answer) => Ok(Some(answer)),
            None => self.host.unknown_operand_call(r).map(Some),
        }
    }

    /// `handle.compareTo(other)`: its kind's row (`None` when unknown).
    pub(crate) fn host_ref_compare(
        &mut self,
        handle: &HostRef,
        other: &Value,
    ) -> Result<Option<i32>, NativeError> {
        handle.compare_to(other, &mut RuntimeNested::new(self))
    }

    /// `String.valueOf(handle)`: its kind's `toString`, a held value's text
    /// the runtime's own (`None` when that text is unknown).
    pub(crate) fn host_ref_text(
        &mut self,
        handle: &HostRef,
        class: &str,
        method: &str,
    ) -> Result<Option<String>, NativeError> {
        // A callback's text is its hidden class and identity hash: counted,
        // and a text answered (`callback_marker::CALLBACK_TEXT`), never the
        // `null` a jar would dereference where Java never fails.
        if handle.kind() == crate::runtime::host_ref::HostKind::Callback {
            let unknown = self.host.unknown_operand_call(&MethodRef {
                owner: "java/lang/Object".into(),
                name: "toString".into(),
                descriptor: "()Ljava/lang/String;".into(),
            })?;
            crate::runtime::refuse_unknown_value(&unknown)?;
            return Ok(Some(crate::runtime::callback_marker::CALLBACK_TEXT.into()));
        }
        if let Some(text) = self.host.registry_text(&Value::Host(handle.clone())) {
            return Ok(Some(text));
        }
        if matches!(
            handle.kind(),
            crate::runtime::host_ref::HostKind::GuavaTable | crate::runtime::host_ref::HostKind::GuavaCell
        ) {
            return self.guava_table_text(&Value::Host(handle.clone()));
        }
        if handle.kind() == crate::runtime::host_ref::HostKind::ItemStack {
            return self.item_stack_to_string_opt(&Value::Host(handle.clone()), class, method);
        }
        if crate::runtime::recipe_models::is_recipe_object_kind(handle.kind()) {
            return Ok(self
                .host
                .as_std_host()
                .and_then(|host| crate::runtime::recipe_models::object_to_string(host, handle)));
        }
        handle.to_string(&mut RuntimeNested {
            runtime: self,
            class,
            method,
        })
    }

    /// `Objects.equals`/`hashCode`/`hash`, `Arrays.hashCode(Object[])`, and a
    /// direct read of an identity hash (`Object.hashCode`/`Enum.hashCode` on a
    /// value that keeps it, `System.identityHashCode`), which is counted.
    /// `Ok(None)` leaves the call to the rest of the chain.
    pub(crate) fn invoke_object_methods(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            ("java/util/Objects", "equals", "(Ljava/lang/Object;Ljava/lang/Object;)Z") => {
                let [a, b] = args else { return Ok(None) };
                let equal = self.objects_equals(a, b)?;
                return Ok(Some(Value::Int(i32::from(equal))));
            }
            ("java/util/Objects", "hashCode", "(Ljava/lang/Object;)I") => {
                let [value] = args else { return Ok(None) };
                return match self.java_hash(value)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.host.unknown_operand_call(r).map(Some),
                };
            }
            ("java/util/Objects", "hash", "([Ljava/lang/Object;)I")
            | ("java/util/Arrays", "hashCode", "([Ljava/lang/Object;)I") => {
                let [array] = args else { return Ok(None) };
                if *array == Value::Ref(None) {
                    return Ok(Some(Value::Int(0)));
                }
                let Ok(elements) = self.array(array).map(std::borrow::Cow::into_owned) else {
                    return Ok(None);
                };
                // `Arrays.hashCode(Object[])`: `1`, then `31 * h + hash(e)`.
                let mut hash = 1_i32;
                for element in &elements {
                    let Some(part) = self.java_hash(element)? else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    hash = hash.wrapping_mul(31).wrapping_add(part);
                }
                return Ok(Some(Value::Int(hash)));
            }
            // `Arrays.deepHashCode`/`deepToString` (Java 25's bodies): a nested `Object[]` is
            // walked, which a cycle makes endless on the JVM (`StackOverflowError`), and here
            // too (`host_recursion.rs`), except where `deepToString` prints `[...]` (#250).
            ("java/util/Arrays", "deepHashCode", "([Ljava/lang/Object;)I") => {
                let [array] = args else { return Ok(None) };
                return match self.deep_hash(array)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.host.unknown_operand_call(r).map(Some),
                };
            }
            ("java/util/Arrays", "deepToString", "([Ljava/lang/Object;)Ljava/lang/String;") => {
                let [array] = args else { return Ok(None) };
                return match self.deep_text(array, &mut Vec::new())? {
                    Some(text) => Ok(Some(Value::Ref(Some(text)))),
                    None => self.host.unknown_operand_call(r).map(Some),
                };
            }
            ("java/lang/System", "identityHashCode", "(Ljava/lang/Object;)I") => {
                let [value] = args else { return Ok(None) };
                if *value == Value::Ref(None) {
                    return Ok(Some(Value::Int(0)));
                }
                return self.host.unknown_operand_call(r).map(Some);
            }
            _ => {}
        }
        // `o.hashCode()` that reaches `Object`'s or `Enum`'s body (a jar
        // class without its own, an enum constant, a `super.hashCode()`).
        if r.name == "hashCode"
            && r.descriptor == HASH_CODE
            && matches!(opcode, 0xb6 | 0xb7 | 0xb9)
            && let Some(receiver) = receiver
        {
            let keeps_identity = match self.equality_of(receiver) {
                Equality::Identity
                | Equality::Jar {
                    hash_code: None, ..
                } => true,
                // `super.hashCode()` from a class that overrides it.
                Equality::Jar { .. } => opcode == 0xb7 && keeps_object_members(&r.owner),
                _ => false,
            };
            if keeps_identity {
                return self.count_identity_hash().map(Some);
            }
            // `Map.Entry.hashCode()` is `host_value_hash`'s; an entry whose
            // key or value has no hash the runtime can compute is counted.
            if is_map_entry(receiver) {
                return match self.java_hash(receiver)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.host.unknown_operand_call(r).map(Some),
                };
            }
            // A box typed as `Object` (`Object i = 7; i.hashCode()`).
            if self.equality_of(receiver) == Equality::Platform
                && let Some(hash) = self.java_hash(receiver)?
            {
                return Ok(Some(Value::Int(hash)));
            }
            // A host set or map no model hashed (Guava's `ImmutableSet`/`ImmutableMap`, #223):
            // `AbstractSet`'s sum and `AbstractMap`'s sum of `hash(k) ^ hash(v)`, which every
            // `Set`/`Map` keeps (`host_value_hash`); an element it cannot hash is counted.
            if self.equality_of(receiver) == Equality::Host
                && matches!(
                    self.host_collection_kind(receiver),
                    Some(CollectionKind::Set | CollectionKind::Map)
                )
            {
                return match self.java_hash(receiver)? {
                    Some(hash) => Ok(Some(Value::Int(hash))),
                    None => self.host.unknown_operand_call(r).map(Some),
                };
            }
        }
        if r.name == "equals"
            && r.descriptor == EQUALS
            && matches!(opcode, 0xb6 | 0xb9)
            && let (Some(receiver), [other]) = (receiver, args)
            && is_map_entry(receiver)
        {
            let equal = self.java_equals(receiver, other)?;
            return Ok(Some(Value::Int(i32::from(equal))));
        }
        // `c.equals(x)` on a host collection: its real class's `equals`
        // (#208 review B1). A list, set or map answers its interface's
        // contract (`AbstractList`/`AbstractSet`/`AbstractMap`, and the
        // immutable and unmodifiable ones that keep it), which is `false` for
        // an argument of another family (`List.of(1).equals(Set.of(1))`);
        // every other collection (`ArrayDeque`, `PriorityQueue`,
        // `HashMap.values()`) keeps `Object.equals`, `==`. A call site typed
        // `Object` reaches the family's models through its interface. A jar
        // subclass with its own `equals` runs that instead (`equality_of`).
        if r.name == "equals"
            && r.descriptor == EQUALS
            && matches!(opcode, 0xb6 | 0xb9)
            && let (Some(receiver), [other]) = (receiver, args)
            && self.equality_of(receiver) == Equality::Host
            && let Some(contract) = self.equality_contract(receiver)
        {
            let interface = match contract {
                Contract::Identity => {
                    return Ok(Some(Value::Int(i32::from(identical(receiver, other)))));
                }
                Contract::List => "java/util/List",
                Contract::Set => "java/util/Set",
                Contract::Map => "java/util/Map",
            };
            let same_family = match self.equality_contract(other) {
                Some(theirs) => theirs == contract,
                None if *other == Value::Ref(None) => false,
                // A string, a box, a host model's other object: no collection.
                None if !matches!(self.equality_of(other), Equality::Jar { .. })
                    && !crate::runtime::jar_object::is_object(other) =>
                {
                    false
                }
                // A jar object: a `List` only if its class is one.
                None => match self.known_instance_of(other, interface) {
                    Some(is) => is,
                    None => {
                        self.host.unknown_operand_call(r)?;
                        return Ok(Some(Value::Int(0)));
                    }
                },
            };
            if !same_family {
                return Ok(Some(Value::Int(0)));
            }
            if let Some(equal) = self.identity_collection_equals(receiver, other, r)? {
                return Ok(Some(Value::Int(i32::from(equal))));
            }
            if r.owner == "java/lang/Object" {
                let typed = MethodRef {
                    owner: interface.into(),
                    name: r.name.clone(),
                    descriptor: r.descriptor.clone(),
                };
                if let Some(answer) =
                    self.invoke_list_equality(&typed, 0xb9, Some(receiver), args)?
                {
                    return Ok(Some(answer));
                }
                if contract == Contract::Set {
                    let equal = self.abstract_set_equals(receiver, other)?;
                    return Ok(Some(Value::Int(i32::from(equal))));
                }
                if self.host_collection_kind(other) == Some(CollectionKind::List) {
                    let equal = self.list_equals(receiver, other)?;
                    return Ok(Some(Value::Int(i32::from(equal))));
                }
                if matches!(contract, Contract::Set | Contract::Map)
                    && self.host_collection_kind(other).is_some()
                {
                    let step = usize::from(contract == Contract::Map) + 1;
                    let members = |values: Vec<Value>| {
                        let mut rows = values
                            .chunks(step)
                            .map(|row| row.iter().map(crate::runtime::value_marker).collect::<Vec<_>>())
                            .collect::<Vec<_>>();
                        rows.sort();
                        rows
                    };
                    let equal = members(self.collection_elements(receiver)?)
                        == members(self.collection_elements(other)?);
                    return Ok(Some(Value::Int(i32::from(equal))));
                }
                return self.host.invoke_instance(&typed, receiver, args).map(Some);
            }
            // A List/Collection-typed call still dispatches by the receiver's
            // concrete class.  The host's immutable-member hook is reserved
            // for immutable collections; mutable and view lists need the same
            // list contract here, including pure host values.
            if contract == Contract::List && is_collection_owner(&r.owner) {
                let equal = self.list_equals(receiver, other)?;
                return Ok(Some(Value::Int(i32::from(equal))));
            }
            if contract == Contract::Set && is_collection_owner(&r.owner) {
                let equal = self.abstract_set_equals(receiver, other)?;
                return Ok(Some(Value::Int(i32::from(equal))));
            }
            if contract == Contract::Map
                && is_collection_owner(&r.owner)
                && self.host_collection_kind(other).is_some()
            {
                let step = usize::from(contract == Contract::Map) + 1;
                let members = |values: Vec<Value>| {
                    let mut rows = values
                        .chunks(step)
                        .map(|row| row.iter().map(crate::runtime::value_marker).collect::<Vec<_>>())
                        .collect::<Vec<_>>();
                    rows.sort();
                    rows
                };
                let equal = members(self.collection_elements(receiver)?)
                    == members(self.collection_elements(other)?);
                return Ok(Some(Value::Int(i32::from(equal))));
            }
        }
        // `o.equals(x)` on a JDK object a jar built, whatever class the call names
        // (`Object o = new BigDecimal(..)` names `Object`): identity only where Java 25's
        // table shows its class keeps `Object.equals`, else its model or counted
        // (`java_equals`, `jdk_object_methods.rs`, #217). Collections, map entries and
        // files keep their own paths.
        if r.name == "equals"
            && r.descriptor == EQUALS
            && matches!(opcode, 0xb6 | 0xb9)
            && let (Some(receiver), [other]) = (receiver, args)
            && self.equality_of(receiver) == Equality::Host
            && self.host_collection_class(receiver).is_none()
            && !is_map_entry(receiver)
            && self.file_path(receiver).is_none()
            && self.jdk_base_class(receiver).is_some()
        {
            let equal = self.java_equals(receiver, other)?;
            return Ok(Some(Value::Int(i32::from(equal))));
        }
        if let Some(answer) = self.invoke_list_equality(r, opcode, receiver, args)? {
            return Ok(Some(answer));
        }
        self.invoke_content_search(r, opcode, receiver, args)
    }
}

/// Whether a value is one of the host's `Map.Entry` handles (`host_map_entry.rs`).
pub(crate) fn is_map_entry(value: &Value) -> bool {
    crate::runtime::host_map_entry::is_entry(value)
}

/// `a.equals(b)` for a string or a box `a`: equal values of the same kind. A
/// `Double`/`Float` compares canonical bits (`NaN` equals `NaN`, `0.0` is not
/// `-0.0`).
fn platform_equal(a: &Value, b: &Value) -> bool {
    match (&*boxed::canonical(a), &*boxed::canonical(b)) {
        (Value::Float(a), Value::Float(b)) => java_double_bits(*a) == java_double_bits(*b),
        // `Float.equals` compares `floatToIntBits` (one NaN, two zeros).
        (Value::Boxed(Boxed::Float(a)), Value::Boxed(Boxed::Float(b))) => {
            java_float_bits(f64::from(f32::from_bits(*a)))
                == java_float_bits(f64::from(f32::from_bits(*b)))
        }
        (a, b) => a == b,
    }
}

/// Whose `equals` a collection runs ([`Runtime::equality_contract`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Contract {
    List,
    Set,
    Map,
    Identity,
}

/// The JDK collection families [`Runtime::host_collection_kind`] tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionKind {
    List,
    Set,
    Map,
}

impl<H: Host> Runtime<'_, H> {
    /// The JDK class a host collection marker (or a jar object whose class
    /// extends a concrete JDK collection, which the host keeps a row for)
    /// is, as the receiver's own class rather than the call site's owner.
    pub(crate) fn host_collection_class(&self, value: &Value) -> Option<String> {
        // A `String` is no collection, whatever it spells.
        if crate::runtime::jar_object::spells_key(value) {
            return None;
        }
        // Kotlin's collection handles carry their exact concrete classes.
        if let Value::Host(handle) = value {
            match handle.kind() {
                crate::runtime::host_ref::HostKind::KotlinEnumEntries => {
                    return Some("kotlin/enums/EnumEntriesList".into());
                }
                crate::runtime::host_ref::HostKind::KotlinEmptyCollection => {
                    return Some(
                        match handle.key() {
                            "set" => "kotlin/collections/EmptySet",
                            "map" => "kotlin/collections/EmptyMap",
                            _ => "kotlin/collections/EmptyList",
                        }
                        .into(),
                    );
                }
                _ => {}
            }
        }
        // A collection the host made is the class it was made as (Guava's
        // `RegularImmutableList` too, #156 P14c).
        if let Value::Host(handle) = value
            && handle.kind() == crate::runtime::host_ref::HostKind::Collection
        {
            return Some(crate::runtime::jar_object::collection_class(handle.key()).to_owned());
        }
        // No text is a collection (#156 P14d2): only an object `new` made of
        // a JDK collection class, or of a jar subclass of one, has a row.
        let marker = expect_ref(value)?;
        let mut class = crate::runtime::jar_object::key_class(marker)
            .or_else(|| marker.split_once('#').map(|(class, _)| class))?
            .to_owned();
        // A jar subclass: the first JDK class up its chain.
        for _ in 0..MAX_SUPERCLASS_WALK {
            match self.class(&class) {
                Some(file) if !file.super_name.is_empty() => class = file.super_name.clone(),
                _ => break,
            }
        }
        (class.starts_with("java/util/") && self.host.holds_collection(value)).then_some(class)
    }

    /// Whose `equals` a host collection runs, by its real class: a list's,
    /// a set's or a map's contract, or `Object`'s identity (`ArrayDeque`,
    /// `PriorityQueue`, a map's `values()`). `None` for a value that is no
    /// host collection, or one whose class's family is not known.
    pub(crate) fn equality_contract(&self, value: &Value) -> Option<Contract> {
        let class = self.host_collection_class(value)?;
        // A map's view copy stands in for its view (`hash_collections.rs`):
        // `keySet()`/`entrySet()` are `AbstractSet`s, `values()` an
        // `AbstractCollection` (identity).
        if let Some(marker) = expect_ref(value)
            && let Some(kind) = self.host.view_copy_kind(marker)
        {
            return Some(match kind.as_str() {
                "values" => Contract::Identity,
                _ => Contract::Set,
            });
        }
        let is = |wanted: &str| crate::runtime::jdk_model::class_instance_of(&class, wanted);
        if is("java/util/List") {
            Some(Contract::List)
        } else if is("java/util/Set") {
            Some(Contract::Set)
        } else if is("java/util/Map") {
            Some(Contract::Map)
        } else if crate::runtime::jdk_closure::class(&class).is_some() {
            // A JDK collection of Java 25's table that is none of the three.
            Some(Contract::Identity)
        } else {
            None
        }
    }

    /// Whether a host collection is a `List` to `equals`: queues and deques are
    /// listed with the lists for their order, but keep `Object.equals`.
    pub(crate) fn compares_as_list(&self, value: &Value) -> bool {
        self.host_collection_kind(value) == Some(CollectionKind::List)
            && self.equality_contract(value) != Some(Contract::Identity)
    }

    /// Whether a host collection is a list, a set or a map.
    pub(crate) fn host_collection_kind(&self, value: &Value) -> Option<CollectionKind> {
        if let Value::Host(handle) = value {
            match handle.kind() {
                crate::runtime::host_ref::HostKind::KotlinEnumEntries => {
                    return Some(CollectionKind::List);
                }
                crate::runtime::host_ref::HostKind::KotlinEmptyCollection => {
                    return Some(match handle.key() {
                        "set" => CollectionKind::Set,
                        "map" => CollectionKind::Map,
                        _ => CollectionKind::List,
                    });
                }
                _ => {}
            }
        }
        let class = self.host_collection_class(value)?;
        if is_map_owner(&class) || java_immutable::supertypes(&class).contains(&"java/util/Map") {
            Some(CollectionKind::Map)
        } else if is_set_owner(&class)
            || java_immutable::supertypes(&class).contains(&"java/util/Set")
        {
            Some(CollectionKind::Set)
        } else if is_list_like_owner(&class)
            || java_immutable::supertypes(&class).contains(&"java/util/List")
        {
            Some(CollectionKind::List)
        } else {
            None
        }
    }

    /// A host collection's elements (a map's keys and values interleaved),
    /// in the order the host keeps them.
    pub(crate) fn collection_elements(&self, value: &Value) -> Result<Vec<Value>, NativeError> {
        if let Value::Host(handle) = value {
            if handle.kind() == crate::runtime::host_ref::HostKind::KotlinEmptyCollection {
                return Ok(Vec::new());
            }
            if handle.kind() == crate::runtime::host_ref::HostKind::KotlinEnumEntries {
                return Ok(handle
                    .values()
                    .and_then(|values| values.get(1..).map(ToOwned::to_owned))
                    .unwrap_or_default());
            }
        }
        runtime_collection_values(self.host, value)
    }
}

/// [`host_ref::Nested`] for the runtime: a held value's `hashCode`, `equals`
/// and text as the JVM runs them, a jar object's own bodies included.
/// `class` and `method` name the calling frame, for a library model's
/// `toString` that runs a callback.
pub(crate) struct RuntimeNested<'a, 'r, 'f, H: Host> {
    runtime: &'a mut Runtime<'r, H>,
    class: &'f str,
    method: &'f str,
}

/// What an element of an array is, for `Arrays.deepHashCode`/`deepToString`.
enum ArrayShape {
    NotArray,
    /// An `Object[]` (or any reference array), walked deeply.
    Objects,
    /// A primitive array, by its element descriptor (`I`, `J`...).
    Primitive(u8),
}

fn array_shape(value: &Value) -> ArrayShape {
    let Some(key) = crate::runtime::host_array::array_key(value) else {
        return ArrayShape::NotArray;
    };
    // A shared empty array's class is unknown, but empty either way: `[]`, hash `1`.
    if crate::runtime::host_array::is_shared_empty(key) {
        return ArrayShape::Objects;
    }
    match crate::runtime::host_array::class_of_key(key).as_bytes() {
        [
            b'[',
            kind @ (b'Z' | b'B' | b'C' | b'S' | b'I' | b'J' | b'F' | b'D'),
        ] => ArrayShape::Primitive(*kind),
        _ => ArrayShape::Objects,
    }
}

/// `Arrays.hashCode(<primitive>[])`: `1`, then `31 * h + Type.hashCode(e)`.
fn primitive_array_hash(kind: u8, values: &[Value]) -> Option<i32> {
    let mut hash = 1_i32;
    for value in values {
        let part = match (kind, value) {
            (b'Z', Value::Int(flag)) => {
                if *flag != 0 {
                    1231
                } else {
                    1237
                }
            }
            (b'B' | b'C' | b'S' | b'I', Value::Int(int)) => *int,
            (b'J', Value::Long(long)) => long_hash(*long),
            // `Float.floatToIntBits`: one NaN.
            (b'F', Value::Float(float)) => {
                if float.is_nan() {
                    0x7fc0_0000
                } else {
                    (*float as f32).to_bits() as i32
                }
            }
            (b'D', Value::Float(double)) => double_hash(*double),
            _ => return None,
        };
        hash = hash.wrapping_mul(31).wrapping_add(part);
    }
    Some(hash)
}

/// `Arrays.toString(<primitive>[])`; `None` for a `float[]`/`double[]`, whose elements'
/// `Float.toString`/`Double.toString` this does not reproduce.
fn primitive_array_text(kind: u8, values: &[Value]) -> Option<String> {
    let parts = values
        .iter()
        .map(|value| {
            Some(match (kind, value) {
                (b'Z', Value::Int(flag)) => (*flag != 0).to_string(),
                (b'B' | b'S' | b'I', Value::Int(int)) => int.to_string(),
                (b'C', Value::Int(unit)) => char::from_u32(*unit as u32)?.to_string(),
                (b'J', Value::Long(long)) => long.to_string(),
                _ => return None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("[{}]", parts.join(", ")))
}

/// `a == b` as a collection's shortcut reads it: two handles only where the
/// same object is proved (`HostRef::same_object`), since equal keys may be two
/// objects; any other value by equality (a `float` never, for `NaN`).
pub(crate) fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Host(left), Value::Host(right)) => left.same_object(right) == Some(true),
        _ => a == b && !matches!(a, Value::Float(_)),
    }
}

impl<'a, 'r, H: Host> RuntimeNested<'a, 'r, 'static, H> {
    pub(crate) fn new(runtime: &'a mut Runtime<'r, H>) -> Self {
        Self {
            runtime,
            class: "",
            method: "",
        }
    }
}

impl<H: Host> host_ref::Nested for RuntimeNested<'_, '_, '_, H> {
    fn hash(&mut self, value: &Value) -> Result<Option<i32>, NativeError> {
        self.runtime.java_hash(value)
    }

    fn equals(&mut self, a: &Value, b: &Value) -> Result<Option<bool>, NativeError> {
        self.runtime.objects_equals(a, b).map(Some)
    }

    fn collection_entries(&mut self, value: &Value) -> Option<Vec<Value>> {
        self.runtime.host.mutable_collection_entries(value)
    }

    fn text(&mut self, value: &Value) -> Result<Option<String>, NativeError> {
        // One level of a nested `String.valueOf` (#250): a cycle ends in a `StackOverflowError`.
        let _level = crate::runtime::host_recursion::enter()?;
        // A `Class`'s row asks here (`host_class.rs`): the runtime holds the
        // class file that says whether it is an interface.
        if let Some(name) = crate::runtime::host_class::handle_name(value) {
            return Ok(self.runtime.class_object_text(name));
        }
        if let Value::Host(handle) = value
            && !crate::runtime::jar_object::is_object_handle(handle)
        {
            if let Some(text) = self.runtime.host.registry_text(value) {
                return Ok(Some(text));
            }
            return handle.to_string(self);
        }
        self.runtime
            .value_of_text(value, "Ljava/lang/Object;", self.class, self.method)
            .map(Some)
    }
    fn gson_token_type(&mut self, value: &Value) -> Option<Value> {
        self.runtime.gson_token_type(value)
    }

    fn guava_token_type(&mut self, value: &Value) -> Option<Value> {
        crate::runtime::jar_object::object_key(value)?;
        self.runtime.token_type(value)
    }

    fn component_json(&mut self, value: &Value) -> Option<serde_json::Value> {
        crate::runtime::facade_text::json_now(value, self.runtime.host.component_states())
    }

    fn voxel_shape_to_string(&mut self, key: &str) -> Option<String> {
        self.runtime.host.voxel_shape_to_string(key)
    }

    fn interaction_result_success(&mut self, key: &str) -> Option<(Value, Value)> {
        self.runtime
            .host
            .as_std_host()
            .and_then(|host| crate::runtime::block_use::success_parts_in_host(host, key))
    }

    fn interaction_item_context(&mut self, key: &str) -> Option<(bool, Value)> {
        self.runtime
            .host
            .as_std_host()
            .and_then(|host| crate::runtime::block_use::item_context_parts_in_host(host, key))
    }

    fn uuid_bits(&mut self, value: &Value) -> Option<(i64, i64)> {
        self.runtime.host.constructed_uuid(value)
    }

    fn is_fastutil_entry(&mut self, value: &Value) -> bool {
        self.runtime.host.map_entry_of_fastutil_map(value)
    }

    fn map_entry_parts(&mut self, value: &Value) -> Option<(Value, Value)> {
        if self
            .runtime
            .uncertain_reachable(value, &crate::runtime::jar_text::object_to_string())
            .is_some()
        {
            return None;
        }
        self.runtime.host.map_entry_parts(value)
    }

    fn server_value_key(&mut self, value: &Value) -> Option<Option<String>> {
        self.runtime.jar_server_value_key(value)
    }
}

/// Whether `descriptor` is a `compareTo`'s: one reference parameter, `int`
/// result (`(Ljava/lang/Object;)I` through `Comparable`, `(Ljava/nio/file/Path;)I`
/// on the class).
pub(crate) fn is_compare_to(descriptor: &str) -> bool {
    descriptor
        .strip_prefix("(L")
        .and_then(|rest| rest.strip_suffix(";)I"))
        .is_some_and(|class| !class.contains([';', '(', ')']))
}
