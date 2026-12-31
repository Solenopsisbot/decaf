//! `java.util.Comparator` values and the stream sources and value-list
//! terminals config and service code reaches beyond `map`/`filter`/`collect`.
//!
//! A stream source owns the list of its elements (`Runtime::streams`); the
//! stages and the per-element terminals run lazily over it
//! (`stream_pipeline.rs`). This module adds the sources and terminals real
//! jars stopped on:
//!
//! * `IntStream.range`/`rangeClosed`/`of` and the `LongStream` ranges, and
//!   `sum` (Xaero's config options enumerate their indices with
//!   `IntStream.rangeClosed(min, max).mapToObj(...)`).
//! * The comparators `sorted`, `max` and `min` take (rrls picks its
//!   highest-priority service with `stream.max(COMPARATOR)`).
//!
//! A comparator the runtime makes is a callback handle
//! (`callback_marker::composite`, `HostKind::Callback`), never text, so no
//! `String` is one and none can be read out of one (#261 re-review). Its
//! operation and operands are the row's:
//!
//! * `cmp.natural`: `Comparator.naturalOrder()`, one object;
//! * `cmp.reverse-natural`: `reverseOrder()` (both classes), one object;
//! * `cmp.reverse` over `c`: `c.reversed()`, `Collections.reverseOrder(c)`,
//!   with the JDK's unwrapping (`c.reversed().reversed() == c`, natural and
//!   reverse order each other's `reversed()`); equal by its operand, as
//!   `ReverseComparator2` is;
//! * `cmp.key` over `f`: `Comparator.comparing(f)` and the `comparingInt`,
//!   `comparingLong`, `comparingDouble` forms;
//! * `cmp.keycmp` over `f`, `c`: `Comparator.comparing(f, c)`;
//! * `cmp.then` over `a`, `b`: `a.thenComparing(b)`;
//! * `cmp.entry-key` / `cmp.entry-value`: `Map.Entry.comparingByKey()` /
//!   `comparingByValue()`, one object each.
//!
//! Any other comparator value (a jar lambda, method reference or
//! `Comparator` object) is called through the callback path. Natural order
//! covers the boxed numbers, characters, booleans and strings
//! (`String.compareTo` over UTF-16 units); anything else is refused with a
//! named reason rather than ordered arbitrarily.

use std::borrow::Cow;

use crate::runtime::jdk_model::MAX_SPLITERATOR_ELEMENTS;
use crate::runtime::{Boxed, MethodRef, NativeError, Value, expect_ref};

/// The streams whose JDK spliterator reports SIZED (#166 F3): the lazy
/// pipeline (`stream_pipeline.rs`) reads it, so `count()` of a SIZED
/// pipeline answers the size without traversing (JDK 25's
/// `ReduceOps.makeRefCounting`): no `peek` or `map` runs, and a `sorted()`
/// never compares, so `Stream.of(new int[0], new int[0]).sorted().count()`
/// is `2`, not the `ClassCastException` of comparing two arrays.
#[derive(Default)]
pub(crate) struct StreamPlan {
    sized: std::collections::BTreeSet<String>,
}

/// `String.CASE_INSENSITIVE_ORDER`: one comparator object, as the JDK's is.
pub(crate) fn case_insensitive_order() -> Value {
    comparator("case-insensitive", &[])
}

/// A comparator the runtime makes: a callback composite (`callback_marker`)
/// whose operation is `cmp.<op>` over `operands`. An operand-free one is a
/// singleton (one key), as the JDK's are.
fn comparator(op: &str, operands: &[&Value]) -> Value {
    crate::runtime::callback_marker::composite(&format!("cmp.{op}"), operands)
}

/// The comparator `value` is when the runtime made it: its `cmp.` operation
/// (without the prefix) and operands.
fn made_comparator(value: &Value) -> Option<(String, Vec<Value>)> {
    let (op, operands) = crate::runtime::callback_marker::composite_of(value)?;
    Some((op.strip_prefix("cmp.")?.to_owned(), operands))
}

/// `Objects.requireNonNull(value)`: a `NullPointerException` with no
/// message, as every `Comparator` factory throws for a `null` argument.
fn require_non_null(values: &[Value]) -> Result<(), NativeError> {
    if values.contains(&Value::Ref(None)) {
        return Err(NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: None,
            frame: None,
        });
    }
    Ok(())
}

/// `Collections.reverseOrder(c)`, which `Comparator.reversed()` calls: the
/// reverse-order singleton for `null`, natural order for it, the operand
/// of a reversed comparator (`c.reversed().reversed() == c`), otherwise a
/// new `ReverseComparator2` over `c`.
pub(crate) fn reverse_of(c: &Value) -> Value {
    if *c == Value::Ref(None) {
        return comparator("reverse-natural", &[]);
    }
    match made_comparator(c) {
        Some((op, _)) if op == "reverse-natural" => comparator("natural", &[]),
        Some((op, _)) if op == "natural" => comparator("reverse-natural", &[]),
        Some((op, operands)) if op == "reverse" && operands.len() == 1 => operands[0].clone(),
        _ => comparator("reverse", &[c]),
    }
}

