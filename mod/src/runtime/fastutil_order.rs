//! fastutil sets and maps that keep no insertion order.
//!
//! The host models every fastutil collection on an insertion-ordered one, which
//! is the order of the linked and array classes only. An open-hash, tree (RB,
//! AVL) or `Reference` open-hash collection of two or more entries iterates in
//! another order, so a call that shows its order is counted. The order is a
//! function of the collection's runtime class alone: nothing is stored.
//!
//! A walk is counted as an order read (`Host::count_order_read`): an ordinary
//! counted call for every verdict and report. The call still runs on real
//! values, so it is no neutral answer (`Host::neutral_answers`) and taints
//! nothing. What the walk hands out can be kept anywhere in the jar's state, so
//! every result of that host after it carries the count too: it is counted again
//! as each jar execution starts (`Host::carry_order_read`), and a result that
//! runs no jar code counts it as well (`block_use::unknown_calls_since`).
//!
//! A call whose answer is the one element the order picks has no real value to
//! run on: it is answered as any other counted call. [`picks_by_order`] names
//! the members; `findFirst`/`findAny` of a stream over such a collection are the
//! same pick (`stream_pipeline.rs`). `iterator().next()` is a loop's call and
//! stays with the walks.
//!
//! Every other call on such a collection, or given one, counts unless one
//! decision says it is free of the order ([`Runtime::free_of_order`]): the
//! member does not read the elements at all, or it only looks up, compares,
//! hashes or walks them for an answer no order changes, and nothing it runs on
//! the way is the jar's or rejects an element. Only the elements the member
//! reads are looked at ([`Reads`]).
//!
//! A stream reads the collection at its terminal, the host's copy at the call:
//! a change in between is counted (`stream_pipeline.rs`).

use std::ops::Range;

use crate::runtime::object_methods::CollectionKind;
use crate::runtime::{
    MAX_SUPERCLASS_WALK, MethodRef, NativeError, Runtime, Value, callback_marker, expect_ref,
    jar_object,
};

/// Whether `class` is a fastutil set or map that iterates in an order other than
/// insertion order.
pub(crate) fn unordered_class(class: &str) -> bool {
    matches!(
        crate::runtime::library_dispatch::fastutil_kind(class),
        Some("map" | "set")
    ) && !class.contains("Linked")
        && !class.ends_with("ArrayMap")
        && !class.ends_with("ArraySet")
}

/// Whether `class` is a sorted set or map.
fn sorted_class(class: &str) -> bool {
    class.ends_with("TreeSet") || class.ends_with("TreeMap")
}

/// Whether the member's answer is one element, key or entry that the iteration
/// order picks: `firstKey`, `lastInt`, `getFirst`, `pollFirstEntry`, ...
fn picks_by_order(name: &str) -> bool {
    let rest = ["get", "poll", "remove"]
        .iter()
        .find_map(|verb| name.strip_prefix(verb))
        .unwrap_or(name);
    let Some(rest) = ["First", "Last", "first", "last"]
        .iter()
        .find_map(|end| rest.strip_prefix(end))
    else {
        return false;
    };
    // fastutil's primitive forms, then the map's key or entry.
    let primitive = rest
        .strip_suffix("Key")
        .or_else(|| rest.strip_suffix("Entry"))
        .unwrap_or(rest);
    matches!(
        primitive,
        "" | "Boolean" | "Byte" | "Short" | "Char" | "Int" | "Long" | "Float" | "Double"
    )
}

/// What a call does with the elements of one of its unordered collections.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reading {
    /// No element code runs and no order shows.
    Nothing,
    /// One key is looked up or written.
    Key,
    /// Elements are compared, hashed or walked for an answer no order changes.
    Walk,
    /// The order shows, or a value it picks is handed out.
    Shows,
}

/// What the member `name` of an unordered collection does with it. A member not
/// named here shows the order.
fn receiver_reading(name: &str, values_view: bool) -> Reading {
    // fastutil's primitive forms: `getInt`, `removeBoolean`, `addObject`.
    let base = [
        "Object",
        "Reference",
        "Boolean",
        "Byte",
        "Short",
        "Char",
        "Int",
        "Long",
        "Float",
        "Double",
    ]
    .iter()
    .find_map(|suffix| name.strip_suffix(suffix))
    .unwrap_or(name);
    match base {
        "<init>" | "size" | "size64" | "isEmpty" | "clear" | "defaultReturnValue" | "trim"
        | "ensureCapacity" | "getClass" | "keySet" | "entrySet" | "values" => Reading::Nothing,
        // `values()` finds by walking.
        "contains" | "remove" if values_view => Reading::Walk,
        "get" | "getOrDefault" | "containsKey" | "contains" | "put" | "putIfAbsent" | "remove"
        | "replace" | "add" | "addTo" | "rem" => Reading::Key,
        "equals" | "hashCode" | "containsValue" | "containsAll" | "removeAll" | "retainAll"
        | "addAll" | "putAll" => Reading::Walk,
        _ if base.ends_with("EntrySet") => Reading::Nothing,
        _ if base.starts_with("compute") || base.starts_with("merge") => Reading::Key,
        _ => Reading::Shows,
    }
}

