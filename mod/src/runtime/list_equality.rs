//! A host list's equality members with jar elements, run as the JDK class's
//! own body runs them.
//!
//! The host finds a list element by its marker, which is Java's answer only
//! while the element keeps `Object.equals`. With a record or any jar class
//! that has its own `equals`, `contains`/`indexOf`/`remove(Object)` missed the
//! equal element, `removeAll`/`retainAll` removed nothing, and `equals`
//! between two lists of records answered `false`, all uncounted.
//!
//! Each member below now runs the jar's `equals`/`hashCode` exactly as many
//! times and in the order the receiver's JDK 25 class does, because a jar
//! body may count, log or throw. The classes differ in small ways that are
//! observable through such a body:
//!
//! | class | `indexOf` | `equals` | `null` argument |
//! |---|---|---|---|
//! | `ArrayList` | `o.equals(e)` | `Objects.equals(e, o2)`, sizes first against another `ArrayList` | allowed |
//! | `LinkedList`, `Vector`, `Arrays.asList`, `AbstractList` | `o.equals(e)` | `e.equals(o2)`, no `==` shortcut | allowed |
//! | `CopyOnWriteArrayList` | `o.equals(e)` | `Objects.equals(e, o2)` | allowed |
//! | `List.of` with 1–2 elements (`List12`) | `o.equals(e)` | `Objects.equals(e, o2)` | `NullPointerException` |
//! | `List.of` otherwise (`ListN`) | `Objects.equals(o, e)` | `Objects.equals(e, o2)` | `NullPointerException` |
//!
//! `containsAll(c)` asks `this.contains(e)` for each element of `c` in `c`'s
//! order; `removeAll(c)`/`retainAll(c)` ask `c.contains(e)` for each element of
//! this list in order, so the argument's own rules apply there. `hashCode` is
//! `31 * h + hash(e)` from `1`, and is counted when an element's hash is an
//! identity hash.
//!
//! A member is answered here only when a jar `equals` is involved (or for
//! `hashCode`, which the host never modelled); every other call keeps the
//! host's answer, which is already Java's for strings and boxes.

use super::*;
use object_methods::{CollectionKind, Equality, identical};

/// How deep [`Runtime::silent_equality`] reads nested collections.
const MAX_SILENT_DEPTH: usize = 16;

/// How one JDK list class runs its equality members (the table above).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ListRules {
    /// `indexOf` compares with `Objects.equals(o, e)` (an identical element
    /// matches without a call) rather than `o.equals(e)`.
    index_shortcut: bool,
    /// `equals` compares with `Objects.equals(e, o2)` rather than
    /// `e.equals(o2)`.
    equals_shortcut: bool,
    /// `equals` against another `ArrayList` compares the sizes first.
    array_list: bool,
    /// `indexOf(null)` throws `NullPointerException`.
    null_hostile: bool,
    /// A reversed view, whose `contains` is its list's own: it searches from
    /// the view's end. Its `indexOf`/`lastIndexOf` are the list's
    /// `lastIndexOf`/`indexOf`, which already search in the view's order.
    reversed: bool,
}

const ARRAY_LIST: ListRules = ListRules {
    index_shortcut: false,
    equals_shortcut: true,
    array_list: true,
    null_hostile: false,
    reversed: false,
};
const ABSTRACT_LIST: ListRules = ListRules {
    index_shortcut: false,
    equals_shortcut: false,
    array_list: false,
    null_hostile: false,
    reversed: false,
};
const COPY_ON_WRITE: ListRules = ListRules {
    index_shortcut: false,
    equals_shortcut: true,
    array_list: false,
    null_hostile: false,
    reversed: false,
};
const LIST_12: ListRules = ListRules {
    index_shortcut: false,
    equals_shortcut: true,
    array_list: false,
    null_hostile: true,
    reversed: false,
};
const LIST_N: ListRules = ListRules {
    index_shortcut: true,
    equals_shortcut: true,
    array_list: false,
    null_hostile: true,
    reversed: false,
};

/// A host list: its rules, and the list it delegates to when it is an
/// unmodifiable view (`Collections.unmodifiableList`).
struct HostList {
    rules: ListRules,
    view: bool,
    /// An unmodifiable list that owns its elements (`List.of`,
    /// `Collections.emptyList`, `singletonList`): the host refuses its
    /// mutators.
    unmodifiable: bool,
}

fn null_pointer() -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: None,
        frame: None,
    }
}

fn concurrent_modification() -> NativeError {
    NativeError::UncaughtException {
        class: "java/util/ConcurrentModificationException".into(),
        message: None,
        frame: None,
    }
}