/// `Comparator`'s static factories and `Map.Entry`'s comparators.
pub(crate) fn comparator_static(
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let value = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        ("java/util/Comparator", "naturalOrder", "()Ljava/util/Comparator;") => {
            comparator("natural", &[])
        }
        (
            "java/util/Comparator" | "java/util/Collections",
            "reverseOrder",
            "()Ljava/util/Comparator;",
        ) => comparator("reverse-natural", &[]),
        (
            "java/util/Collections",
            "reverseOrder",
            "(Ljava/util/Comparator;)Ljava/util/Comparator;",
        ) => reverse_of(args.first().unwrap_or(&Value::Ref(None))),
        (
            "java/util/Comparator",
            "comparing" | "comparingInt" | "comparingLong" | "comparingDouble",
            descriptor,
        ) if descriptor.ends_with(")Ljava/util/Comparator;") => {
            if let Err(error) = require_non_null(args) {
                return Some(Err(error));
            }
            match args {
                [key] => comparator("key", &[key]),
                [key, order] => comparator("keycmp", &[key, order]),
                _ => return None,
            }
        }
        ("java/util/Map$Entry", "comparingByKey", "()Ljava/util/Comparator;") => {
            comparator("entry-key", &[])
        }
        ("java/util/Map$Entry", "comparingByValue", "()Ljava/util/Comparator;") => {
            comparator("entry-value", &[])
        }
        _ => return None,
    };
    Some(Ok(value))
}

/// `reversed()` and `thenComparing*` on any comparator value: one the
/// runtime made or a jar lambda. Combining needs no callback to run.
pub(crate) fn comparator_instance(
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != "java/util/Comparator" || matches!(receiver, Value::Ref(None)) {
        return None;
    }
    let value = match (r.name.as_str(), r.descriptor.as_str()) {
        ("reversed", "()Ljava/util/Comparator;") => reverse_of(receiver),
        ("thenComparing", "(Ljava/util/Comparator;)Ljava/util/Comparator;") => {
            let other = args.first()?;
            if let Err(error) = require_non_null(args) {
                return Some(Err(error));
            }
            comparator("then", &[receiver, other])
        }
        (
            "thenComparing" | "thenComparingInt" | "thenComparingLong" | "thenComparingDouble",
            descriptor,
        ) if descriptor.ends_with(")Ljava/util/Comparator;") => {
            if let Err(error) = require_non_null(args) {
                return Some(Err(error));
            }
            let key = match args {
                [key] => comparator("key", &[key]),
                [key, order] => comparator("keycmp", &[key, order]),
                _ => return None,
            };
            comparator("then", &[receiver, &key])
        }
        _ => return None,
    };
    Some(Ok(value))
}

/// An integral boxed or primitive value, widened to `long`.
fn integral(value: &Value) -> Option<i64> {
    match value {
        Value::Int(value) => Some(i64::from(*value)),
        Value::Long(value) => Some(*value),
        Value::Boxed(boxed @ (Boxed::Integer(_) | Boxed::Short(_) | Boxed::Byte(_))) => {
            Some(i64::from(boxed.int()))
        }
        _ => None,
    }
}

/// The sum of `values` when each is a `double` holding an integer and every
/// partial sum stays within 2^53, where any order of addition, compensated or
/// not, gives the one exact result. `None` for any other element or sum.
fn exact_integer_sum(values: &[Value]) -> Option<f64> {
    const EXACT: i64 = 1 << 53;
    // The partial sums are kept as integers: a `double` addition past 2^53
    // rounds, which would hide that the sum left the exact range.
    let mut sum = 0_i64;
    for value in values {
        let Value::Float(element) = value else {
            return None;
        };
        if !element.is_finite() || element.fract() != 0.0 || element.abs() > EXACT as f64 {
            return None;
        }
        sum += *element as i64;
        if sum.abs() > EXACT {
            return None;
        }
    }
    Some(sum as f64)
}

fn floating(value: &Value) -> Option<f64> {
    match value {
        Value::Float(value) => Some(*value),
        Value::Boxed(Boxed::Float(bits)) => Some(f64::from(f32::from_bits(*bits))),
        _ => None,
    }
}

/// `Comparable.compareTo` for the values whose natural order the JDK defines
/// and the runtime can read.
pub(crate) fn null_compare_message(value: &Value) -> Option<&'static str> {
    let class = match value {
        Value::Ref(Some(_)) => "java/lang/String",
        Value::Int(_) => "java/lang/Integer",
        Value::Long(_) => "java/lang/Long",
        Value::Float(_) => "java/lang/Double",
        Value::Boxed(boxed) => boxed.class(),
        _ => return None,
    };
    Some(match class {
        "java/lang/Byte" => "Cannot read field \"value\" because \"anotherByte\" is null",
        "java/lang/Short" => "Cannot read field \"value\" because \"anotherShort\" is null",
        "java/lang/Integer" => "Cannot read field \"value\" because \"anotherInteger\" is null",
        "java/lang/Long" => "Cannot read field \"value\" because \"anotherLong\" is null",
        "java/lang/Float" => "Cannot read field \"value\" because \"anotherFloat\" is null",
        "java/lang/Double" => "Cannot read field \"value\" because \"anotherDouble\" is null",
        "java/lang/Character" => "Cannot read field \"value\" because \"anotherCharacter\" is null",
        "java/lang/Boolean" => "Cannot read field \"value\" because \"b\" is null",
        "java/lang/String" => "Cannot read field \"value\" because \"anotherString\" is null",
        _ => return None,
    })
}