/// Which elements of a receiver a member reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Nothing,
    /// A map's keys, not its values. All of any other collection.
    Keys,
    All,
}

/// Which of its operands' elements a member reads.
struct Reads {
    receiver: Part,
    /// The arguments it reads; the others are stored or handed back unread.
    args: Range<usize>,
}

impl Reads {
    /// What a member not known to read less is taken to read.
    const ALL: Self = Self {
        receiver: Part::All,
        args: 0..usize::MAX,
    };
    /// A `java.util` list or deque storing an element.
    const STORE: Self = Self {
        receiver: Part::Nothing,
        args: 0..0,
    };
    /// A `java.util` map looking up or writing the key it is given first.
    const MAP_KEY: Self = Self {
        receiver: Part::Keys,
        args: 0..1,
    };

    fn args<'v>(&self, args: &'v [Value]) -> &'v [Value] {
        let end = self.args.end.min(args.len());
        &args[self.args.start.min(end)..end]
    }
}

/// What the member `name` of the `java.util` collection `class`, given `argc`
/// arguments, reads. A class or member not named here reads everything.
fn jdk_reads(class: &str, name: &str, argc: usize) -> Reads {
    match class {
        "java/util/ArrayList"
        | "java/util/LinkedList"
        | "java/util/ArrayDeque"
        | "java/util/Vector"
        | "java/util/Stack"
        | "java/util/concurrent/CopyOnWriteArrayList"
            if matches!(
                name,
                "add"
                    | "addFirst"
                    | "addLast"
                    | "offer"
                    | "offerFirst"
                    | "offerLast"
                    | "push"
                    | "set"
            ) =>
        {
            Reads::STORE
        }
        "java/util/HashMap"
        | "java/util/LinkedHashMap"
        | "java/util/TreeMap"
        | "java/util/Hashtable"
        | "java/util/WeakHashMap"
        | "java/util/concurrent/ConcurrentHashMap"
        | "java/util/concurrent/ConcurrentSkipListMap"
            if matches!(
                name,
                "put"
                    | "putIfAbsent"
                    | "putFirst"
                    | "putLast"
                    | "get"
                    | "getOrDefault"
                    | "containsKey"
                    | "computeIfAbsent"
                    | "computeIfPresent"
                    | "compute"
                    | "merge"
            ) || name == "remove" && argc == 1 =>
        {
            Reads::MAP_KEY
        }
        _ => Reads::ALL,
    }
}

/// What a keyed member ([`Reading::Key`]) of a fastutil set or map reads. A
/// `Reference` one finds its key by `==`. `replace(k, old, new)`,
/// `remove(k, v)` and a lookup in an entry set also compare the value they are
/// given, with that key's only.
fn keyed_reads(class: &str, name: &str, argc: usize, entry_set: bool) -> Reads {
    let by_identity = class
        .rsplit('/')
        .next()
        .is_some_and(|simple| simple.starts_with("Reference"));
    let compares_value = name == "replace" && argc == 3 || name == "remove" && argc == 2;
    Reads {
        receiver: if by_identity {
            Part::Nothing
        } else {
            Part::Keys
        },
        // An entry set's argument is an entry, so it holds the value.
        args: if entry_set {
            0..1
        } else {
            usize::from(by_identity)..1 + usize::from(compares_value)
        },
    }
}

/// Whether the values are of one class, so a walker that casts or compares
/// them rejects all of them or none.
fn one_kind(values: &[Value]) -> bool {
    let kind = |value: &Value| {
        (
            std::mem::discriminant(value),
            crate::runtime::jar_object::value_marker_class(value).map(str::to_owned),
        )
    };
    values
        .windows(2)
        .all(|pair| kind(&pair[0]) == kind(&pair[1]))
}