impl<H: Host> Runtime<'_, H> {
    /// The rules of the JDK list class `value` is, or `None` for a value that
    /// is not a host list (or a list class this module does not know).
    fn host_list(&self, value: &Value) -> Option<HostList> {
        if self.host_collection_kind(value) != Some(CollectionKind::List) {
            return None;
        }
        let marker = expect_ref(value)?;
        // `equals` and `hashCode` are `AbstractList`'s over the view; the
        // searches are its list's (`sequenced.rs`).
        if let Some(base) = self.host.reversed_view_source(marker) {
            let (base, _) = self.root_map_of_view(crate::runtime::jar_object::stored_value(&base));
            let base = self.host_list(&base)?;
            return Some(HostList {
                rules: ListRules {
                    index_shortcut: base.rules.index_shortcut,
                    null_hostile: base.rules.null_hostile,
                    reversed: !base.rules.reversed,
                    ..ABSTRACT_LIST
                },
                view: false,
                unmodifiable: base.unmodifiable,
            });
        }
        let class = self.host_collection_class(value)?;
        let rules = match class.as_str() {
            "java/util/ArrayList" => {
                // Linked sub-lists store as `ArrayList` while inheriting their
                // root's equality rules (`CopyOnWriteArrayList$COWSubList` uses
                // `Objects.equals` without `ArrayList`'s size shortcut; `Vector`,
                // `Stack`, and `LinkedList` sub-lists use `AbstractList.equals`).
                let root = self.mod_count_root(marker);
                if root != *marker {
                    match self
                        .host_collection_class(&crate::runtime::jar_object::stored_value(&root))
                        .as_deref()
                    {
                        Some("java/util/concurrent/CopyOnWriteArrayList") => COPY_ON_WRITE,
                        Some("java/util/Vector" | "java/util/Stack" | "java/util/LinkedList") => {
                            ABSTRACT_LIST
                        }
                        _ => ARRAY_LIST,
                    }
                } else {
                    ARRAY_LIST
                }
            }
            // `Arrays.asList`'s fixed-size view (`array_views.rs`).
            "java/util/LinkedList"
            | "java/util/Vector"
            | "java/util/Stack"
            | "java/util/AbstractList$SubList"
            | "java/util/AbstractList$RandomAccessSubList"
            | "java/util/ReverseOrderListView$Rand"
            | "java/util/ReverseOrderListView$SubList"
            | "java/util/ArrayList$SubList"
            | crate::runtime::array_views::CLASS => ABSTRACT_LIST,
            "java/util/concurrent/CopyOnWriteArrayList" => COPY_ON_WRITE,
            // The unmodifiable lists that own their elements, each the class
            // Java makes (`java_immutable.rs`). Only `List.of`/`List.copyOf`
            // build the JDK's null-hostile `List12`/`ListN`;
            // `Collections.emptyList`/`singletonList`, Guava's
            // `ImmutableList` and `Stream.toList()`'s nulls-allowed `ListN`
            // look `null` up like `AbstractList`:
            // `Collections.emptyList().contains(null)` is `false` on JDK 25.
            "java/util/ImmutableCollections$ListN"
            | "java/util/ImmutableCollections$List12"
            | "java/util/ImmutableCollections$SubList"
            | "java/util/Collections$EmptyList"
            | "java/util/Collections$SingletonList"
            | "java/util/Collections$CopiesList"
            | "com/google/common/collect/RegularImmutableList"
            | "com/google/common/collect/SingletonImmutableList"
            | "com/google/common/collect/ImmutableList$SubList" => {
                // `ListN` and its sub-lists allow `null` when
                // `Stream.toList()` made them.
                let rules = if matches!(
                    class.as_str(),
                    "java/util/ImmutableCollections$ListN"
                        | "java/util/ImmutableCollections$SubList"
                ) {
                    ListRules {
                        null_hostile: self.host.is_jdk_list_of(marker),
                        ..LIST_N
                    }
                } else if !self.host.is_jdk_list_of(marker) {
                    ABSTRACT_LIST
                } else if class == "java/util/ImmutableCollections$List12" {
                    LIST_12
                } else {
                    LIST_N
                };
                return Some(HostList {
                    rules,
                    view: false,
                    unmodifiable: true,
                });
            }
            "java/util/Collections$UnmodifiableRandomAccessList"
            | "java/util/Collections$UnmodifiableList" => {
                return Some(HostList {
                    rules: ABSTRACT_LIST,
                    view: true,
                    unmodifiable: false,
                });
            }
            _ => return None,
        };
        Some(HostList {
            rules,
            view: false,
            unmodifiable: false,
        })
    }

    /// The list an unmodifiable view reads.
    fn view_source(&self, value: &Value) -> Option<Value> {
        let marker = expect_ref(value)?;
        // The host keeps the view's source beside it; reading the elements
        // already goes through it, so only the rules need the source.
        let source = self.host.unmodifiable_view_source(marker)?;
        Some(crate::runtime::jar_object::stored_value(&source))
    }

    /// Whether a list's hash loop checks the collection's structural counter
    /// before each `next()` or after the complete range. The root of a
    /// sub-list supplies the counter, since the JDK iterator and
    /// `ArrayList.hashCodeRange` both observe the backing list's `modCount`.
    fn list_hash_mod_count(&self, value: &Value) -> bool {
        let Some(marker) = expect_ref(value) else {
            return false;
        };
        let root = self.mod_count_root(marker);
        self.has_mod_count(&crate::runtime::jar_object::stored_value(&root))
    }

    /// The host list's `hashCode` body, including the JDK 25 checks that can
    /// observe a structural mutation made by an element's own `hashCode`.
    /// `None` means the outer operation must be counted because an element or
    /// a modification check is unknown.
    fn list_hash_code(&mut self, receiver: &Value) -> Result<Option<i32>, NativeError> {
        // `ArrayList.SubList` synchronises its copied range before running its
        // root's `hashCodeRange`; this also preserves the existing stale-view
        // handling in `mod_count.rs`.
        if !self.sync_sub_list_hash(receiver)? {
            return Ok(None);
        }

        let class = self.host_collection_class(receiver).unwrap_or_default();
        let marker = expect_ref(receiver).cloned().unwrap_or_default();
        let root = self.mod_count_root(&marker);
        let root_class = self
            .host_collection_class(&crate::runtime::jar_object::stored_value(&root))
            .unwrap_or_default();
        let is_sub_list = root != marker;
        let array_range = root_class == "java/util/ArrayList"
            || matches!(
                class.as_str(),
                "java/util/ArrayList" | "java/util/ArrayList$SubList"
            ) && !is_sub_list;
        let iterator = matches!(
            root_class.as_str(),
            "java/util/LinkedList" | "java/util/Vector" | "java/util/Stack"
        ) || matches!(
            class.as_str(),
            "java/util/AbstractList$SubList"
                | "java/util/AbstractList$RandomAccessSubList"
                | "java/util/Arrays$ArrayList"
        ) && !is_sub_list;
        let checks = self.list_hash_mod_count(receiver);
        let expected = checks.then(|| self.capture_mod_count(receiver));

        // `Collections.CopiesList.hashCode` hashes its one stored element
        // once, then evaluates the repeated affine transform. This is also
        // the representation used for large `nCopies` rows.
        if let Some((count, value)) = self.host.repeated_collection(receiver) {
            let Some(element_hash) = self.java_hash(&value)? else {
                return Ok(None);
            };
            return Ok(Some(repeated_hash(count, element_hash)));
        }

        let elements = self.collection_elements(receiver)?;
        if class == "java/util/Collections$CopiesList" {
            let Some(value) = elements.first() else {
                return Ok(Some(1));
            };
            let Some(element_hash) = self.java_hash(value)? else {
                return Ok(None);
            };
            return Ok(Some(repeated_hash(elements.len(), element_hash)));
        }
        let mut hash = 1_i32;
        for (index, element) in elements.iter().enumerate() {
            if iterator && let Some(expected) = expected {
                match self.capture_mod_count(receiver).verdict(expected) {
                    mod_count::ModVerdict::Same => {}
                    mod_count::ModVerdict::Changed => return Err(concurrent_modification()),
                    mod_count::ModVerdict::Unknown => return Ok(None),
                }
            }
            let Some(element_hash) = self.java_hash(element)? else {
                return Ok(None);
            };
            hash = hash.wrapping_mul(31).wrapping_add(element_hash);

            // `hasNext()` is not itself fail-fast, but it decides whether the
            // iterator will call `next()` again. A structural mutation that
            // grows the live root after the original last element therefore
            // causes one more `next()` and its check. LinkedList uses `<` in
            // `hasNext`; AbstractList and Vector use `!=`.
            if iterator {
                let current_size = self.collection_elements(receiver)?.len();
                let processed = index + 1;
                let has_next = if class == "java/util/LinkedList" {
                    processed < current_size
                } else {
                    processed != current_size
                };
                if has_next && let Some(expected) = expected {
                    match self.capture_mod_count(receiver).verdict(expected) {
                        mod_count::ModVerdict::Same => {}
                        mod_count::ModVerdict::Changed => return Err(concurrent_modification()),
                        mod_count::ModVerdict::Unknown => return Ok(None),
                    }
                }
            }
        }
        if array_range && let Some(expected) = expected {
            match self.capture_mod_count(receiver).verdict(expected) {
                mod_count::ModVerdict::Same => {}
                mod_count::ModVerdict::Changed => return Err(concurrent_modification()),
                mod_count::ModVerdict::Unknown => return Ok(None),
            }
        }
        Ok(Some(hash))
    }

    /// Whether the host's marker comparison can differ from Java for
    /// `value`: it runs a jar `equals` body, it is `null`, which `List.of`
    /// refuses to look up, or it is a host handle, whose `equals` is its
    /// kind's row: equal handles may have different keys (two copies of one
    /// `Field`, `host_ref.rs`), so their text never answers "not equal".
    pub(crate) fn jar_equals(&self, value: &Value) -> bool {
        matches!(value, Value::Ref(None) | Value::Host(_)) || self.runs_jar_equals(value)
    }

    /// Whether `value.equals` runs a jar body: a jar object with its own
    /// `equals`, or a host handle holding one (`Optional.of(record)`, whose
    /// kind's `equals` asks the held value's, `host_ref.rs`).
    fn runs_jar_equals(&self, value: &Value) -> bool {
        match value {
            Value::Host(handle) => handle
                .values()
                .is_some_and(|held| held.iter().any(|held| self.runs_jar_equals(held))),
            value => matches!(
                self.equality_of(value),
                Equality::Jar {
                    equals: Some(_),
                    ..
                }
            ),
        }
    }

    /// Whether the host's marker comparison is `value.equals`: a string, a
    /// box, a number, or an object that keeps `Object.equals`. Any other value
    /// (a list, a set, a `UUID`, a map entry, a record) may equal another
    /// with a marker of its own.
    pub(crate) fn marker_exact(&self, value: &Value) -> bool {
        matches!(
            self.equality_of(value),
            Equality::Platform | Equality::Identity | Equality::Jar { equals: None, .. }
        )
    }

    /// Whether comparing `value` runs nothing a jar can see, so a hash
    /// lookup and a scan of every element answer alike.
    fn silent_equality(&self, value: &Value, depth: usize) -> bool {
        if depth >= MAX_SILENT_DEPTH {
            return false;
        }
        if self.host_collection_kind(value).is_some() {
            return self.collection_elements(value).is_ok_and(|elements| {
                elements
                    .iter()
                    .all(|element| self.silent_equality(element, depth + 1))
            });
        }
        !self.runs_jar_equals(value) || self.pure_equality(value)
    }

    /// Whether `value` is a map or set that orders by `compareTo` or a
    /// comparator (a view's map is the one it reads).
    pub(crate) fn sorted_lookup(&self, value: &Value) -> bool {
        let mut root = self.root_map_of_view(value.clone()).0;
        if let Some(source) = expect_ref(&root).and_then(|view| self.host.view_copy_source(view)) {
            root = self
                .root_map_of_view(crate::runtime::jar_object::stored_value(&source))
                .0;
        }
        matches!(
            self.host_collection_class(&root).as_deref(),
            Some(
                "java/util/TreeSet"
                    | "java/util/TreeMap"
                    | "java/util/concurrent/ConcurrentSkipListSet"
                    | "java/util/concurrent/ConcurrentSkipListMap"
            )
        )
    }

    /// A host map's rows as sorted markers, when marker comparison of its
    /// keys and values is `equals` (no identity or sorted map).
    pub(crate) fn exact_map_rows(&self, map: &Value) -> Option<Vec<(String, String)>> {
        if self.host_collection_kind(map) != Some(CollectionKind::Map) || self.sorted_lookup(map) {
            return None;
        }
        let root = self.root_map_of_view(map.clone()).0;
        if self
            .host_collection_class(&root)
            .is_some_and(|class| class == "java/util/IdentityHashMap")
        {
            return None;
        }
        let entries = self.collection_elements(map).ok()?;
        if !entries
            .iter()
            .all(|value| *value == Value::Ref(None) || self.marker_exact(value))
        {
            return None;
        }
        let mut rows = entries
            .as_chunks::<2>()
            .0
            .iter()
            .map(|row| (crate::runtime::value_marker(&row[0]), crate::runtime::value_marker(&row[1])))
            .collect::<Vec<_>>();
        rows.sort();
        Some(rows)
    }

    /// `needle.equals(element)` as a search runs it.
    fn needle_equals(&mut self, needle: &Value, element: &Value) -> Result<bool, NativeError> {
        if self.runs_jar_equals(needle) {
            self.java_equals(needle, element)
        } else {
            self.objects_equals(needle, element)
        }
    }

    /// `contains`, `indexOf`, `lastIndexOf` and `containsAll` on a host
    /// collection no model above answers (a map's views, `nCopies`, the
    /// immutable collections without a table): the host compares by marker,
    /// so a needle that is not [`Self::marker_exact`] is compared with its
    /// `equals` here, or counted where the order or the calls Java makes are
    /// not known.
    pub(crate) fn invoke_content_search(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let (true, true, Some(receiver), [needle]) = (
            matches!(opcode, 0xb6 | 0xb9),
            r.owner.starts_with("java/util/"),
            receiver,
            args,
        ) else {
            return Ok(None);
        };
        let all = match (r.name.as_str(), r.descriptor.as_str()) {
            ("containsAll", "(Ljava/util/Collection;)Z") => true,
            ("contains", "(Ljava/lang/Object;)Z")
            | ("indexOf" | "lastIndexOf", "(Ljava/lang/Object;)I") => false,
            _ => return Ok(None),
        };
        let looked_up = self.root_map_of_view(receiver.clone()).0;
        let source = expect_ref(&looked_up).and_then(|view| self.host.view_copy_source(view));
        let view = source
            .as_ref()
            .and(expect_ref(&looked_up))
            .and_then(|view| self.host.view_copy_kind(view));
        // A sorted map's `keySet().contains` is the map's `containsKey`: its
        // order (and its `NullPointerException`) decides, not `equals`.
        let sorted_keys = view.as_deref() == Some("keySet") && self.sorted_lookup(receiver);
        if let Some(source) = &source
            && sorted_keys
            && r.name == "contains"
        {
            return self
                .call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Map",
                    "containsKey",
                    "(Ljava/lang/Object;)Z",
                    &crate::runtime::jar_object::stored_value(source),
                    args,
                )
                .map(Some);
        }
        // An argument that needs no `equals` leaves the host's answer as it is.
        if !all && (*needle == Value::Ref(None) || self.marker_exact(needle)) {
            return Ok(None);
        }
        let kind = self.host_collection_kind(receiver);
        // `nCopies`: a large one is kept as its size and element, a small one
        // as its elements, and neither is in the host's kinds of list.
        let copies = self.host_collection_class(&looked_up).as_deref()
            == Some("java/util/Collections$CopiesList");
        if view.is_none()
            && !copies
            && !matches!(kind, Some(CollectionKind::List | CollectionKind::Set))
        {
            return Ok(None);
        }
        if all {
            return self.content_contains_all(r, receiver, needle, sorted_keys);
        }
        let name = r.name.as_str();
        // `CopiesList` asks `needle.equals` of its one element, once.
        if copies {
            let (count, value) = match self.host.repeated_collection(receiver) {
                Some(repeated) => repeated,
                None => {
                    let elements = self.collection_elements(receiver)?;
                    let first = elements.first().cloned().unwrap_or(Value::Ref(None));
                    (elements.len(), first)
                }
            };
            let equal = count != 0 && self.needle_equals(needle, &value)?;
            return Ok(Some(Value::Int(match (name, equal) {
                ("contains", equal) => i32::from(equal),
                (_, false) => -1,
                ("indexOf", true) => 0,
                _ => i32::try_from(count - 1).unwrap_or(i32::MAX),
            })));
        }
        let elements = self.collection_elements(receiver)?;
        let hashed = match view.as_deref() {
            Some(view) => view != "values",
            None => kind == Some(CollectionKind::Set),
        };
        let unsettled = (view.as_deref() != Some("values") && self.sorted_lookup(receiver))
            || (hashed
                && !(self.silent_equality(needle, 0)
                    && elements
                        .iter()
                        .all(|element| self.silent_equality(element, 0))));
        if unsettled {
            return if name == "contains"
                && elements.iter().any(|element| identical(element, needle))
            {
                Ok(Some(Value::Int(1)))
            } else {
                self.host.unknown_operand_call(r).map(Some)
            };
        }
        let mut order = (0..elements.len()).collect::<Vec<_>>();
        if name == "lastIndexOf" {
            order.reverse();
        }
        let mut found = -1;
        for index in order {
            if self.needle_equals(needle, &elements[index])? {
                found = i32::try_from(index).unwrap_or(i32::MAX);
                break;
            }
        }
        Ok(Some(Value::Int(if name == "contains" {
            i32::from(found >= 0)
        } else {
            found
        })))
    }

    /// `AbstractCollection.containsAll`: one `contains` after another until
    /// one is `false`, each answered or counted as that call is on its own.
    fn content_contains_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        wanted: &Value,
        sorted_keys: bool,
    ) -> Result<Option<Value>, NativeError> {
        let Some(kind) = self.host_collection_kind(wanted) else {
            return Ok(None);
        };
        let wanted = self.collection_elements(wanted)?;
        // A comparator may find strings the host's markers tell apart.
        if !sorted_keys && wanted.iter().all(|value| self.marker_exact(value)) {
            return Ok(None);
        }
        if wanted.len() > 1
            && kind != CollectionKind::List
            && !wanted.iter().all(|value| self.silent_equality(value, 0))
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        for element in wanted {
            let found = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Collection",
                "contains",
                "(Ljava/lang/Object;)Z",
                receiver,
                &[element],
            )?;
            if found != Value::Int(1) {
                return Ok(Some(Value::Int(0)));
            }
        }
        Ok(Some(Value::Int(1)))
    }

    /// `AbstractCollection`'s search for `needle` in `elements` (`o == null ?
    /// e == null : o.equals(e)`, in order), for a list whose rules are
    /// `AbstractList`'s (`array_views.rs`).
    pub(crate) fn abstract_list_index_of(
        &mut self,
        elements: &[Value],
        needle: &Value,
    ) -> Result<i32, NativeError> {
        self.list_index_of(ABSTRACT_LIST, elements, needle, false)
    }

    /// `list.indexOf(o)` (`last` for `lastIndexOf`) under `rules`.
    fn list_index_of(
        &mut self,
        rules: ListRules,
        elements: &[Value],
        needle: &Value,
        last: bool,
    ) -> Result<i32, NativeError> {
        if rules.null_hostile && *needle == Value::Ref(None) {
            return Err(null_pointer());
        }
        let order: Vec<usize> = if last {
            (0..elements.len()).rev().collect()
        } else {
            (0..elements.len()).collect()
        };
        for index in order {
            let element = &elements[index];
            let equal = if *needle == Value::Ref(None) {
                *element == Value::Ref(None)
            } else if rules.index_shortcut {
                self.objects_equals(needle, element)?
            } else {
                self.java_equals(needle, element)?
            };
            if equal {
                return Ok(index as i32);
            }
        }
        Ok(-1)
    }

    /// `this.equals(other)` for two host lists.
    pub(crate) fn list_equals(&mut self, this: &Value, other: &Value) -> Result<bool, NativeError> {
        if this == other {
            return Ok(true);
        }
        if let Some(wrapped) = self.host.synchronized_wrapped(this) {
            return self.list_equals(&wrapped, other);
        }
        if let Some(wrapped) = self.host.synchronized_wrapped(other) {
            return self.list_equals(this, &wrapped);
        }
        let Some(list) = self.host_list(this) else {
            return Ok(this == other);
        };
        if list.view {
            // `UnmodifiableList.equals`: `o == this || list.equals(o)`.
            let Some(source) = self.view_source(this) else {
                return Ok(false);
            };
            return self.list_equals(&source, other);
        }
        if let Some(source) = self.view_source(other) {
            return self.list_equals(this, &source);
        }
        let equals_ref = MethodRef {
            owner: "java/util/List".into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let mut throw_after_this = false;
        // A reversed view of a `subList` reads that list, checks included.
        if let Some(this_marker) = self.read_source_marker(this)
            && self.host.sub_list_link(&this_marker).is_some()
        {
            let point = self.sub_list_check_point(
                &equals_ref,
                &this_marker,
                &crate::runtime::jar_object::stored_value(&this_marker),
                std::slice::from_ref(other),
            )?;
            match self.sync_sub_list(&equals_ref, &this_marker, point)? {
                crate::runtime::mod_count::SubSync::Ready => {}
                crate::runtime::mod_count::SubSync::Counted(_) => return Ok(false),
                crate::runtime::mod_count::SubSync::ThrowAfter => throw_after_this = true,
            }
        }
        if let Some(other_marker) = self.read_source_marker(other)
            && self.host.sub_list_link(&other_marker).is_some()
            && self.known_instance_of(other, "java/util/List") != Some(false)
        {
            match self.sync_sub_list(
                &equals_ref,
                &other_marker,
                crate::runtime::mod_count::SubCheck::Before,
            )? {
                crate::runtime::mod_count::SubSync::Ready => {}
                crate::runtime::mod_count::SubSync::Counted(_) => return Ok(false),
                crate::runtime::mod_count::SubSync::ThrowAfter => {}
            }
        }
        let result = self.list_equals_inner(list, this, other)?;
        if throw_after_this {
            return Err(NativeError::UncaughtException {
                class: "java/util/ConcurrentModificationException".into(),
                message: None,
                frame: None,
            });
        }
        Ok(result)
    }

    fn list_equals_inner(
        &mut self,
        list: HostList,
        this: &Value,
        other: &Value,
    ) -> Result<bool, NativeError> {
        let mine = self.collection_elements(this)?;
        let rules = list.rules;
        let other_is_host_list = self.host_collection_kind(other) == Some(CollectionKind::List);
        let equals_call = |owner: &str| MethodRef {
            owner: owner.into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let check =
            |runtime: &mut Self, value: &Value, expected: mod_count::ModStamp, owner: &str| {
                runtime
                    .check_mod_count(&equals_call(owner), value, expected)
                    .map(drop)
            };

        // ArrayList.SubList overrides AbstractList.equals.  It reads the
        // root's range directly, walks the argument iterator, and checks its
        // own modCount only after equalsRange returns (including a false
        // element comparison).  Keep this separate from AbstractList's
        // receiver-iterator checks.
        if self.host_collection_class(this).as_deref() == Some("java/util/ArrayList$SubList") {
            let Some(mut marker) = expect_ref(this).cloned() else {
                return Ok(false);
            };
            let mut offset = 0usize;
            let mut size = self.host.collection_len(this).unwrap_or(0);
            while let Some(link) = self.host.sub_list_link(&marker) {
                offset = offset.saturating_add(link.offset());
                size = link.size();
                marker = link.parent().to_owned();
            }
            let root = crate::runtime::jar_object::stored_value(&marker);
            let elements = self.collection_elements(&root)?;
            let range = elements
                .get(offset..offset.saturating_add(size))
                .ok_or_else(|| NativeError::UncaughtException {
                    class: "java/util/ConcurrentModificationException".into(),
                    message: None,
                    frame: None,
                })?;
            let expected_this = self.capture_mod_count(this);
            if self.known_instance_of(other, "java/util/List") != Some(true) {
                return Ok(false);
            }
            let iterator = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Collection",
                "iterator",
                "()Ljava/util/Iterator;",
                other,
                &[],
            )?;
            for left in range {
                let has_next = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "hasNext",
                    "()Z",
                    &iterator,
                    &[],
                )?;
                if !matches!(has_next, Value::Int(flag) if flag != 0) {
                    check(self, this, expected_this, "java/util/ArrayList")?;
                    return Ok(false);
                }
                let right = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "next",
                    "()Ljava/lang/Object;",
                    &iterator,
                    &[],
                )?;
                if !self.objects_equals(left, &right)? {
                    check(self, this, expected_this, "java/util/ArrayList")?;
                    return Ok(false);
                }
            }
            let has_next = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Iterator",
                "hasNext",
                "()Z",
                &iterator,
                &[],
            )?;
            let equal = !matches!(has_next, Value::Int(flag) if flag != 0);
            check(self, this, expected_this, "java/util/ArrayList")?;
            return Ok(equal);
        }

        // AbstractList.equals creates iterators for both lists.  In
        // particular, its receiver iterator checks the receiver before each
        // next(), while the final hasNext() calls do not check either list.
        if !rules.array_list {
            if other_is_host_list {
                let expected_this = self
                    .has_mod_count(this)
                    .then(|| self.capture_mod_count(this));
                let expected_other = self
                    .has_mod_count(other)
                    .then(|| self.capture_mod_count(other));
                let theirs = self.collection_elements(other)?;
                for (index, left) in mine.iter().enumerate() {
                    if let Some(expected) = expected_this {
                        check(self, this, expected, "java/util/AbstractList")?;
                    }
                    let Some(right) = theirs.get(index) else {
                        return Ok(false);
                    };
                    if let Some(expected) = expected_other {
                        check(self, other, expected, "java/util/AbstractList")?;
                    }
                    let equal = if rules.equals_shortcut {
                        self.objects_equals(left, right)?
                    } else if *left == Value::Ref(None) {
                        *right == Value::Ref(None)
                    } else {
                        self.java_equals(left, right)?
                    };
                    if !equal {
                        return Ok(false);
                    }
                }
                return Ok(mine.len() == theirs.len());
            }
            if self.known_instance_of(other, "java/util/List") != Some(true) {
                return Ok(false);
            }
            let left_iterator = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/List",
                "listIterator",
                "()Ljava/util/ListIterator;",
                this,
                &[],
            )?;
            let right_iterator = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/List",
                "listIterator",
                "()Ljava/util/ListIterator;",
                other,
                &[],
            )?;
            loop {
                let left_next = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "hasNext",
                    "()Z",
                    &left_iterator,
                    &[],
                )?;
                let right_next = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "hasNext",
                    "()Z",
                    &right_iterator,
                    &[],
                )?;
                if !matches!(left_next, Value::Int(flag) if flag != 0)
                    || !matches!(right_next, Value::Int(flag) if flag != 0)
                {
                    return Ok(matches!(left_next, Value::Int(flag) if flag == 0)
                        && matches!(right_next, Value::Int(flag) if flag == 0));
                }
                let left = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "next",
                    "()Ljava/lang/Object;",
                    &left_iterator,
                    &[],
                )?;
                let right = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "next",
                    "()Ljava/lang/Object;",
                    &right_iterator,
                    &[],
                )?;
                let equal = if rules.equals_shortcut {
                    self.objects_equals(&left, &right)?
                } else {
                    self.java_equals(&left, &right)?
                };
                if !equal {
                    return Ok(false);
                }
            }
        }

        // ArrayList.equals reads its receiver's modCount before either
        // equalsRange/equalsArrayList path and checks it after that path.
        let expected_this = self.capture_mod_count(this);
        let exactly_array_list = crate::runtime::jar_object::value_marker_class(other)
            .is_some_and(|class| class == "java/util/ArrayList");
        if other_is_host_list && !exactly_array_list {
            let expected_other = self
                .has_mod_count(other)
                .then(|| self.capture_mod_count(other));
            let theirs = self.collection_elements(other)?;
            for (index, left) in mine.iter().enumerate() {
                let Some(right) = theirs.get(index) else {
                    check(self, this, expected_this, "java/util/ArrayList")?;
                    return Ok(false);
                };
                if let Some(expected) = expected_other {
                    check(self, other, expected, "java/util/ArrayList")?;
                }
                if !self.objects_equals(left, right)? {
                    check(self, this, expected_this, "java/util/ArrayList")?;
                    return Ok(false);
                }
            }
            let equal = mine.len() == theirs.len();
            check(self, this, expected_this, "java/util/ArrayList")?;
            return Ok(equal);
        }
        if !other_is_host_list {
            // `AbstractList.equals` walks both list iterators.  ArrayList's
            // non-ArrayList path uses `other.iterator()`, which an
            // AbstractList subclass inherits from its own `listIterator()`.
            // Let the interpreter run those jar methods so their exceptions
            // and side effects remain observable.
            if self.known_instance_of(other, "java/util/List") != Some(true) {
                return Ok(false);
            }
            let iterator = if rules.array_list {
                self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Collection",
                    "iterator",
                    "()Ljava/util/Iterator;",
                    other,
                    &[],
                )?
            } else {
                self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/List",
                    "listIterator",
                    "()Ljava/util/ListIterator;",
                    other,
                    &[],
                )?
            };
            for left in &mine {
                let has_next = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "hasNext",
                    "()Z",
                    &iterator,
                    &[],
                )?;
                if !matches!(has_next, Value::Int(flag) if flag != 0) {
                    return Ok(false);
                }
                let right = self.call_virtual(
                    crate::runtime::jdk_call::Site::Interface,
                    "java/util/Iterator",
                    "next",
                    "()Ljava/lang/Object;",
                    &iterator,
                    &[],
                )?;
                if !self.objects_equals(left, &right)? {
                    return Ok(false);
                }
            }
            let has_next = self.call_virtual(
                crate::runtime::jdk_call::Site::Interface,
                "java/util/Iterator",
                "hasNext",
                "()Z",
                &iterator,
                &[],
            )?;
            let equal = !matches!(has_next, Value::Int(flag) if flag != 0);
            check(self, this, expected_this, "java/util/ArrayList")?;
            return Ok(equal);
        }
        let expected_other = exactly_array_list.then(|| self.capture_mod_count(other));
        let theirs = self.collection_elements(other)?;
        // `ArrayList.equalsArrayList` (the other's class is exactly
        // `ArrayList`) checks the sizes before any element.
        if rules.array_list && exactly_array_list && mine.len() != theirs.len() {
            if let Some(expected) = expected_other {
                check(self, other, expected, "java/util/ArrayList")?;
            }
            check(self, this, expected_this, "java/util/ArrayList")?;
            return Ok(false);
        }
        for (index, left) in mine.iter().enumerate() {
            let Some(right) = theirs.get(index) else {
                return Ok(false);
            };
            let equal = if rules.equals_shortcut {
                self.objects_equals(left, right)?
            } else if *left == Value::Ref(None) {
                *right == Value::Ref(None)
            } else {
                self.java_equals(left, right)?
            };
            if !equal {
                if let Some(expected) = expected_other {
                    check(self, other, expected, "java/util/ArrayList")?;
                }
                check(self, this, expected_this, "java/util/ArrayList")?;
                return Ok(false);
            }
        }
        let equal = theirs.len() == mine.len();
        if let Some(expected) = expected_other {
            check(self, other, expected, "java/util/ArrayList")?;
        }
        check(self, this, expected_this, "java/util/ArrayList")?;
        Ok(equal)
    }

    /// `c.contains(e)` for the argument of `removeAll`/`retainAll`: a list by
    /// its own rules; any other collection only while every value involved
    /// is pure, when the answer cannot depend on how the collection looks it
    /// up. `None` when this runtime cannot answer it exactly.
    pub(crate) fn argument_contains(
        &mut self,
        collection: &Value,
        element: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if self.hash_table_kind(collection).is_some() {
            return self.hash_aware_contains(collection, element);
        }
        if let Some(list) = self.host_list(collection) {
            let rules = if list.view {
                self.view_source(collection)
                    .and_then(|source| self.host_list(&source))
                    .map_or(ABSTRACT_LIST, |list| list.rules)
            } else {
                list.rules
            };
            let elements = self.collection_elements(collection)?;
            return Ok(Some(
                self.list_index_of(rules, &elements, element, rules.reversed)? >= 0,
            ));
        }
        if self.host_collection_kind(collection) != Some(CollectionKind::Set) {
            return Ok(None);
        }
        let elements = self.collection_elements(collection)?;
        if !self.pure_equality(element) || !elements.iter().all(|e| self.pure_equality(e)) {
            return Ok(None);
        }
        for candidate in &elements {
            if self.objects_equals(element, candidate)? {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    }

    /// Whether [`Self::argument_contains`] answers every one of `elements`.
    fn argument_contains_is_exact(
        &mut self,
        collection: &Value,
        elements: &[Value],
    ) -> Result<bool, NativeError> {
        if self.host_list(collection).is_some() || self.hash_table_kind(collection).is_some() {
            return Ok(true);
        }
        if self.host_collection_kind(collection) != Some(CollectionKind::Set) {
            return Ok(false);
        }
        let members = self.collection_elements(collection)?;
        Ok(elements
            .iter()
            .chain(&members)
            .all(|value| self.pure_equality(value)))
    }

    /// A host list's `contains`/`indexOf`/`lastIndexOf`/`remove(Object)`/
    /// `containsAll`/`removeAll`/`retainAll`/`equals`/`hashCode` when a jar
    /// `equals` decides it. `Ok(None)` leaves the call to the host.
    pub(crate) fn invoke_list_equality(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !matches!(opcode, 0xb6 | 0xb9) {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if self.host_collection_class(receiver).as_deref() == Some("java/util/ArrayDeque") {
            return self.array_deque_equality(r, receiver, args);
        }
        let Some(list) = self.host_list(receiver) else {
            return Ok(None);
        };
        // A view answers through its list, except for its mutators, which
        // the host refuses.
        let rules = if list.view {
            match self
                .view_source(receiver)
                .and_then(|source| self.host_list(&source))
            {
                Some(source) => source.rules,
                None => return Ok(None),
            }
        } else {
            list.rules
        };
        // A reversed view's mutators write its list: `sequenced.rs`.
        let reversed_view = expect_ref(receiver)
            .is_some_and(|marker| self.host.reversed_view_source(marker).is_some());
        let immutable = list.view || list.unmodifiable || reversed_view;
        match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("hashCode", "()I", []) => {
                let Some(hash) = self.list_hash_code(receiver)? else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                Ok(Some(Value::Int(hash)))
            }
            ("equals", "(Ljava/lang/Object;)Z", [other]) => {
                if self.host_collection_kind(other) != Some(CollectionKind::List) {
                    return Ok(None);
                }
                let mine = self.collection_elements(receiver)?;
                let theirs = self.collection_elements(other)?;
                if !mine
                    .iter()
                    .chain(&theirs)
                    .any(|value| self.jar_equals(value))
                {
                    return Ok(None);
                }
                let equal = self.list_equals(receiver, other)?;
                Ok(Some(Value::Int(i32::from(equal))))
            }
            (
                name @ ("contains" | "indexOf" | "lastIndexOf"),
                "(Ljava/lang/Object;)Z" | "(Ljava/lang/Object;)I",
                [needle],
            ) => {
                if !self.jar_equals(needle) {
                    return Ok(None);
                }
                let elements = self.collection_elements(receiver)?;
                let from_end = match name {
                    "contains" => rules.reversed,
                    name => name == "lastIndexOf",
                };
                let index = self.list_index_of(rules, &elements, needle, from_end)?;
                Ok(Some(Value::Int(if name == "contains" {
                    i32::from(index >= 0)
                } else {
                    index
                })))
            }
            ("remove", "(Ljava/lang/Object;)Z", [needle]) if !immutable => {
                if !self.jar_equals(needle) {
                    return Ok(None);
                }
                let mut elements = self.collection_elements(receiver)?;
                let index = self.list_index_of(rules, &elements, needle, false)?;
                if index < 0 {
                    return Ok(Some(Value::Int(0)));
                }
                elements.remove(index as usize);
                self.host.replace_mutable_collection(receiver, elements);
                Ok(Some(Value::Int(1)))
            }
            ("containsAll", "(Ljava/util/Collection;)Z", [collection]) => {
                if self.host_collection_kind(collection).is_none() {
                    return Ok(None);
                }
                let wanted = self.collection_elements(collection)?;
                if !wanted.iter().any(|value| self.jar_equals(value)) {
                    return Ok(None);
                }
                let elements = self.collection_elements(receiver)?;
                for value in &wanted {
                    if self.list_index_of(rules, &elements, value, rules.reversed)? < 0 {
                        return Ok(Some(Value::Int(0)));
                    }
                }
                Ok(Some(Value::Int(1)))
            }
            (name @ ("removeAll" | "retainAll"), "(Ljava/util/Collection;)Z", [collection])
                if !immutable =>
            {
                if *collection == Value::Ref(None) {
                    return Err(null_pointer());
                }
                let elements = self.collection_elements(receiver)?;
                let wanted = self.collection_elements(collection).unwrap_or_default();
                if !elements
                    .iter()
                    .chain(&wanted)
                    .any(|value| self.jar_equals(value))
                {
                    return Ok(None);
                }
                if !self.argument_contains_is_exact(collection, &elements)? {
                    // A hash or tree set's lookup with a jar `equals`.
                    return self.host.unknown_operand_call(r).map(Some);
                }
                let retain = name == "retainAll";
                let mut kept = Vec::with_capacity(elements.len());
                for (index, element) in elements.iter().enumerate() {
                    let contained = match self.argument_contains(collection, element) {
                        Ok(Some(contained)) => contained,
                        Ok(None) => return self.host.unknown_operand_call(r).map(Some),
                        Err(error) => {
                            // `ArrayList.batchRemove` keeps what it already
                            // decided and every element from the one whose
                            // `contains` threw (`AbstractCollection`'s
                            // iterator removal leaves the same list).
                            if kept.len() != index {
                                kept.extend_from_slice(&elements[index..]);
                                self.host.replace_mutable_collection(receiver, kept);
                            }
                            return Err(error);
                        }
                    };
                    if contained == retain {
                        kept.push(element.clone());
                    }
                }
                let changed = kept.len() != elements.len();
                if changed {
                    self.host.replace_mutable_collection(receiver, kept);
                }
                Ok(Some(Value::Int(i32::from(changed))))
            }
            _ => Ok(None),
        }
    }

    /// `ArrayDeque`'s `contains`/`remove(Object)`/`removeFirstOccurrence`
    /// (head to tail) and `removeLastOccurrence` (tail to head): `o.equals(e)`,
    /// and `null` is never there. The host compared by marker. Also its bulk
    /// members, which build on those.
    fn array_deque_equality(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let (name, [needle]) = (r.name.as_str(), args) else {
            return Ok(None);
        };
        if r.descriptor == "(Ljava/util/Collection;)Z"
            && matches!(name, "containsAll" | "removeAll" | "retainAll")
        {
            return self.array_deque_bulk(r, receiver, needle);
        }
        if r.descriptor != "(Ljava/lang/Object;)Z"
            || !matches!(
                name,
                "contains" | "remove" | "removeFirstOccurrence" | "removeLastOccurrence"
            )
        {
            return Ok(None);
        }
        if *needle == Value::Ref(None) {
            return Ok(Some(Value::Int(0)));
        }
        if !self.jar_equals(needle) {
            return Ok(None);
        }
        let mut elements = self.collection_elements(receiver)?;
        let order: Vec<usize> = if name == "removeLastOccurrence" {
            (0..elements.len()).rev().collect()
        } else {
            (0..elements.len()).collect()
        };
        for index in order {
            if self.java_equals(needle, &elements[index])? {
                if name != "contains" {
                    elements.remove(index);
                    self.host.replace_mutable_collection(receiver, elements);
                }
                return Ok(Some(Value::Int(1)));
            }
        }
        Ok(Some(Value::Int(0)))
    }

    /// `ArrayDeque.containsAll` (`AbstractCollection`'s: `contains(e)` for
    /// each of `c`'s elements, in `c`'s order) and `removeAll`/`retainAll`
    /// (`bulkRemove(e -> c.contains(e))`, head to tail; `retainAll` keeps the
    /// matches). Engaged when a jar `equals` takes part; a `c.contains` this
    /// runtime cannot answer is counted.
    fn array_deque_bulk(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        other: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if *other == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        if self.host_collection_kind(other).is_none() {
            return Ok(None);
        }
        let elements = self.collection_elements(receiver)?;
        let others = self.collection_elements(other)?;
        if !elements
            .iter()
            .chain(&others)
            .any(|value| self.jar_equals(value))
        {
            return Ok(None);
        }
        if r.name == "containsAll" {
            // `c`'s iteration order must be the JDK's.
            if self.host_list(other).is_none() {
                return self.host.unknown_operand_call(r).map(|_| None);
            }
            for needle in &others {
                let mut found = false;
                if *needle != Value::Ref(None) {
                    for element in &elements {
                        if self.java_equals(needle, element)? {
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    return Ok(Some(Value::Int(0)));
                }
            }
            return Ok(Some(Value::Int(1)));
        }
        if !self.argument_contains_is_exact(other, &elements)? {
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        let retain = r.name == "retainAll";
        let mut kept = Vec::with_capacity(elements.len());
        for element in &elements {
            let contained = self.argument_contains(other, element)?.unwrap_or(false);
            if contained == retain {
                kept.push(element.clone());
            }
        }
        let changed = kept.len() != elements.len();
        if changed {
            self.host.replace_mutable_collection(receiver, kept);
        }
        Ok(Some(Value::Int(i32::from(changed))))
    }
}

/// Java's `List.hashCode` recurrence, evaluated as an affine transform so a
/// compressed `Collections.nCopies` list never has to expand its elements.
fn repeated_hash(count: usize, element_hash: i32) -> i32 {
    // Each transform is f(x) = a*x + b, with all arithmetic in Java int
    // overflow space.  Binary powering composes `f` exactly for any count.
    let mut result = (1_i32, 0_i32);
    let mut base = (31_i32, element_hash);
    let mut remaining = count;
    while remaining != 0 {
        if remaining & 1 != 0 {
            result = (
                base.0.wrapping_mul(result.0),
                base.0.wrapping_mul(result.1).wrapping_add(base.1),
            );
        }
        base = (
            base.0.wrapping_mul(base.0),
            base.0.wrapping_mul(base.1).wrapping_add(base.1),
        );
        remaining >>= 1;
    }
    result.0.wrapping_add(result.1)
}