pub(crate) fn natural_compare(a: &Value, b: &Value) -> Result<i32, NativeError> {
    if matches!(a, Value::Ref(None)) {
        return Err(NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: None,
            frame: None,
        });
    }
    if matches!(b, Value::Ref(None))
        && let Some(message) = null_compare_message(a)
    {
        return Err(NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: Some(message.into()),
            frame: None,
        });
    }
    // Each boxed bridge casts its argument to the same final class. Keep the
    // logical Integer representation (`Value::Int`) paired with Boxed::Integer,
    // but reject cross-class comparisons with Java's ClassCastException.
    // The common names are borrowed: a fastutil tree's pick compares every key.
    let class = |value: &Value| -> Option<Cow<'static, str>> {
        match value {
            // A String that spells a runtime marker remains a String. Runtime
            // enum values are recognized by jar_compare from their owned handle
            // or recorded marker, never by this text classifier.
            Value::Ref(Some(_)) => Some("java/lang/String".into()),
            Value::Int(_) => Some("java/lang/Integer".into()),
            Value::Boxed(boxed) => Some(boxed.class().into()),
            _ => crate::runtime::class_of_value(value).map(Cow::Owned),
        }
    };
    let own_class = class(a);
    let other_class = class(b);
    if let (Some(own), Some(other)) = (own_class.as_deref(), other_class.as_deref())
        && own != other
    {
        return Err(crate::runtime::checkcast::class_cast_exception(other, own));
    }
    if matches!(
        own_class.as_deref(),
        Some("java/lang/Integer" | "java/lang/Long" | "java/lang/Byte" | "java/lang/Short")
    ) {
        let left = integral(a).unwrap();
        let right = integral(b).unwrap();
        return if matches!(
            own_class.as_deref(),
            Some("java/lang/Byte" | "java/lang/Short")
        ) {
            Ok((left - right) as i32)
        } else {
            Ok(left.cmp(&right) as i32)
        };
    }
    // `Character.compareTo` is the code-unit difference, not a sign.
    if own_class.as_deref() == Some("java/lang/Character") {
        let unit = |value: &Value| match value {
            Value::Boxed(Boxed::Character(unit)) => Some(i32::from(*unit)),
            _ => None,
        };
        return Ok(unit(a).unwrap() - unit(b).unwrap());
    }
    if matches!(
        own_class.as_deref(),
        Some("java/lang/Double" | "java/lang/Float")
    ) {
        let left = floating(a).unwrap();
        let right = floating(b).unwrap();
        // `Double.compare`: -0.0 < 0.0 and NaN above everything.
        return Ok(left.total_cmp(&right) as i32);
    }
    if own_class.as_deref() == Some("java/lang/Boolean") {
        let boolean = |value: &Value| match value {
            Value::Boxed(Boxed::Boolean(flag)) => Some(*flag),
            _ => None,
        };
        return Ok(boolean(a).unwrap().cmp(&boolean(b).unwrap()) as i32);
    }
    if own_class.as_deref() == Some("java/lang/String") {
        let (Value::Ref(Some(a)), Value::Ref(Some(b))) = (a, b) else {
            return Err(NativeError::Metadata(
                "String.compareTo lost its String operands".into(),
            ));
        };
        // `String.compareTo`: the first differing UTF-16 unit, else the
        // length difference.
        let (mut left, mut right) = (a.encode_utf16(), b.encode_utf16());
        loop {
            match (left.next(), right.next()) {
                (Some(x), Some(y)) if x != y => return Ok(i32::from(x) - i32::from(y)),
                (Some(_), Some(_)) => continue,
                _ => {
                    return Ok(a.encode_utf16().count() as i32 - b.encode_utf16().count() as i32);
                }
            }
        }
    }
    // `((Comparable) a).compareTo(b)`: a handle whose kind is known not to
    // be `Comparable` (an array) fails the cast, as `ComparableTimSort` does.
    if let Value::Host(handle) = a
        && handle.instance_of("java/lang/Comparable", &crate::runtime::host_ref::JdkHierarchy) == Some(false)
        && let Some(class) = handle.class()
    {
        return Err(crate::runtime::checkcast::class_cast_exception(
            class,
            "java/lang/Comparable",
        ));
    }
    // `String.compareTo(Object)`/`Integer.compareTo(Object)`... are bridges
    // that cast the argument to their own class: a handle of another known
    // class fails that cast (`"s".compareTo(new int[0])`).
    let own = match a {
        Value::Ref(Some(text)) if crate::runtime::value_class::is_plain_string(text) => {
            Some("java/lang/String")
        }
        Value::Boxed(boxed) => Some(boxed.class()),
        _ => None,
    };
    if let (Some(own), Value::Host(other)) = (own, b)
        && other.instance_of(own, &crate::runtime::host_ref::JdkHierarchy) == Some(false)
        && let Some(class) = other.class()
    {
        return Err(crate::runtime::checkcast::class_cast_exception(class, own));
    }
    Err(NativeError::Metadata(format!(
        "natural order of {} and {} is not modelled",
        super::describe_value(a),
        super::describe_value(b)
    )))
}