impl<H: crate::runtime::Host> Runtime<'_, H> {
    /// The fastutil class `value` is or extends.
    fn fastutil_class(&self, value: &Value) -> Option<String> {
        let mut class = jar_object::marker_class(expect_ref(value)?)?;
        for _ in 0..MAX_SUPERCLASS_WALK {
            if class.starts_with("it/unimi/dsi/fastutil/") {
                return Some(class.to_owned());
            }
            class = &self.class(class)?.super_name;
        }
        None
    }

    /// The `java.util` kind of the fastutil collection `value` is or extends.
    pub(crate) fn fastutil_collection_kind(&self, value: &Value) -> Option<&'static str> {
        self.fastutil_class(value)
            .and_then(|class| crate::runtime::library_dispatch::fastutil_kind(&class))
    }

    /// Whether `value` is a jar object that overrides anything, or whose hooks
    /// are not known.
    fn jar_hooked(&self, value: &Value) -> bool {
        self.interpreted_object_class(value).is_some()
            && self
                .concrete_subclass_hooks(value)
                .is_none_or(|(_, hooks)| hooks.iter().any(|hook| hook != "<init>"))
    }

    /// Whether `value` is the `kind` view of a map (`values`, `entrySet`).
    fn is_view(&self, value: &Value, kind: &str) -> bool {
        expect_ref(value)
            .and_then(|marker| self.host.view_copy_kind(&self.behind_unmodifiable(marker)))
            .is_some_and(|view| view == kind)
    }

    /// Which elements of its operands `r` reads, by the class of its receiver.
    fn operand_reads(&self, r: &MethodRef, receiver: Option<&Value>, argc: usize) -> Reads {
        let Some(receiver) = receiver else {
            return Reads::ALL;
        };
        let root = self.viewed_collection(receiver);
        if self.jar_hooked(receiver) || self.jar_hooked(&root) {
            return Reads::ALL;
        }
        let Some(class) = self.fastutil_class(&root) else {
            return self
                .host_collection_class(receiver)
                .map_or(Reads::ALL, |class| jdk_reads(&class, &r.name, argc));
        };
        let keyed = matches!(
            crate::runtime::library_dispatch::fastutil_kind(&class),
            Some("map" | "set")
        ) && receiver_reading(&r.name, self.is_view(receiver, "values"))
            == Reading::Key;
        if keyed {
            keyed_reads(&class, &r.name, argc, self.is_view(receiver, "entrySet"))
        } else {
            Reads::ALL
        }
    }

    /// The collection a view or wrapper reads, else `value`.
    fn viewed_collection(&self, value: &Value) -> Value {
        let inner = match expect_ref(value) {
            Some(marker) => jar_object::stored_value(&self.behind_unmodifiable(marker)),
            None => return value.clone(),
        };
        let (mut root, _) = self.root_map_of_view(inner);
        if let Some(source) =
            expect_ref(&root).and_then(|marker| self.host.view_copy_source(marker))
        {
            root = self.root_map_of_view(jar_object::stored_value(&source)).0;
        }
        root
    }

    /// The unordered fastutil collection `value` is, or is a view or wrapper
    /// of, with the number of values the host keeps for each of its entries.
    /// Only classes are looked at, not the contents.
    fn unordered_fastutil(&self, value: &Value) -> Option<(Value, usize)> {
        if !matches!(value, Value::Host(_)) {
            return None;
        }
        let root = self.viewed_collection(value);
        let class = self
            .fastutil_class(&root)
            .filter(|class| unordered_class(class))?;
        // A map's entries are its keys and values.
        let width = match crate::runtime::library_dispatch::fastutil_kind(&class) {
            Some("map") => 2,
            _ => 1,
        };
        Some((root, width))
    }

    /// Whether a collection of [`Self::unordered_fastutil`] holds two or more
    /// entries, so that it has an order. Its length is read, not its elements.
    fn has_an_order(&self, (root, width): &(Value, usize)) -> bool {
        self.host
            .collection_len(root)
            .is_some_and(|len| len >= 2 * width)
    }

    /// Whether a stream made over `collection` may read other elements at its
    /// terminal than the host copied now: any unordered fastutil collection,
    /// but an empty tree set, whose stream binds an iterator that has none.
    pub(crate) fn fastutil_stream_can_change(&self, collection: &Value) -> bool {
        self.unordered_fastutil(collection)
            .is_some_and(|(root, _)| {
                !(self.host.collection_len(&root) == Some(0)
                    && self
                        .fastutil_class(&root)
                        .is_some_and(|class| class.ends_with("TreeSet")))
            })
    }

    /// Whether `walker` finds by comparing, and the comparator it holds.
    fn walker_order(&self, walker: &Value) -> (bool, Option<Value>) {
        let Some(marker) = expect_ref(walker) else {
            return (false, None);
        };
        let keys = self
            .sorted_view(marker)
            .filter(|(_, kind)| kind == "keySet");
        let (sorted, inner) = match keys {
            Some((map, _)) => (true, map),
            None => {
                let inner = jar_object::stored_value(&self.behind_unmodifiable(marker));
                let sorted = self.finds_by_order(walker)
                    || self
                        .fastutil_class(&inner)
                        .is_some_and(|class| sorted_class(&class));
                (sorted, inner)
            }
        };
        let comparator =
            expect_ref(&inner).and_then(|inner| self.host.collection_comparator(inner));
        (sorted, comparator)
    }

    /// What the call `r` does with an unordered collection it is given. A call
    /// not named here shows the order.
    fn argument_reading(&self, r: &MethodRef, receiver: Option<&Value>) -> Reading {
        match r.name.as_str() {
            // Stored, handed back or wrapped.
            "requireNonNull"
            | "requireNonNullElse"
            | "isNull"
            | "nonNull"
            | "orElse"
            | "ofNullable"
            | "identityHashCode"
            | "setValue"
            | "unmodifiableCollection"
            | "unmodifiableMap"
            | "unmodifiableSet"
            | "synchronizedCollection"
            | "synchronizedMap"
            | "synchronizedSet" => Reading::Nothing,
            "<init>"
                if matches!(
                    r.owner.as_str(),
                    "java/util/AbstractMap$SimpleEntry"
                        | "java/util/AbstractMap$SimpleImmutableEntry"
                        | "java/util/concurrent/atomic/AtomicReference"
                        | "java/lang/ref/WeakReference"
                        | "java/lang/ref/SoftReference"
                ) =>
            {
                Reading::Nothing
            }
            // A fill of an unordered collection: its own reads are counted.
            "<init>" if unordered_class(&r.owner) => Reading::Walk,
            "putAll" | "addAll"
                if receiver
                    .and_then(|value| self.fastutil_class(value))
                    .is_some_and(|class| unordered_class(&class)) =>
            {
                Reading::Walk
            }
            // Stored, or found by `equals` and `hashCode`.
            "add" | "addFirst" | "addLast" | "offer" | "offerFirst" | "offerLast" | "push"
            | "set" | "put" | "putFirst" | "putLast" | "putIfAbsent" | "computeIfAbsent"
            | "computeIfPresent" | "compute" | "merge" | "get" | "getOrDefault" | "contains"
            | "containsKey" | "containsValue" | "containsAll" | "remove" | "removeAll"
            | "retainAll" | "equals" | "hashCode" | "of" | "entry" | "replace" | "indexOf"
            | "lastIndexOf" | "accept" | "apply" | "test" => Reading::Walk,
            _ => Reading::Shows,
        }
    }

    /// The one decision whether `r` answers the same, and runs nothing that
    /// could tell, in whatever order its unordered collections are walked.
    fn free_of_order(
        &self,
        reading: Reading,
        reads: &Reads,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        match reading {
            Reading::Nothing => true,
            Reading::Key => self.quiet_lookup(reads, receiver, args),
            Reading::Walk => self.quiet_walk(reads, r, receiver, args),
            Reading::Shows => false,
        }
    }

    /// Whether looking a key up or writing it runs only silent code: the
    /// `equals` and `hashCode` of what it reads, and a sorted collection's
    /// comparisons.
    fn quiet_lookup(&self, reads: &Reads, receiver: Option<&Value>, args: &[Value]) -> bool {
        reads.args(args).iter().all(|arg| self.silent_key(arg, 0))
            && receiver.is_none_or(|receiver| {
                let (sorted, comparator) = self.walker_order(receiver);
                !(sorted || comparator.is_some())
                    || args
                        .first()
                        .is_none_or(|key| self.comparison_only_answers(comparator.as_ref(), key))
            })
    }

    /// Whether a comparison, a hash or a walk over the operands of `r` answers
    /// the same in every order and runs nothing a jar can see: every element
    /// and key it reads is silent and not `null`, no operand is a jar class
    /// that overrides anything, and a sorted one compares them all silently.
    fn quiet_walk(
        &self,
        reads: &Reads,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        let name = r.name.as_str();
        let operands: Vec<&Value> = receiver.into_iter().chain(args).collect();
        // `equals` of two sizes walks nothing.
        if name == "equals"
            && let [a, b] = operands[..]
            && let (Some(a), Some(b)) = (self.host.collection_len(a), self.host.collection_len(b))
            && a != b
        {
            return true;
        }
        // The members that read another operand as a collection.
        let bulk = matches!(
            name,
            "containsAll" | "removeAll" | "retainAll" | "equals" | "addAll" | "putAll" | "<init>"
        );
        let removes = matches!(name, "removeAll" | "retainAll")
            && receiver.is_some_and(|value| self.unordered_fastutil(value).is_some());
        let sorted_fill = name == "<init>" && sorted_class(&r.owner);
        let (mut elements, mut keys, mut orders) = (Vec::new(), Vec::new(), Vec::new());
        let mut casts = false;
        let read_receiver = receiver
            .filter(|_| reads.receiver != Part::Nothing)
            .map(|value| (value, reads.receiver, true));
        let read_args = reads
            .args(args)
            .iter()
            .map(|value| (value, Part::All, false));
        for (operand, part, own) in read_receiver.into_iter().chain(read_args) {
            let kind = self.host_collection_kind(operand);
            // The host names no kind for a fastutil collection of its own.
            let fastutil = self.fastutil_collection_kind(operand);
            let collection = kind.is_some()
                || fastutil.is_some()
                || self.unordered_fastutil(operand).is_some()
                || ((bulk || own) && self.interpreted_object_class(operand).is_some());
            if !collection {
                if !self.silent_key(operand, 0) {
                    return false;
                }
                // A sorted fill's other argument is its comparator.
                if sorted_fill && !own {
                    orders.push(Some(operand.clone()));
                }
                continue;
            }
            let root = self.viewed_collection(operand);
            if self.jar_hooked(operand) || self.jar_hooked(&root) {
                return false;
            }
            let (sorted, comparator) = self.walker_order(operand);
            // fastutil finds what it removes by walking the receiver; the host
            // does not ask a comparator there.
            if removes && !own && comparator.is_some() {
                return false;
            }
            if sorted || comparator.is_some() {
                orders.push(comparator);
            }
            // A primitive collection casts what it is asked for.
            casts |= self
                .fastutil_class(&root)
                .is_some_and(|class| !class.starts_with("it/unimi/dsi/fastutil/objects/"));
            // What a constructor fills holds nothing yet, and the host does not
            // hold it as a collection until the constructor runs.
            if own && name == "<init>" {
                continue;
            }
            let Ok(held) = self.collection_elements(operand) else {
                return false;
            };
            let step = if kind == Some(CollectionKind::Map) || fastutil == Some("map") {
                2
            } else {
                1
            };
            let held_keys = held.iter().step_by(step).cloned();
            keys.extend(held_keys.clone());
            if part == Part::Keys {
                elements.extend(held_keys);
            } else {
                elements.extend(held);
            }
        }
        elements
            .iter()
            .all(|element| *element != Value::Ref(None) && self.silent_key(element, 0))
            && (orders.is_empty() && !casts || one_kind(&keys))
            && orders.iter().all(|comparator| {
                keys.iter()
                    .all(|key| self.comparison_only_answers(comparator.as_ref(), key))
            })
    }

    /// Count `a.equals(b)` where it walks an unordered fastutil collection and
    /// no call of the jar's names the two: `Objects.equals`, the values of two
    /// maps, the elements of two lists.
    pub(crate) fn count_fastutil_equals(
        &mut self,
        a: &Value,
        b: &Value,
    ) -> Result<(), NativeError> {
        if a == b || !(self.fastutil_order_unknown(a) || self.fastutil_order_unknown(b)) {
            return Ok(());
        }
        let r = MethodRef {
            owner: "java/util/Set".into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        if !self.quiet_walk(&Reads::ALL, &r, Some(a), std::slice::from_ref(b)) {
            self.host.count_order_read(&r)?;
        }
        Ok(())
    }

    /// Count the hash of an unordered fastutil collection, however it is
    /// reached, when its elements' `hashCode` can tell the order.
    #[inline(never)]
    pub(crate) fn count_fastutil_hash(&mut self, value: &Value) -> Result<(), NativeError> {
        if !self.fastutil_order_unknown(value) {
            return Ok(());
        }
        let r = MethodRef {
            owner: "java/lang/Object".into(),
            name: "hashCode".into(),
            descriptor: "()I".into(),
        };
        if !self.quiet_walk(&Reads::ALL, &r, Some(value), &[]) {
            self.host.count_order_read(&r)?;
        }
        Ok(())
    }

    /// [`Self::unordered_fastutil`] of two or more entries.
    pub(crate) fn fastutil_order_unknown(&self, value: &Value) -> bool {
        self.unordered_fastutil(value)
            .is_some_and(|collection| self.has_an_order(&collection))
    }

    /// Whether the call runs a jar's own method, whose calls are looked at.
    fn runs_jar_method(&self, r: &MethodRef, receiver: Option<&Value>) -> bool {
        self.jar_method_owner(&r.owner, &r.name, &r.descriptor)
            .is_some_and(|owner| !owner.starts_with("it/unimi/"))
            // A jar object behind `ToIntFunction`, `Comparator`, ...
            || (crate::runtime::is_jdk_functional_method(r)
                && receiver.is_some_and(|value| {
                    matches!(
                        self.jvm_selected_jar_body(r, 0xb9, Some(value)),
                        Ok(Some(_))
                    )
                }))
    }

    /// `iterator()` of an unordered fastutil collection that has no order yet:
    /// fastutil's iterator reads it live, so the host's keeps what it copied
    /// and a later write is counted. One that has an order is counted here.
    pub(crate) fn invoke_fastutil_live_iterator(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
    ) -> Result<Option<Value>, NativeError> {
        let Some(receiver) = receiver.filter(|receiver| {
            r.name == "iterator"
                && r.descriptor.starts_with("()")
                && self.fastutil_stream_can_change(receiver)
                && !self.fastutil_order_unknown(receiver)
        }) else {
            return Ok(None);
        };
        let iterator = self.host.invoke_instance(
            &MethodRef {
                owner: "java/util/Set".into(),
                name: "iterator".into(),
                descriptor: "()Ljava/util/Iterator;".into(),
            },
            receiver,
            &[],
        )?;
        if let Some(key) = crate::runtime::host_iterator::marker(&iterator) {
            let collection = self.viewed_collection(receiver);
            self.keep_live_copy(key, &collection);
        }
        Ok(Some(iterator))
    }

    /// The calls counted for an order their operands show: a fastutil
    /// collection's, unless an anchor already replaced the call, then an
    /// identity set's (`count_identity_set_operand`). Out of line, so the
    /// recursive call instruction holds one step for both.
    #[inline(never)]
    pub(crate) fn count_order_operands(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        replaced: bool,
    ) -> Result<Option<Value>, NativeError> {
        if !replaced && let Some(value) = self.count_fastutil_order(r, receiver, args)? {
            return Ok(Some(value));
        }
        self.count_identity_set_operand(r, receiver, args)
    }

    /// Count `r` where it shows the order of an unordered fastutil collection:
    /// a member of one, or a library call given one. A member that answers the
    /// element the order picks ([`picks_by_order`]) is not run: its counted answer
    /// is returned.
    #[inline(never)]
    pub(crate) fn count_fastutil_order(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        // The values before the names: most calls are given no such collection.
        let own = receiver.and_then(|value| self.unordered_fastutil(value));
        let given: Vec<(usize, (Value, usize))> = args
            .iter()
            .enumerate()
            .filter_map(|(at, value)| Some((at, self.unordered_fastutil(value)?)))
            .collect();
        if own.is_none() && given.is_empty() {
            return Ok(None);
        }
        let own = own.filter(|own| self.has_an_order(own));
        if own.is_some() && picks_by_order(&r.name) && !self.runs_jar_method(r, receiver) {
            return self.counted_unknown(r).map(Some);
        }
        let reads = self.operand_reads(r, receiver, args.len());
        let mut reading = match (&own, receiver) {
            (Some(_), Some(receiver)) => {
                receiver_reading(&r.name, self.is_view(receiver, "values"))
            }
            _ => Reading::Nothing,
        };
        // A lambda or method reference only hands its arguments on: the
        // target's call is looked at when it runs (`invoke_callback_body`).
        if given
            .iter()
            .any(|(at, given)| reads.args.contains(at) && self.has_an_order(given))
            && receiver.and_then(callback_marker::callback_text).is_none()
        {
            reading = reading.max(self.argument_reading(r, receiver));
        }
        if !self.free_of_order(reading, &reads, r, receiver, args)
            && !self.runs_jar_method(r, receiver)
        {
            self.host.count_order_read(r)?;
        }
        Ok(None)
    }
}