impl<H: crate::runtime::Host> crate::runtime::Runtime<'_, H> {
    /// `comparator.compare(a, b)`, for a modelled comparator marker or any
    /// comparator value the callback path can run.
    pub(crate) fn compare_with(
        &mut self,
        comparator: &Value,
        a: &Value,
        b: &Value,
    ) -> Result<i32, NativeError> {
        // One level of a composed comparator (#250): a chain as deep as a jar builds it ends
        // in a `StackOverflowError`, as Java's lambda chain does.
        let _level = crate::runtime::host_recursion::enter()?;
        // `sorted(null)` and `List.sort(null)` mean natural order.
        if *comparator == Value::Ref(None) {
            return self.natural_order(a, b);
        }
        // Any comparator the runtime did not make (a jar lambda, method
        // reference or `Comparator` object) runs its own `compare`.
        let Some((op, operands)) = made_comparator(comparator) else {
            let result = self.apply_callback(comparator, &[a.clone(), b.clone()])?;
            return super::boxed_integer(&result).ok_or_else(|| {
                NativeError::Metadata(format!(
                    "Comparator.compare answered {}",
                    super::describe_value(&result)
                ))
            });
        };
        let operand = |at: usize| operands.get(at).cloned().unwrap_or(Value::Ref(None));
        match op.as_str() {
            "natural" => self.natural_order(a, b),
            "case-insensitive" => match crate::runtime::string_ignore_case::case_insensitive_order(a, b)? {
                Some(order) => Ok(order),
                // A marker or a host handle has no text to compare: counted as
                // the `String` method it would run, answering "equal".
                None => {
                    self.host.unknown_operand_call(&MethodRef {
                        owner: "java/lang/String".into(),
                        name: "compareToIgnoreCase".into(),
                        descriptor: "(Ljava/lang/String;)I".into(),
                    })?;
                    Ok(0)
                }
            },
            "reverse-natural" => self.natural_order(b, a),
            "reverse" => self.compare_with(&operand(0), b, a),
            "key" => {
                let key = operand(0);
                let left = self.apply_callback(&key, std::slice::from_ref(a))?;
                let right = self.apply_callback(&key, std::slice::from_ref(b))?;
                self.natural_order(&left, &right)
            }
            "keycmp" => {
                let (key, order) = (operand(0), operand(1));
                let left = self.apply_callback(&key, std::slice::from_ref(a))?;
                let right = self.apply_callback(&key, std::slice::from_ref(b))?;
                self.compare_with(&order, &left, &right)
            }
            "then" => match self.compare_with(&operand(0), a, b)? {
                0 => self.compare_with(&operand(1), a, b),
                order => Ok(order),
            },
            "entry-key" | "entry-value" => {
                // `Map.Entry.comparingByKey/Value`: `c1.getKey().compareTo(c2.getKey())`, each
                // read as the entry's own accessor reads it (`host_map_entry.rs`). An entry whose
                // contents are unknown (a Gson reading after a write, B8) is that accessor's
                // counted call, answering its neutral value, never an internal error (#221
                // review 7, B12).
                let key = op == "entry-key";
                let mut part = |entry: &Value| -> Result<Value, NativeError> {
                    match self.host.map_entry_parts(entry) {
                        Some((k, v)) => Ok(if key { k } else { v }),
                        None => self.host.unknown_operand_call(&MethodRef {
                            owner: "java/util/Map$Entry".into(),
                            name: if key { "getKey" } else { "getValue" }.into(),
                            descriptor: "()Ljava/lang/Object;".into(),
                        }),
                    }
                };
                let left = part(a)?;
                let right = part(b)?;
                self.natural_order(&left, &right)
            }
            _ => Err(NativeError::Metadata(format!(
                "unsupported comparator cmp.{op}"
            ))),
        }
    }

    /// `Comparator.compare(a, b)` called by jar code on a modelled marker.
    pub(crate) fn invoke_modelled_comparator(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner != "java/util/Comparator"
            || r.name != "compare"
            || r.descriptor != "(Ljava/lang/Object;Ljava/lang/Object;)I"
        {
            return Ok(None);
        }
        let Some(receiver) = receiver.filter(|value| made_comparator(value).is_some()) else {
            return Ok(None);
        };
        let (Some(a), Some(b)) = (args.first(), args.get(1)) else {
            return Ok(None);
        };
        Ok(Some(Value::Int(self.compare_with(receiver, a, b)?)))
    }

    /// `List.sort(comparator)`, `Collections.sort(list)` and
    /// `Collections.sort(list, comparator)` on a list the host holds.
    ///
    /// The host keeps the elements but cannot run a jar comparator, so the
    /// runtime sorts them here and writes them back through the host's own
    /// `clear`/`add`. A list the host does not hold mutably (an immutable
    /// `List.of`) is left to the host.
    pub(crate) fn invoke_list_sort(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let (list, comparator) = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            // One argument only where `sequenced.rs` added the reverse order.
            (
                "java/util/Collections",
                "sort",
                "(Ljava/util/List;)V" | "(Ljava/util/List;Ljava/util/Comparator;)V",
            ) => (
                args.first().cloned(),
                args.get(1).cloned().unwrap_or(Value::Ref(None)),
            ),
            (owner, "sort", "(Ljava/util/Comparator;)V") if super::is_list_owner(owner) => (
                receiver.cloned(),
                args.first().cloned().unwrap_or(Value::Ref(None)),
            ),
            _ => return Ok(None),
        };
        let Some(list) = list else {
            return Ok(None);
        };
        let key = match &list {
            Value::Host(handle) => Some(handle.key().to_owned()),
            Value::Ref(Some(marker)) => Some(marker.clone()),
            _ => None,
        };
        // An immutable or unmodifiable list's `sort` throws whatever its size
        // (`ImmutableCollections`' and `UnmodifiableList`'s own `sort`), and
        // `Collections.sort` calls it: a sub-list of one is just as
        // unmodifiable (#558 review).
        // A `subList` of `Collections.singletonList` sorts by `set` too.
        let fixed_range = key.as_deref().is_some_and(|marker| {
            self.host.collection_contents_fixed(marker)
                && self.host_collection_class(&list).as_deref()
                    == Some("java/util/AbstractList$RandomAccessSubList")
        }) && !crate::runtime::runtime_collection_values(self.host, &list)?.is_empty();
        if fixed_range {
            return Err(NativeError::UncaughtException {
                class: "java/lang/UnsupportedOperationException".into(),
                message: None,
                frame: None,
            });
        }
        if key.as_deref().is_some_and(|marker| {
            self.host.is_unmodifiable_collection(marker)
                || self.host_collection_class(&list).is_some_and(|class| {
                    matches!(
                        class.as_str(),
                        "java/util/ImmutableCollections$List12"
                            | "java/util/ImmutableCollections$ListN"
                            | "java/util/ImmutableCollections$SubList"
                    )
                })
        }) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/UnsupportedOperationException".into(),
                message: None,
                frame: None,
            });
        }
        let through_view = key.as_deref().is_some_and(|marker| {
            let under = self.peel_reversed(marker);
            self.host.view_sort(&under)
        });
        self.host.note_view_sort(None);
        if key
            .as_deref()
            .is_some_and(|marker| !through_view && self.host.is_detached_sub_list(marker))
            || key
                .as_deref()
                .is_some_and(|marker| !through_view && self.host.sub_list_link(marker).is_some())
        {
            if key
                .as_deref()
                .is_some_and(|marker| self.host.sub_list_link(marker).is_some())
                && let Some(marker) = key.as_deref()
            {
                self.mark_sub_list_unknown(marker);
            }
            self.host.unknown_operand_call(r)?;
            return Ok(Some(Value::Void));
        }
        let Some(items) = self.host.mutable_collection_values(&list) else {
            return Ok(None);
        };
        let mut values = items.clone();
        // `ArrayList.sort` sorts its own array, which a comparator that
        // throws leaves part-merged; `List.sort`'s default sorts a copy and
        // writes nothing back then.
        let in_place = self
            .host_collection_class(&list)
            .is_some_and(|class| class == "java/util/ArrayList")
            && !through_view;
        // A comparator that changes the list: the JDK sorts its array (or a
        // copy) around the change and then checks `modCount`. Not modelled:
        // counted, with the exception a structural change ends in.
        let expected = self.capture_mod_count(&list);
        let changed_under = |this: &mut Self| -> Result<Option<bool>, NativeError> {
            let structural = this.capture_mod_count(&list) != expected;
            let now = this.host.mutable_collection_values(&list);
            let same = now.is_some_and(|now| crate::runtime::same_items(&now, &items));
            Ok((structural || !same).then_some(structural))
        };
        let sorted = match self.sort_in_place(&mut values, &comparator) {
            Ok(()) => values,
            Err(error) => {
                if in_place {
                    self.host.replace_mutable_collection(&list, values);
                }
                return Err(error);
            }
        };
        if let Some(structural) = changed_under(self)? {
            self.host.unknown_operand_call(r)?;
            if structural {
                return Err(NativeError::UncaughtException {
                    class: "java/util/ConcurrentModificationException".into(),
                    message: None,
                    frame: None,
                });
            }
        }
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: "java/util/List".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        // `Arrays.asList`'s view sorts its array in place: no structural
        // change (`array_views.rs`).
        // So does a view still here (`Collections.sort(view)`, which keeps
        // no comparator to reverse); over a list that cannot be modified it
        // goes on to `clear`, which throws.
        let view_set = expect_ref(&list).is_some_and(|marker| {
            let under = self.peel_reversed(marker);
            through_view || (under != *marker && !self.host.collection_contents_fixed(&under))
        });
        if view_set
            || matches!(
                self.host_collection_class(&list).as_deref(),
                Some(crate::runtime::array_views::CLASS | crate::runtime::array_views::WINDOW_CLASS)
            )
        {
            self.host.replace_mutable_collection(&list, sorted);
            return Ok(Some(Value::Void));
        }
        self.host
            .invoke_instance(&method("clear", "()V"), &list, &[])?;
        let add = method("add", "(Ljava/lang/Object;)Z");
        for value in sorted {
            self.host.invoke_instance(&add, &list, &[value])?;
        }
        Ok(Some(Value::Void))
    }

    /// `Collections.reverse(list)` reverses a mutable host list in place.
    pub(crate) fn invoke_list_reverse(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !(r.owner == "java/util/Collections"
            && r.name == "reverse"
            && r.descriptor == "(Ljava/util/List;)V")
        {
            return Ok(None);
        }
        let Some(list) = args.first() else {
            return Ok(None);
        };
        if matches!(list, Value::Ref(None)) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: Some(
                    "Cannot invoke \"java.util.List.size()\" because \"list\" is null".into(),
                ),
                frame: None,
            });
        }
        // A list is a host handle (`Value::Host`, keyed `list/…`, `sublist/…`) or an older `Ref`
        // marker: the view checks below need its key either way. (`expect_ref` alone missed every
        // handle, so a subList view was reversed as a detached copy, silently.)
        let key: Option<String> = match list {
            Value::Host(handle) => Some(handle.key().to_owned()),
            Value::Ref(Some(marker)) => Some(marker.clone()),
            _ => None,
        };
        let under = key.as_deref().map(|marker| self.peel_reversed(marker));
        let immutable = under.as_deref().is_some_and(|under| {
            key.as_deref() != Some(under) && self.host.collection_contents_fixed(under)
        }) || self
            .host_collection_class(list)
            .is_some_and(|class| class.starts_with("java/util/ImmutableCollections$"))
            || key
                .as_deref()
                .is_some_and(|marker| self.host.is_jdk_list_of(marker))
            || key
                .as_deref()
                .is_some_and(|marker| self.host.unmodifiable_view_source(marker).is_some())
            || key
                .as_deref()
                .is_some_and(|marker| self.host.is_unmodifiable_collection(marker));
        if immutable {
            let size = crate::runtime::runtime_collection_values(self.host, list)?.len();
            if size >= 2 {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/UnsupportedOperationException".into(),
                    message: None,
                    frame: None,
                });
            }
            return Ok(Some(Value::Void));
        }
        if key
            .as_deref()
            .is_some_and(|marker| self.host.sub_list_link(marker).is_some())
        {
            if let Some(marker) = key.as_deref() {
                self.mark_sub_list_unknown(marker);
            }
            self.host.unknown_operand_call(r)?;
            return Ok(Some(Value::Void));
        }
        if key
            .as_deref()
            .is_some_and(|marker| self.host.is_detached_sub_list(marker))
        {
            // Counted once, and answered as a no-op: returning `None` here would
            // let the fallback count the same call a second time.
            self.host.unknown_operand_call(r)?;
            return Ok(Some(Value::Void));
        }
        let Some(mut values) = self.host.mutable_collection_values(list) else {
            self.host.unknown_operand_call(r)?;
            return Ok(None);
        };
        if key
            .as_deref()
            .is_some_and(|marker| self.host.sub_list_link(marker).is_some())
        {
            let set = MethodRef {
                owner: "java/util/List".into(),
                name: "set".into(),
                descriptor: "(ILjava/lang/Object;)Ljava/lang/Object;".into(),
            };
            let n = values.len();
            for i in 0..n / 2 {
                let j = n - 1 - i;
                let a = values[i].clone();
                let b = values[j].clone();
                self.host
                    .invoke_instance(&set, list, &[Value::Int(i as i32), b])?;
                self.host
                    .invoke_instance(&set, list, &[Value::Int(j as i32), a])?;
            }
            return Ok(Some(Value::Void));
        }
        values.reverse();
        self.host.replace_mutable_collection(list, values);
        Ok(Some(Value::Void))
    }

    /// `Arrays.sort(values, comparator)`: TimSort (`tim_sort.rs`), which makes
    /// the JDK's comparisons in the JDK's order. `null` is natural order.
    pub(crate) fn sort_values(
        &mut self,
        values: Vec<Value>,
        comparator: &Value,
    ) -> Result<Vec<Value>, NativeError> {
        let mut values = values;
        self.sort_in_place(&mut values, comparator)?;
        Ok(values)
    }

    /// TimSort `values` in place; a comparison that throws leaves them as
    /// the JDK's array is left.
    pub(crate) fn sort_in_place(
        &mut self,
        values: &mut [Value],
        comparator: &Value,
    ) -> Result<(), NativeError> {
        let comparator = comparator.clone();
        crate::runtime::tim_sort::sort(values, &mut |a, b| self.compare_with(&comparator, a, b))
    }

    /// `IntStream`/`LongStream` sources: `range`, `rangeClosed` and `of`.
    pub(crate) fn primitive_stream_source(
        &mut self,
        r: &MethodRef,
        args: &[Value],
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        let long = match r.owner.as_str() {
            "java/util/stream/IntStream" => false,
            "java/util/stream/LongStream" => true,
            _ => return Ok(None),
        };
        let values = match (r.name.as_str(), r.descriptor.as_str()) {
            (
                "range" | "rangeClosed",
                "(II)Ljava/util/stream/IntStream;" | "(JJ)Ljava/util/stream/LongStream;",
            ) => {
                let start = args.first().and_then(integral).unwrap_or_default();
                let end = args.get(1).and_then(integral).unwrap_or_default();
                // `rangeClosed(MAX, MAX)` holds MAX: the exclusive end one
                // past it does not fit a `long`, so count in 128 bits.
                let end = i128::from(end) + i128::from(r.name == "rangeClosed");
                let start = i128::from(start);
                let count = (end - start).max(0);
                if count > MAX_SPLITERATOR_ELEMENTS as i128 {
                    return Err(NativeError::Metadata(format!(
                        "{}.{} spans {count} elements; the bounded stream holds at most {MAX_SPLITERATOR_ELEMENTS}",
                        r.owner, r.name
                    )));
                }
                (start..end)
                    .map(|value| {
                        if long {
                            Value::Long(value as i64)
                        } else {
                            Value::Int(value as i32)
                        }
                    })
                    .collect()
            }
            ("of", "(I)Ljava/util/stream/IntStream;" | "(J)Ljava/util/stream/LongStream;") => {
                args.to_vec()
            }
            ("of", "([I)Ljava/util/stream/IntStream;" | "([J)Ljava/util/stream/LongStream;") => {
                match args.first() {
                    Some(array) => self.array(array)?.into_owned(),
                    None => return Ok(None),
                }
            }
            ("empty", _) => Vec::new(),
            _ => return Ok(None),
        };
        // `range`, `of` and `empty` are SIZED.
        let stream = self.new_stream(class, method, values);
        // `of(int...)` reads its array as it traverses, like `Arrays.stream`.
        if r.name == "of"
            && r.descriptor.starts_with("([")
            && let Some(array) = args.first()
        {
            self.mark_array_source(&stream, array, 0);
        }
        self.mark_sized(&stream);
        Ok(Some(stream))
    }

    /// The value-list terminals beyond the interpreter's core set, applied to
    /// the receiver stream's output `values` (the stages and per-element
    /// terminals are `stream_pipeline.rs`'s).
    pub(crate) fn more_stream_stages(
        &mut self,
        r: &MethodRef,
        stream: &Value,
        values: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let result = match (r.name.as_str(), r.descriptor.as_str()) {
            // The stream's elements through the host's iterator table, the
            // same iterator a `List.iterator()` over them answers.
            ("iterator", "()Ljava/util/Iterator;") => {
                let list = self.new_host_collection(
                    "java/util/ArrayList",
                    values.to_vec(),
                    (&r.owner, &r.name, &r.descriptor),
                )?;
                let iterator = self.host.invoke_instance(
                    &MethodRef {
                        owner: "java/util/List".into(),
                        name: "iterator".into(),
                        descriptor: "()Ljava/util/Iterator;".into(),
                    },
                    &list,
                    &[],
                )?;
                // The list's iterator is a host handle (`iterator/N`), not a `Ref` marker:
                // tag it by its key, so its `remove()` throws as `Stream.iterator()`'s does.
                let key = match &iterator {
                    Value::Host(handle) => Some(handle.key().to_owned()),
                    Value::Ref(Some(marker)) => Some(marker.clone()),
                    _ => None,
                };
                if let Some(key) = key {
                    self.host
                        .set_host_iterator_source(&key, "java/util/stream/Stream".into());
                    self.keep_iterator_copy(&key, stream);
                    if let Some(root) = self.identity_root_marker(stream) {
                        self.host
                            .set_host_iterator_origin(&key, crate::runtime::jar_object::stored_value(&root));
                    }
                }
                iterator
            }
            ("sum", "()I") => Value::Int(
                values
                    .iter()
                    .filter_map(integral)
                    .fold(0i32, |sum, value| sum.wrapping_add(value as i32)),
            ),
            ("sum", "()J") => Value::Long(
                values
                    .iter()
                    .filter_map(integral)
                    .fold(0i64, i64::wrapping_add),
            ),
            // `DoubleStream.sum()` adds with Kahan compensation
            // (`Collectors.sumWithCompensation`), so a naive loop differs
            // (`0.1` ten times is `1.0`). Only a sum whose every partial sum is
            // an integer a double holds exactly is the same either way: the
            // other sums are counted. The loop starts from `+0.0` as the JDK's
            // does (`-0.0` elements sum to `0.0`).
            ("sum", "()D") => match exact_integer_sum(values) {
                Some(sum) => Value::Float(sum),
                None => return self.host.unknown_operand_call(r).map(Some),
            },
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}

impl<H: crate::runtime::Host> crate::runtime::Runtime<'_, H> {
    /// A stream built from a source whose spliterator reports SIZED
    /// (`Stream.of`, an array, a collection, `IntStream.range`).
    pub(crate) fn mark_sized(&mut self, stream: &Value) {
        if let Some(marker) = expect_ref(stream) {
            self.stream_plan.sized.insert(marker.clone());
        }
    }

    /// Whether a stream's pipeline reports SIZED.
    pub(crate) fn stream_is_sized(&self, marker: &str) -> bool {
        self.stream_plan.sized.contains(marker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Ref(Some(value.into()))
    }

    #[test]
    fn natural_order_matches_the_jdk_compare_to() {
        assert_eq!(
            natural_compare(&Value::Boxed(Boxed::Integer(3)), &Value::Int(7)).unwrap(),
            -1
        );
        assert_eq!(
            natural_compare(&Value::Long(9), &Value::Long(2)).unwrap(),
            1
        );
        // "apple".compareTo("apricot") == 'p' - 'r'
        assert_eq!(
            natural_compare(&text("apple"), &text("apricot")).unwrap(),
            -2
        );
        // "ab".compareTo("abcd") == 2 - 4
        assert_eq!(natural_compare(&text("ab"), &text("abcd")).unwrap(), -2);
        assert_eq!(
            natural_compare(
                &Value::Boxed(Boxed::Boolean(false)),
                &Value::Boxed(Boxed::Boolean(true))
            )
            .unwrap(),
            -1
        );
        assert!(matches!(
            natural_compare(&Value::Ref(None), &Value::Int(1)),
            Err(NativeError::UncaughtException { class, .. })
                if class == "java/lang/NullPointerException"
        ));
    }

    #[test]
    fn comparators_are_callback_handles_with_the_jdks_identities() {
        let call = |name: &str| MethodRef {
            owner: "java/util/Comparator".into(),
            name: name.into(),
            descriptor: "()Ljava/util/Comparator;".into(),
        };
        let lambda = crate::runtime::callback_marker::lambda_from_text(
            "demo/A#x",
            1,
            "java/util/Comparator",
            "demo/A#cmp(II)I",
            "",
        );
        let reversed = comparator_instance(&call("reversed"), &lambda, &[])
            .unwrap()
            .unwrap();
        assert!(crate::runtime::callback_marker::callback_text(&reversed).is_some());
        assert_eq!(
            made_comparator(&reversed),
            Some(("reverse".into(), vec![lambda.clone()]))
        );
        // `c.reversed().reversed() == c`; the singletons are one object each.
        let back = comparator_instance(&call("reversed"), &reversed, &[])
            .unwrap()
            .unwrap();
        assert_eq!(back, lambda);
        let natural = comparator_static(&call("naturalOrder"), &[])
            .unwrap()
            .unwrap();
        let reverse = comparator_static(&call("reverseOrder"), &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            comparator_instance(&call("reversed"), &natural, &[])
                .unwrap()
                .unwrap(),
            reverse
        );
        assert_eq!(
            comparator_instance(&call("reversed"), &reverse, &[])
                .unwrap()
                .unwrap(),
            natural
        );
        // A `String` spelled like the old text form is no comparator.
        assert_eq!(made_comparator(&text("@cmp:natural")), None);
    }

    #[test]
    fn only_an_exact_integer_sum_is_answered() {
        let doubles = |values: &[f64]| values.iter().map(|v| Value::Float(*v)).collect::<Vec<_>>();
        assert_eq!(exact_integer_sum(&[]), Some(0.0));
        assert_eq!(exact_integer_sum(&doubles(&[1.0, 2.0, 3.0])), Some(6.0));
        // `-0.0` elements sum to `+0.0`, as the JDK's sum starts at `+0.0`.
        let negative_zero = exact_integer_sum(&doubles(&[-0.0, -0.0])).expect("exact");
        assert!(negative_zero == 0.0 && negative_zero.is_sign_positive());
        // A fraction (compensated in the JDK), an infinity, a NaN, a partial
        // sum past 2^53 and an element that is not a `double` are counted.
        assert_eq!(exact_integer_sum(&doubles(&[0.1, 0.2])), None);
        assert_eq!(exact_integer_sum(&doubles(&[f64::INFINITY])), None);
        assert_eq!(exact_integer_sum(&doubles(&[f64::NAN])), None);
        assert_eq!(
            exact_integer_sum(&doubles(&[9_007_199_254_740_992.0, 1.0])),
            None
        );
        assert_eq!(exact_integer_sum(&[Value::Int(1)]), None);
    }
}
