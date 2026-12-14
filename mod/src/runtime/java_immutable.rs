//! Unmodifiable collections: `List.of`/`Set.of`/`Map.of`, `copyOf`, the
//! `Collections.empty*`/`singleton*` factories, Guava's `ImmutableList.of`/
//! `copyOf`, and `Collections.unmodifiable*` views.
//!
//! These used to answer the content-addressed `list/a,b` value markers, which
//! the host also uses for mutable results (`Collectors.toList()` is an
//! `ArrayList`), so a mutator could not tell them apart and `List.of("a")
//! .add("b")` succeeded. `ImmutableList.copyOf(source)` answered `source`
//! itself, so the "copy" grew with it.
//!
//! Each such collection is now an object of its own (`<class>#immutable<n>`)
//! whose elements live in the host's collection table like any `new
//! ArrayList`, and which is marked unmodifiable: every mutator raises
//! `UnsupportedOperationException` (no message, as the JDK and Guava throw
//! it). A `Collections.unmodifiable*` result is a view: it reads its source's
//! current elements. `equals` compares contents, as `AbstractList`/
//! `AbstractSet`/`AbstractMap` do, for every collection the host keeps.

use crate::runtime::{MethodRef, NativeError, StdHost, Value, expect_ref};

/// The members that change a collection, on any collection interface.
const MUTATORS: &[&str] = &[
    "add",
    "addAll",
    "addFirst",
    "addLast",
    "remove",
    "removeAll",
    "removeIf",
    "removeFirst",
    "removeLast",
    "retainAll",
    "clear",
    "set",
    "sort",
    "put",
    "putAll",
    "putIfAbsent",
    "replace",
    "replaceAll",
    "compute",
    "computeIfAbsent",
    "computeIfPresent",
    "merge",
    "replaceAll",
    "put",
    "putAll",
    "putIfAbsent",
    "putFirst",
    "putLast",
    "compute",
    "computeIfAbsent",
    "computeIfPresent",
    "merge",
    "replace",
];

/// Whether `name` is one of the members above that change a collection.
pub(crate) fn is_mutator(name: &str) -> bool {
    MUTATORS.contains(&name)
}

fn throw(class: &str, message: Option<String>) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message,
        frame: None,
    }
}

/// The class Java 25 makes an unmodifiable collection of `kind` holding
/// `size` elements (a map's: entries) as, for the factory `owner.name`
/// (#156 P14c: a host-made collection is an object of that class).
///
/// - `List.of`/`copyOf`: `List12` for one or two elements, else `ListN` (the
///   shared empty one too); `Set.of`/`copyOf` likewise `Set12`/`SetN`;
///   `Map.of`/`copyOf` `Map1` for one entry, else `MapN`.
/// - `Collections.empty*`/`singleton*`: `Collections$EmptyList`, ...,
///   `Collections$SingletonMap`.
/// - Guava 33.6.0's `ImmutableList.of`/`copyOf` and `ImmutableSet.copyOf`:
///   `SingletonImmutableList`/`Set` for one element, else
///   `RegularImmutableList`/`Set`.
/// - Anything else (`Stream.toList()`, whose class is always `ListN`):
///   `ListN`/`SetN`/`MapN`.
fn made_class(owner: &str, name: &str, kind: &str, size: usize) -> &'static str {
    match (owner, name, kind) {
        ("java/util/Collections", "emptyList", _) => "java/util/Collections$EmptyList",
        ("java/util/Collections", "emptySet", _) => "java/util/Collections$EmptySet",
        ("java/util/Collections", "emptyMap", _) => "java/util/Collections$EmptyMap",
        ("java/util/Collections", "singletonList", _) => "java/util/Collections$SingletonList",
        ("java/util/Collections", "singleton", _) => "java/util/Collections$SingletonSet",
        ("java/util/Collections", "singletonMap", _) => "java/util/Collections$SingletonMap",
        // Guava 33.6.0 (`javap`): `Sets.immutableEnumSet` is `ImmutableSet.of()`/
        // `of(e)` for none or one element, else an `ImmutableEnumSet` in
        // ordinal order; `ImmutableMap`'s are `SingletonImmutableBiMap` for one
        // entry, else `RegularImmutableMap`; `ImmutableBiMap`'s likewise.
        ("com/google/common/collect/Sets", "immutableEnumSet", _) => match size {
            0 => "com/google/common/collect/RegularImmutableSet",
            1 => "com/google/common/collect/SingletonImmutableSet",
            _ => "com/google/common/collect/ImmutableEnumSet",
        },
        (
            "com/google/common/collect/ImmutableMap" | "com/google/common/collect/ImmutableBiMap",
            _,
            _,
        ) if size == 1 => "com/google/common/collect/SingletonImmutableBiMap",
        ("com/google/common/collect/ImmutableMap", _, _) => {
            "com/google/common/collect/RegularImmutableMap"
        }
        ("com/google/common/collect/ImmutableBiMap", _, _) => {
            "com/google/common/collect/RegularImmutableBiMap"
        }
        ("com/google/common/collect/ImmutableList", _, _) if size == 1 => {
            "com/google/common/collect/SingletonImmutableList"
        }
        ("com/google/common/collect/ImmutableList", _, _) => {
            "com/google/common/collect/RegularImmutableList"
        }
        ("com/google/common/collect/ImmutableSet", _, _) if size == 1 => {
            "com/google/common/collect/SingletonImmutableSet"
        }
        ("com/google/common/collect/ImmutableSet", _, _) => {
            "com/google/common/collect/RegularImmutableSet"
        }
        (
            "java/util/List" | "java/util/stream/Collectors",
            "of" | "copyOf" | "toUnmodifiableList",
            _,
        ) if matches!(size, 1 | 2) => "java/util/ImmutableCollections$List12",
        ("java/util/Set", "of" | "copyOf", _) if matches!(size, 1 | 2) => {
            "java/util/ImmutableCollections$Set12"
        }
        ("java/util/Map", "of" | "copyOf" | "ofEntries", _) if size == 1 => {
            "java/util/ImmutableCollections$Map1"
        }
        // A view over a set no jar holds (a registry's ids, #156 P14d2).
        ("java/util/Collections", "unmodifiableSet", _) => "java/util/Collections$UnmodifiableSet",
        (_, _, "set") => "java/util/ImmutableCollections$SetN",
        (_, _, "map") => "java/util/ImmutableCollections$MapN",
        _ => "java/util/ImmutableCollections$ListN",
    }
}

/// The shared object the factory `owner.name` answers when empty, by the
/// field Java 25 keeps it in: `List.of()`, `List.copyOf` of an empty one and
/// `Collectors.toUnmodifiableList()` are `ImmutableCollections.EMPTY_LIST`
/// (one object); `Stream.toList()` is the nulls-allowed `EMPTY_LIST_NULLS`,
/// another (`Stream.of().toList() != List.of()`); `Collections.empty*()` are
/// `Collections.EMPTY_*`; Guava's are `RegularImmutableList.EMPTY` and
/// `RegularImmutableSet.EMPTY`. `None` for a factory that makes a new one.
fn shared_empty(owner: &str, name: &str, kind: &str) -> Option<&'static str> {
    Some(match (owner, name, kind) {
        ("java/util/List", "of" | "copyOf", _)
        | ("java/util/stream/Collectors", "toUnmodifiableList", _) => {
            "ImmutableCollections.EMPTY_LIST"
        }
        ("java/util/Set", "of" | "copyOf", _) => "ImmutableCollections.EMPTY_SET",
        ("java/util/Map", "of" | "copyOf" | "ofEntries", _) => "ImmutableCollections.EMPTY_MAP",
        ("java/util/stream/Stream", "toList", _) => "ImmutableCollections.EMPTY_LIST_NULLS",
        ("java/util/Collections", "emptyList", _) => "Collections.EMPTY_LIST",
        ("java/util/Collections", "emptySet", _) => "Collections.EMPTY_SET",
        ("java/util/Collections", "emptyMap", _) => "Collections.EMPTY_MAP",
        ("com/google/common/collect/ImmutableList", _, _) => "RegularImmutableList.EMPTY",
        ("com/google/common/collect/ImmutableSet", _, _)
        | ("com/google/common/collect/Sets", "immutableEnumSet", _) => "RegularImmutableSet.EMPTY",
        ("com/google/common/collect/ImmutableMap", _, _) => "RegularImmutableMap.EMPTY",
        ("com/google/common/collect/ImmutableBiMap", _, _) => "RegularImmutableBiMap.EMPTY",
        _ => return None,
    })
}

/// The class `Collections.unmodifiable{List,Set,Map}(source)` makes: a
/// `List` view is `UnmodifiableRandomAccessList` over a `RandomAccess`
/// source and `UnmodifiableList` over any other (a `LinkedList`).
fn view_class(kind: &str, source_class: Option<&str>) -> &'static str {
    let is_list = |class: &str| {
        crate::runtime::jdk_model::class_instance_of(class, "java/util/List")
            || cast_supertypes(class).contains(&"java/util/List")
    };
    let is_random_access = |class: &str| {
        crate::runtime::jdk_model::class_instance_of(class, "java/util/RandomAccess")
            || cast_supertypes(class).contains(&"java/util/RandomAccess")
    };
    match kind {
        "list" if source_class.is_some_and(|class| is_list(class) && !is_random_access(class)) => {
            "java/util/Collections$UnmodifiableList"
        }
        "list" => "java/util/Collections$UnmodifiableRandomAccessList",
        "set" => "java/util/Collections$UnmodifiableSet",
        _ => "java/util/Collections$UnmodifiableMap",
    }
}

/// The nested JDK and Guava classes the host's collections are made as
/// (including the reversed views of `sequenced.rs`). For each member class,
/// `getSimpleName()` is the part after the `$` and its `getCanonicalName()`
/// the binary name with `.` for `$` (`java.util.ImmutableCollections.List12`),
/// as Java 25 answers. `None` for any other class name (dotted, as
/// `Class.getName` gives it).
pub(crate) fn member_class_names(name: &str) -> Option<(String, String)> {
    const MEMBERS: &[&str] = &[
        "java.util.ImmutableCollections$ListN",
        "java.util.ImmutableCollections$List12",
        "com.google.common.collect.ImmutableList$SubList",
        "java.util.ImmutableCollections$SetN",
        "java.util.ImmutableCollections$Set12",
        "java.util.ImmutableCollections$MapN",
        "java.util.ImmutableCollections$Map1",
        "java.util.Collections$EmptyList",
        "java.util.Collections$EmptySet",
        "java.util.Collections$EmptyMap",
        "java.util.Collections$SingletonList",
        "java.util.Collections$SingletonSet",
        "java.util.Collections$SingletonMap",
        "java.util.Collections$UnmodifiableList",
        "java.util.Collections$UnmodifiableRandomAccessList",
        "java.util.Collections$SynchronizedList",
        "java.util.Collections$SynchronizedRandomAccessList",
        "java.util.Collections$UnmodifiableCollection",
        "java.util.Collections$UnmodifiableSet",
        "java.util.Collections$UnmodifiableMap",
        "java.util.ReverseOrderListView$Rand",
        "java.util.LinkedList$ReverseOrderLinkedListView",
        "java.util.ArrayList$SubList",
        "java.util.AbstractList$SubList",
        "java.util.AbstractList$RandomAccessSubList",
        "java.util.ImmutableCollections$SubList",
        "java.util.Collections$CopiesList",
    ];
    MEMBERS.contains(&name).then(|| {
        let simple = name.rsplit('$').next().unwrap_or(name).to_owned();
        (simple, name.replace('$', "."))
    })
}

pub(crate) const GUAVA_SLICE: &str = "com/google/common/collect/ImmutableList$SubList";

pub(crate) fn guava_list(class: &str) -> bool {
    matches!(
        class,
        "com/google/common/collect/RegularImmutableList"
            | "com/google/common/collect/SingletonImmutableList"
            | GUAVA_SLICE
    )
}

/// Guava 33.6.0's direct superclass (`javap`) of an immutable class the
/// host makes, and of its abstract ancestors, up to the JDK class Guava
/// leaves at; `None` for any other class.
pub(crate) fn guava_superclass(class: &str) -> Option<&'static str> {
    Some(match class {
        "com/google/common/collect/RegularImmutableMap" => "com/google/common/collect/ImmutableMap",
        "com/google/common/collect/SingletonImmutableBiMap"
        | "com/google/common/collect/RegularImmutableBiMap" => {
            "com/google/common/collect/ImmutableBiMap"
        }
        "com/google/common/collect/ImmutableBiMap" => "com/google/common/collect/ImmutableMap",
        "com/google/common/collect/ImmutableMap" => "java/lang/Object",
        "com/google/common/collect/RegularImmutableSet" => {
            "com/google/common/collect/ImmutableSet$CachingAsList"
        }
        "com/google/common/collect/ImmutableEnumSet"
        | "com/google/common/collect/SingletonImmutableSet"
        | "com/google/common/collect/ImmutableSet$CachingAsList" => {
            "com/google/common/collect/ImmutableSet"
        }
        list if guava_list(list) => "com/google/common/collect/ImmutableList",
        "com/google/common/collect/ImmutableSet" | "com/google/common/collect/ImmutableList" => {
            "com/google/common/collect/ImmutableCollection"
        }
        "com/google/common/collect/ImmutableCollection" => "java/util/AbstractCollection",
        // The game's `NonNullList<E> extends AbstractList<E>` with no
        // interfaces of its own (26.3 `javap`), the inventory list's class
        // (#253 re-check).
        crate::runtime::client_surface::NON_NULL_LIST => "java/util/AbstractList",
        // gson-2.14.0's `public final class LinkedTreeMap<K, V> extends
        // AbstractMap<K, V> implements Serializable` (`javap`): the map
        // `ObjectTypeAdapter` and a `Map<String, ?>` read make (#253 re-check
        // B5).
        crate::runtime::gson_tree::TREE_MAP => "java/util/AbstractMap",
        _ => return None,
    })
}

/// The interfaces those Guava classes (and Gson's `LinkedTreeMap`) declare
/// directly, and Guava's `BiMap`'s.
pub(crate) fn guava_interfaces(class: &str) -> &'static [&'static str] {
    match class {
        "com/google/common/collect/ImmutableMap" => &["java/util/Map", "java/io/Serializable"],
        "com/google/common/collect/ImmutableBiMap" => &["com/google/common/collect/BiMap"],
        "com/google/common/collect/BiMap" => &["java/util/Map"],
        "com/google/common/collect/ImmutableSet" => &["java/util/Set"],
        "com/google/common/collect/ImmutableList" => &["java/util/List", "java/util/RandomAccess"],
        "com/google/common/collect/ImmutableCollection" => &["java/io/Serializable"],
        crate::runtime::gson_tree::TREE_MAP => &["java/io/Serializable"],
        _ => &[],
    }
}

/// `target.isAssignableFrom(source)` for a Guava class [`guava_superclass`]
/// knows: its whole chain and interfaces are known, Guava's and the JDK's
/// (#253 review). `None` for any other source, or where the JDK's table
/// cannot tell.
pub(crate) fn guava_assignable(target: &str, source: &str) -> Option<bool> {
    guava_superclass(source)?;
    let interface_reaches = |interface: &str| -> Option<bool> {
        let mut pending = vec![interface];
        while let Some(current) = pending.pop() {
            if current == target {
                return Some(true);
            }
            if current.starts_with("java/") {
                if crate::runtime::host_ref::ClassHierarchy::is_instance(
                    &crate::runtime::host_ref::JdkHierarchy,
                    current,
                    target,
                ) == Some(true)
                {
                    return Some(true);
                }
            } else {
                pending.extend(guava_interfaces(current));
            }
        }
        Some(false)
    };
    let mut current = source;
    loop {
        if current == target {
            return Some(true);
        }
        for interface in guava_interfaces(current) {
            if interface_reaches(interface) == Some(true) {
                return Some(true);
            }
        }
        match guava_superclass(current) {
            Some(parent) => current = parent,
            // Left Guava at a JDK class: the JDK's table decides.
            None => {
                return crate::runtime::host_ref::ClassHierarchy::is_instance(
                    &crate::runtime::host_ref::JdkHierarchy,
                    current,
                    target,
                );
            }
        }
    }
}

/// The supertypes `instanceof` sees for one of the classes above, the
/// family's interface first (`java_tostring` prints through it). Java 25's
/// `jdk_closure` table holds every JDK one's whole set; Guava's are its
/// interfaces and Guava's own bases, from the same closure run over Guava
/// 33.6.0.
pub(crate) fn supertypes(class: &str) -> &'static [&'static str] {
    const LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/util/RandomAccess",
        "java/io/Serializable",
    ];
    // `UnmodifiableList`: a view over a list that is no `RandomAccess`.
    const SEQUENTIAL_LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
    ];
    const GUAVA_LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/util/RandomAccess",
        "java/io/Serializable",
        "java/util/AbstractCollection",
        "com/google/common/collect/ImmutableCollection",
        "com/google/common/collect/ImmutableList",
    ];
    const GUAVA_SET: &[&str] = &[
        "java/util/Set",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
        "java/util/AbstractCollection",
        "com/google/common/collect/ImmutableCollection",
        "com/google/common/collect/ImmutableSet",
    ];
    const GUAVA_REGULAR_SET: &[&str] = &[
        "java/util/Set",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
        "java/util/AbstractCollection",
        "com/google/common/collect/ImmutableCollection",
        "com/google/common/collect/ImmutableSet",
        "com/google/common/collect/ImmutableSet$CachingAsList",
    ];
    const SET: &[&str] = &[
        "java/util/Set",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
    ];
    const GUAVA_MAP: &[&str] = &[
        "java/util/Map",
        "java/io/Serializable",
        "com/google/common/collect/ImmutableMap",
    ];
    const GUAVA_BI_MAP: &[&str] = &[
        "java/util/Map",
        "java/io/Serializable",
        "com/google/common/collect/ImmutableMap",
        "com/google/common/collect/BiMap",
        "com/google/common/collect/ImmutableBiMap",
    ];
    const GUAVA_ENUM_SET: &[&str] = &[
        "java/util/Set",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
        "java/util/AbstractCollection",
        "com/google/common/collect/ImmutableCollection",
        "com/google/common/collect/ImmutableSet",
    ];
    const MAP: &[&str] = &["java/util/Map", "java/io/Serializable"];
    const COLLECTION: &[&str] = &[
        "java/util/Collection",
        "java/lang/Iterable",
        "java/io/Serializable",
    ];
    // `Arrays$ArrayList extends AbstractList implements RandomAccess,
    // Serializable` (`array_views.rs`).
    const ARRAYS_LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/util/RandomAccess",
        "java/io/Serializable",
        "java/util/AbstractList",
        "java/util/AbstractCollection",
    ];
    // `AbstractList$RandomAccessSubList extends SubList (extends AbstractList)
    // implements RandomAccess`: no `Serializable`.
    const SUB_LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/util/RandomAccess",
        "java/util/AbstractList",
        "java/util/AbstractCollection",
    ];
    // The game's `NonNullList extends AbstractList` (26.3, `javap`): no
    // `RandomAccess`.
    const NON_NULL_LIST: &[&str] = &[
        "java/util/List",
        "java/util/SequencedCollection",
        "java/util/Collection",
        "java/lang/Iterable",
        "java/util/AbstractList",
        "java/util/AbstractCollection",
    ];
    // Gson's `LinkedTreeMap extends AbstractMap implements Serializable`.
    const GSON_TREE_MAP: &[&str] = &[
        "java/util/Map",
        "java/io/Serializable",
        "java/util/AbstractMap",
    ];
    match class {
        crate::runtime::client_surface::NON_NULL_LIST => NON_NULL_LIST,
        crate::runtime::gson_tree::TREE_MAP => GSON_TREE_MAP,
        crate::runtime::array_views::CLASS => ARRAYS_LIST,
        crate::runtime::array_views::WINDOW_CLASS => SUB_LIST,
        "java/util/ImmutableCollections$ListN"
        | "java/util/ImmutableCollections$List12"
        | "java/util/ImmutableCollections$SubList"
        | "java/util/Collections$UnmodifiableRandomAccessList"
        | "java/util/Collections$EmptyList"
        | "java/util/Collections$SingletonList" => LIST,
        "java/util/Collections$UnmodifiableList" => SEQUENTIAL_LIST,
        "java/util/Collections$UnmodifiableCollection" => COLLECTION,
        "java/util/ImmutableCollections$SetN"
        | "java/util/ImmutableCollections$Set12"
        | "java/util/Collections$UnmodifiableSet"
        | "java/util/Collections$EmptySet"
        | "java/util/Collections$SingletonSet" => SET,
        "java/util/ImmutableCollections$MapN"
        | "java/util/ImmutableCollections$Map1"
        | "java/util/Collections$UnmodifiableMap"
        | "java/util/Collections$EmptyMap"
        | "java/util/Collections$SingletonMap" => MAP,
        list if guava_list(list) => GUAVA_LIST,
        "com/google/common/collect/SingletonImmutableSet" => GUAVA_SET,
        "com/google/common/collect/RegularImmutableSet" => GUAVA_REGULAR_SET,
        "com/google/common/collect/ImmutableEnumSet" => GUAVA_ENUM_SET,
        "com/google/common/collect/RegularImmutableMap" => GUAVA_MAP,
        "com/google/common/collect/SingletonImmutableBiMap"
        | "com/google/common/collect/RegularImmutableBiMap" => GUAVA_BI_MAP,
        _ => crate::runtime::sequenced::supertypes(class),
    }
}

/// The synchronized list wrappers and sub-list view classes whose backing
/// storage class is `ArrayList` implement these interfaces for casts and
/// `instanceof`. Keep them out of [`supertypes`]: that table also drives host
/// collection dispatch, and the wrappers' methods must retain their existing
/// dispatch paths.
pub(crate) fn cast_supertypes(class: &str) -> &'static [&'static str] {
    match class {
        "java/util/Collections$SynchronizedRandomAccessList"
        | "java/util/ArrayList$SubList"
        | "java/util/concurrent/CopyOnWriteArrayList$COWSubList" => {
            supertypes("java/util/ImmutableCollections$ListN")
        }
        "java/util/Collections$SynchronizedList" | "java/util/AbstractList$SubList" => {
            supertypes("java/util/Collections$UnmodifiableList")
        }
        _ => supertypes(class),
    }
}

impl StdHost {
    /// A new unmodifiable collection of the JDK (or Guava) class `class`
    /// holding `values`: an object of its own (#156 P14c), keyed
    /// `<class>#immutable<n>`.
    pub(crate) fn unmodifiable_as(&mut self, class: &str, values: Vec<Value>) -> Value {
        let marker = crate::runtime::jar_object::collection_key_for(
            class,
            crate::runtime::jar_object::CollectionFamily::Immutable,
            self.next_unmodifiable_collection,
        );
        self.next_unmodifiable_collection += 1;
        self.mutable_collections.insert(marker.clone(), values);
        self.unmodifiable_collections.insert(marker.clone(), None);
        crate::runtime::jar_object::collection(marker)
    }

    /// `Collections.unmodifiable{List,Set,Map}(source)` (`kind` `list`, `set`
    /// or `map`): a new view reading `source` live. `None` when `source` is no
    /// object.
    pub(crate) fn unmodifiable_view(&mut self, kind: &str, source_value: &Value) -> Option<Value> {
        let source_class = expect_ref(source_value)
            .and_then(|key| self.sub_list_class_names.get(key).map(String::as_str))
            .or_else(|| crate::runtime::jar_object::object_class(source_value));
        let class = view_class(kind, source_class);
        self.unmodifiable_view_as(class, source_value)
    }

    /// A new unmodifiable view of the JDK class `class` reading `source_value`
    /// live, whatever the source's own class: `Collections.unmodifiable*`
    /// picks `class` from the source ([`Self::unmodifiable_view`]), while
    /// `UnmodifiableList.subList` keeps its own class (#251). `None` when
    /// `source_value` is no object.
    pub(crate) fn unmodifiable_view_as(
        &mut self,
        class: &str,
        source_value: &Value,
    ) -> Option<Value> {
        let source = expect_ref(source_value)?.clone();
        // A counter that never moves back: the collector shrinks the table, so its size
        // would hand a new view a live one's key (#249).
        let marker = crate::runtime::jar_object::collection_key_for(
            class,
            crate::runtime::jar_object::CollectionFamily::Immutable,
            self.next_unmodifiable_collection,
        );
        self.next_unmodifiable_collection += 1;
        self.unmodifiable_collections
            .insert(marker.clone(), Some(source));
        Some(crate::runtime::jar_object::collection(marker))
    }

    /// What the factory `owner.name` answers for `values`: the class Java
    /// makes ([`made_class`]), and for an empty one a factory shares
    /// ([`shared_empty`]) that one object, made once.
    pub(crate) fn unmodifiable_from(
        &mut self,
        owner: &str,
        name: &str,
        kind: &str,
        values: Vec<Value>,
    ) -> Value {
        let size = if kind == "map" {
            values.len() / 2
        } else {
            values.len()
        };
        let class = made_class(owner, name, kind, size);
        if size == 0
            && let Some(field) = shared_empty(owner, name, kind)
        {
            if let Some(shared) = self.shared_empties.get(field) {
                return crate::runtime::jar_object::collection(shared.clone());
            }
            let made = self.unmodifiable_as(class, values);
            if let Some(key) = expect_ref(&made) {
                self.shared_empties.insert(field, key.clone());
            }
            return made;
        }
        self.unmodifiable_as(class, values)
    }

    /// A JDK object Java keeps in the static `field` (the process
    /// environment's map): an unmodifiable `class` holding `values`, made
    /// once and the same object on every later call.
    pub(crate) fn shared_unmodifiable(
        &mut self,
        field: &'static str,
        class: &str,
        values: Vec<Value>,
    ) -> Value {
        if let Some(shared) = self.shared_empties.get(field) {
            return crate::runtime::jar_object::collection(shared.clone());
        }
        let made = self.unmodifiable_as(class, values);
        if let Some(key) = expect_ref(&made) {
            self.shared_empties.insert(field, key.clone());
        }
        made
    }

    /// [`Self::unmodifiable_from`] for a collector's result
    /// (`Host::factory_collection`): `Collectors.toUnmodifiableList()` builds
    /// the JDK's null-hostile `List.of` list.
    pub(crate) fn factory_unmodifiable(
        &mut self,
        owner: &str,
        name: &str,
        kind: &str,
        values: Vec<Value>,
    ) -> Value {
        let made = self.unmodifiable_from(owner, name, kind, values);
        if owner == "java/util/stream/Collectors" {
            self.mark_jdk_list_of(&made);
        }
        made
    }

    /// An unmodifiable `kind` for the stream terminals
    /// (`Host::unmodifiable_list`): `Stream.toList()`'s nulls-allowed `ListN`,
    /// new each time but for the one shared empty one.
    pub(crate) fn unmodifiable_values(&mut self, kind: &str, values: Vec<Value>) -> Value {
        self.unmodifiable_from("java/util/stream/Stream", "toList", kind, values)
    }

    /// Guava 33.6.0 ImmutableList.subList and SingletonImmutableList.subList.
    /// A SubList delegates with its offset to its original root. It is a
    /// proper slice, so even its entire range is a fresh slice of that root.
    pub(crate) fn guava_sub_list(
        &mut self,
        marker: &str,
        values: &[Value],
        from: i32,
        to: i32,
    ) -> Result<Value, NativeError> {
        let size = values.len();
        // Preconditions.checkPositionIndexes checks each position before
        // their order. Unlike AbstractList, all failures are IOOBE.
        for (which, index) in [("start", from), ("end", to)] {
            if index < 0 || index as usize > size {
                let reason = if index < 0 {
                    "must not be negative".to_owned()
                } else {
                    format!("must not be greater than size ({size})")
                };
                return Err(throw(
                    "java/lang/IndexOutOfBoundsException",
                    Some(format!("{which} index ({index}) {reason}")),
                ));
            }
        }
        if from > to {
            return Err(throw(
                "java/lang/IndexOutOfBoundsException",
                Some(format!(
                    "end index ({to}) must not be less than start index ({from})"
                )),
            ));
        }
        let range = &values[from as usize..to as usize];
        if range.len() == size && crate::runtime::jar_object::collection_class(marker) != GUAVA_SLICE {
            return Ok(crate::runtime::jar_object::collection(marker.to_owned()));
        }
        Ok(if range.len() <= 1 {
            self.unmodifiable_from(
                "com/google/common/collect/ImmutableList",
                "of",
                "list",
                range.to_vec(),
            )
        } else {
            self.unmodifiable_as(GUAVA_SLICE, range.to_vec())
        })
    }

    /// The elements a collection argument holds, parsed.
    fn elements(&self, value: &Value) -> Result<Vec<Value>, NativeError> {
        crate::runtime::host_collection_values(self, value)
    }

    /// Whether `owner.name(arg)` answers `arg` itself, as Java 25 does for a
    /// collection that already is what it would make: `List.copyOf` of a
    /// `List.of` list (`List12`, or a `ListN` that rejects `null`, not
    /// `Stream.toList()`'s), `Set.copyOf`/`Map.copyOf` of a `Set.of`/`Map.of`
    /// one, `Collections.unmodifiable{List,Set,Map}` of a view of exactly that
    /// class, and Guava's `copyOf` of its own immutable list or set.
    fn returns_argument(&self, owner: &str, name: &str, arg: &Value) -> bool {
        let Value::Host(handle) = arg else {
            return false;
        };
        if handle.kind() != crate::runtime::host_ref::HostKind::Collection {
            return false;
        }
        let class = crate::runtime::jar_object::collection_class(handle.key());
        match (owner, name) {
            ("java/util/List", "copyOf") => {
                class == "java/util/ImmutableCollections$List12"
                    || (class == "java/util/ImmutableCollections$ListN"
                        && self.jdk_list_of.contains(handle.key()))
            }
            ("java/util/Set", "copyOf") => matches!(
                class,
                "java/util/ImmutableCollections$Set12" | "java/util/ImmutableCollections$SetN"
            ),
            ("java/util/Map", "copyOf") => matches!(
                class,
                "java/util/ImmutableCollections$Map1" | "java/util/ImmutableCollections$MapN"
            ),
            ("java/util/Collections", "unmodifiableList") => matches!(
                class,
                "java/util/Collections$UnmodifiableList"
                    | "java/util/Collections$UnmodifiableRandomAccessList"
            ),
            ("java/util/Collections", "unmodifiableSet") => {
                class == "java/util/Collections$UnmodifiableSet"
            }
            ("java/util/Collections", "unmodifiableMap") => {
                class == "java/util/Collections$UnmodifiableMap"
            }
            ("com/google/common/collect/ImmutableList", "copyOf") => matches!(
                class,
                "com/google/common/collect/RegularImmutableList"
                    | "com/google/common/collect/SingletonImmutableList"
            ),
            ("com/google/common/collect/ImmutableSet", "copyOf") => matches!(
                class,
                "com/google/common/collect/RegularImmutableSet"
                    | "com/google/common/collect/SingletonImmutableSet"
            ),
            _ => false,
        }
    }

    /// The unmodifiable factories, or `None` for any other static call.
    pub(crate) fn unmodifiable_factory(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        // A refused copy must leave here before the factory tries to read
        // the placeholder as the newly made collection.
        if r.name == "copyOf"
            && let [source] = args
            && match r.owner.as_str() {
                "java/util/List" | "java/util/Set" => {
                    r.descriptor.starts_with("(Ljava/util/Collection;)")
                }
                "com/google/common/collect/ImmutableList"
                | "com/google/common/collect/ImmutableSet" => {
                    r.descriptor.starts_with("(Ljava/util/Collection;")
                        || r.descriptor.starts_with("(Ljava/lang/Iterable;")
                }
                _ => false,
            }
            && self.unavailable_server_collection(source)
        {
            return Some(self.unknown_host_call(r));
        }
        let varargs = r.descriptor.starts_with("([");
        if let Some(arg) = args.first()
            && args.len() == 1
            && self.returns_argument(&r.owner, &r.name, arg)
        {
            return Some(Ok(arg.clone()));
        }
        if r.owner == "java/util/Collections"
            && r.name == "nCopies"
            && r.descriptor == "(ILjava/lang/Object;)Ljava/util/List;"
        {
            let count = crate::runtime::expect_int(r, args.first()?).ok()?;
            if count < 0 {
                return Some(Err(throw(
                    "java/lang/IllegalArgumentException",
                    Some(format!("List length = {count}")),
                )));
            }
            let value = args.get(1)?.clone();
            if count as usize > 4096 {
                let marker = crate::runtime::jar_object::collection_key_for(
                    "java/util/Collections$CopiesList",
                    crate::runtime::jar_object::CollectionFamily::Immutable,
                    self.next_unmodifiable_collection,
                );
                self.next_unmodifiable_collection += 1;
                self.repeated_collections
                    .insert(marker.clone(), (count as usize, value));
                self.unmodifiable_collections.insert(marker.clone(), None);
                return Some(Ok(crate::runtime::jar_object::collection(marker)));
            }
            return Some(Ok(self.unmodifiable_as(
                "java/util/Collections$CopiesList",
                vec![value; count as usize],
            )));
        }
        let kind = match (r.owner.as_str(), r.name.as_str()) {
            ("java/util/List", "of") | ("com/google/common/collect/ImmutableList", "of")
                if !varargs =>
            {
                "list"
            }
            ("java/util/Set", "of") if !varargs => "set",
            ("java/util/Map", "of") => "map",
            ("java/util/List" | "java/util/Set" | "java/util/Map", "copyOf") => {
                let copy = match self.collection_copy_of(r, args)? {
                    Ok(copy) => copy,
                    Err(error) => return Some(Err(error)),
                };
                let kind = r
                    .owner
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_lowercase();
                let list_copy = r.owner == "java/util/List";
                let owner = r.owner.clone();
                return Some(self.elements(&copy).map(|values| {
                    let made = self.unmodifiable_from(&owner, "copyOf", &kind, values);
                    if list_copy {
                        self.mark_jdk_list_of(&made);
                    }
                    made
                }));
            }
            (
                "com/google/common/collect/ImmutableList"
                | "com/google/common/collect/ImmutableSet",
                "copyOf",
            ) if r.descriptor.starts_with("(Ljava/util/Collection;")
                || r.descriptor.starts_with("(Ljava/lang/Iterable;") =>
            {
                let set = r.owner.ends_with("ImmutableSet");
                let owner = r.owner.clone();
                return Some(self.elements(args.first()?).map(|mut values| {
                    if set {
                        let mut seen = std::collections::BTreeSet::new();
                        values.retain(|value| seen.insert(crate::runtime::value_marker(value)));
                    }
                    let kind = if set { "set" } else { "list" };
                    self.unmodifiable_from(&owner, "copyOf", kind, values)
                }));
            }
            ("java/util/Collections", "emptyList" | "singletonList") => "list",
            ("java/util/Collections", "emptySet" | "singleton") => "set",
            ("java/util/Collections", "emptyMap" | "singletonMap") => "map",
            ("java/util/Collections", name) if name.starts_with("unmodifiable") => {
                let kind = match name {
                    "unmodifiableList" => "list",
                    "unmodifiableSet" => "set",
                    "unmodifiableMap" => "map",
                    _ => return None,
                };
                if name == "unmodifiableList"
                    && r.descriptor == "(Ljava/util/List;)Ljava/util/List;"
                    && crate::runtime::server_views::player_list(args.first()?)
                {
                    return Some(
                        self.wrap_server_list(&args[0])
                            .map_or_else(|| self.unknown_host_call(r), Ok),
                    );
                }
                return self.unmodifiable_view(kind, args.first()?).map(Ok);
            }
            _ => return None,
        };
        // `List.of`/`Set.of`/`Map.of` refuse null elements and duplicates.
        let of = r.name == "of";
        if of && args.iter().any(|value| matches!(value, Value::Ref(None))) {
            return Some(Err(throw("java/lang/NullPointerException", None)));
        }
        let mut seen = std::collections::BTreeMap::new();
        let step = if kind == "map" { 2 } else { 1 };
        for key in args.iter().step_by(step) {
            // Equal text is a duplicate, but for two handles only the proved
            // same object is (`HostRef::same_object`): equal keys may be two
            // objects, whose `equals` the runtime asked (and counted) already.
            let duplicate = match seen.insert(crate::runtime::value_marker(key), key) {
                Some(Value::Host(first)) => match key {
                    Value::Host(second) => first.same_object(second) == Some(true),
                    _ => true,
                },
                Some(_) => true,
                None => false,
            };
            if of && kind != "list" && duplicate {
                let what = if kind == "map" { "key" } else { "element" };
                let text = crate::runtime::value_text(key);
                return Some(Err(throw(
                    "java/lang/IllegalArgumentException",
                    Some(format!("duplicate {what}: {text}")),
                )));
            }
        }
        let made = self.unmodifiable_from(&r.owner, &r.name, kind, args.to_vec());
        if r.name.starts_with("empty")
            && let Some(marker) = expect_ref(&made)
        {
            self.empty_collections.insert(marker.clone());
        }
        if r.owner == "java/util/List" {
            self.mark_jdk_list_of(&made);
        }
        Some(Ok(made))
    }

    /// Remember a JDK `List12`/`ListN` (`List.of`, `List.copyOf`): its
    /// `indexOf`/`lastIndexOf`/`contains` start with
    /// `Objects.requireNonNull(o)` (`list_equality.rs`).
    fn mark_jdk_list_of(&mut self, list: &Value) {
        if let Some(marker) = expect_ref(list) {
            self.jdk_list_of.insert(marker.clone());
        }
    }

    /// The elements a view reads: its source's current ones.
    pub(crate) fn view_values(&self, marker: &str) -> Option<Vec<Value>> {
        let source = self.unmodifiable_collections.get(marker)?.as_ref()?;
        let source = crate::runtime::jar_object::stored_value(source);
        self.mutable_values(&source)
    }

    // JDK 25 AbstractCollection, AbstractList and AbstractSet inspect their
    // operands at different points. Only classify the concrete destinations
    // whose implementations we know. This runs before the generic UOE route.
    pub(crate) fn immutable_player_bulk(
        &mut self,
        r: &MethodRef,
        marker: &str,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (index, source) = match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("addAll" | "removeAll" | "retainAll", "(Ljava/util/Collection;)Z", [source]) => {
                (None, source)
            }
            ("addAll", "(ILjava/util/Collection;)Z", [Value::Int(index), source]) => {
                (Some(*index), source)
            }
            _ => return None,
        };
        if !crate::runtime::server_views::player_list(source)
            || !crate::runtime::is_collection_owner(&r.owner)
            || crate::runtime::is_map_owner(&r.owner)
        {
            return None;
        }
        let unsupported = || Err(throw("java/lang/UnsupportedOperationException", None));
        let class = crate::runtime::jar_object::collection_class(marker);
        // A synchronized list delegates to its backing list. Guava's
        // final methods throw even before an invalid index or retired
        // source can be observed.
        if guava_list(crate::runtime::jar_object::collection_class(
            self.synchronized_target(marker),
        )) {
            return Some(unsupported());
        }
        let is_set = match class {
            "java/util/ImmutableCollections$List12"
            | "java/util/ImmutableCollections$ListN"
            | "java/util/ImmutableCollections$SubList"
            | "java/util/ImmutableCollections$Set12"
            | "java/util/ImmutableCollections$SetN"
            | "java/util/Collections$UnmodifiableCollection"
            | "java/util/Collections$UnmodifiableList"
            | "java/util/Collections$UnmodifiableRandomAccessList"
            | "java/util/Collections$UnmodifiableSet"
            | "com/google/common/collect/RegularImmutableSet"
            | "com/google/common/collect/SingletonImmutableSet" => return Some(unsupported()),
            // Empty ranges of emptyList and singletonList still check
            // insertion indices and source size. Arrays.asList can produce
            // the same range class, so require an immutable destination.
            "java/util/AbstractList$RandomAccessSubList"
                if self.unmodifiable_collections.contains_key(marker)
                    && self
                        .mutable_collections
                        .get(marker)
                        .is_some_and(Vec::is_empty) =>
            {
                false
            }
            "java/util/Collections$EmptyList"
            | "java/util/Collections$SingletonList"
            | "java/util/Collections$CopiesList" => false,
            "java/util/Collections$EmptySet" | "java/util/Collections$SingletonSet" => true,
            _ => return None,
        };
        // A CopiesList stores a single repeated value even when its full
        // expansion exceeds the runtime's materialization budget.
        let (size, element) = if let Some((count, value)) = self.repeated_collections.get(marker) {
            (*count, Some(value))
        } else {
            let row = self.mutable_collections.get(marker)?;
            (row.len(), row.first())
        };
        let add = r.name == "addAll";
        let remove = r.name == "removeAll";
        if let Some(index) = index
            && (index < 0 || index as usize > size)
        {
            return Some(Err(throw(
                "java/lang/IndexOutOfBoundsException",
                Some(format!("Index: {index}, Size: {size}")),
            )));
        }
        // AbstractSet.removeAll compares both sizes even for an empty set.
        if size == 0 && !add && !(is_set && remove) {
            return Some(Ok(Value::Int(0)));
        }
        let Some(rows) = self.server_collection_contents(source) else {
            return Some(self.unknown_host_call(r));
        };
        let mutates = if add {
            !rows.is_empty()
        } else if size == 0 {
            false
        } else {
            let found = match element? {
                _ if rows.is_empty() => false,
                Value::Ref(_) => false, // null and strings cannot equal players
                Value::Host(needle) if needle.kind() == crate::runtime::HostKind::GameEntity => {
                    let mut found = false;
                    for candidate in rows.iter() {
                        let Value::Host(player) = candidate else {
                            return Some(self.unknown_host_call(r));
                        };
                        // Respawning replaces the object but preserves the
                        // entity id used by Entity.equals.
                        match crate::runtime::game_object::entity_equals(needle.key(), player.key()) {
                            Some(true) => {
                                found = true;
                                break;
                            }
                            Some(false) => (),
                            None => return Some(self.unknown_host_call(r)),
                        }
                    }
                    found
                }
                _ => return Some(self.unknown_host_call(r)),
            };
            found == remove
        };
        Some(if mutates {
            unsupported()
        } else {
            Ok(Value::Int(0))
        })
    }

    /// A collection member this module answers first: a mutator on an
    /// unmodifiable collection throws, and `equals` compares contents.
    pub(crate) fn unmodifiable_member(
        &mut self,
        r: &MethodRef,
        marker: &str,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let class = crate::runtime::jar_object::collection_class(marker);
        if let Some(answer) = self.immutable_player_bulk(r, marker, args) {
            return Some(answer);
        }
        let repeated = self.repeated_collections.get(marker).cloned();
        let repeated_size = repeated.as_ref().map(|(size, _)| *size);
        let owned_by_this_model = matches!(
            class,
            "java/util/ImmutableCollections$List12"
                | "java/util/ImmutableCollections$ListN"
                | "java/util/ImmutableCollections$SubList"
                | "java/util/ImmutableCollections$Set12"
                | "java/util/ImmutableCollections$SetN"
                | "java/util/ImmutableCollections$Map1"
                | "java/util/ImmutableCollections$MapN"
                | "java/util/Collections$EmptyList"
                | "java/util/Collections$SingletonList"
                | "java/util/Collections$CopiesList"
                | "java/util/Collections$EmptySet"
                | "java/util/Collections$SingletonSet"
                | "java/util/Collections$EmptyMap"
                | "java/util/Collections$SingletonMap"
                | "java/util/Collections$UnmodifiableCollection"
                | "java/util/Collections$UnmodifiableList"
                | "java/util/Collections$UnmodifiableRandomAccessList"
                | "java/util/Collections$UnmodifiableSet"
                | "java/util/Collections$UnmodifiableMap"
                | "com/google/common/collect/RegularImmutableList"
                | "com/google/common/collect/SingletonImmutableList"
                | "com/google/common/collect/ImmutableList$SubList"
                | "com/google/common/collect/RegularImmutableSet"
                | "com/google/common/collect/SingletonImmutableSet"
        ) || self.unmodifiable_collections.contains_key(marker)
            || self.empty_collections.contains(marker);
        if !owned_by_this_model {
            return None;
        }
        if class.contains("SubList")
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
            && matches!(r.name.as_str(), "set" | "remove")
            && (r.name != "remove" || r.descriptor == "(I)Ljava/lang/Object;")
        {
            let index = args
                .first()
                .and_then(|value| match value {
                    Value::Int(index) => Some(*index),
                    _ => None,
                })
                .unwrap_or(0);
            return Some(Err(throw(
                "java/lang/IndexOutOfBoundsException",
                Some(format!("Index {index} out of bounds for length 0")),
            )));
        }
        if class == "java/util/AbstractList$RandomAccessSubList"
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
            && matches!(r.name.as_str(), "set" | "remove")
            && (r.name != "remove" || r.descriptor == "(I)Ljava/lang/Object;")
        {
            return Some(self.unknown_host_call(r));
        }
        // These classes inherit AbstractCollection's bulk methods. They only
        // throw if the iterator actually tries to remove an element; the
        // differential fixture's absent/retained values therefore return
        // false and must reach the JDK skeleton default.
        if matches!(
            class,
            "java/util/Collections$SingletonList" | "java/util/Collections$CopiesList"
        ) && matches!(r.name.as_str(), "removeAll" | "retainAll")
        {
            return None;
        }
        if class == "java/util/Collections$CopiesList" && r.name == "removeIf" {
            return None;
        }
        // `SingletonList.remove(Object)` and `CopiesList.remove(Object)` are
        // inherited from `AbstractCollection`: an absent element is reported
        // as false before the immutable list's mutator refusal is reached.
        // A present element still attempts the write and throws UOE.
        if matches!(
            class,
            "java/util/Collections$SingletonList" | "java/util/Collections$CopiesList"
        ) && r.name == "remove"
            && r.descriptor == "(Ljava/lang/Object;)Z"
        {
            let wanted = args.first()?;
            let wanted = crate::runtime::value_marker(wanted);
            let present = repeated.as_ref().map_or_else(
                || {
                    self.mutable_collections.get(marker).is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| crate::runtime::value_marker(value) == wanted)
                    })
                },
                |(_, value)| crate::runtime::value_marker(value) == wanted,
            );
            return Some(if present {
                Err(throw("java/lang/UnsupportedOperationException", None))
            } else {
                Ok(Value::Int(0))
            });
        }
        // SingletonList overrides sort as a no-op.  CopiesList has the same
        // result when empty because its iterator has no elements to set.
        if r.name == "sort"
            && (class == "java/util/Collections$SingletonList"
                || (class == "java/util/Collections$CopiesList"
                    && repeated_size
                        .or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                        == Some(0)))
        {
            return Some(Ok(Value::Void));
        }
        // `nCopies(0, x)` inherits the empty-list default operations.  The
        // iterator has no elements to set or replace, so these are no-ops.
        if class == "java/util/Collections$CopiesList"
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
            && matches!(
                r.name.as_str(),
                "clear" | "replaceAll" | "removeIf" | "removeAll" | "retainAll"
            )
        {
            return Some(Ok(
                if r.name == "replaceAll" || r.descriptor.ends_with(")V") {
                    Value::Void
                } else {
                    Value::Int(0)
                },
            ));
        }
        if r.name == "get" && r.descriptor == "(I)Ljava/lang/Object;" {
            let index = match args.first() {
                Some(Value::Int(index)) => *index,
                _ => 0,
            };
            let size = repeated_size
                .or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                .unwrap_or(0);
            if index < 0 || index >= size as i32 {
                let (class, message) = match class {
                    "java/util/ImmutableCollections$ListN" => (
                        "java/lang/ArrayIndexOutOfBoundsException",
                        format!("Index {index} out of bounds for length {size}"),
                    ),
                    "java/util/ImmutableCollections$List12" => (
                        "java/lang/IndexOutOfBoundsException",
                        format!("Index: {index} Size: {size}"),
                    ),
                    "java/util/Collections$SingletonList" => (
                        "java/lang/IndexOutOfBoundsException",
                        format!("Index: {index}, Size: {size}"),
                    ),
                    "java/util/Collections$EmptyList" => (
                        "java/lang/IndexOutOfBoundsException",
                        format!("Index: {index}"),
                    ),
                    _ => ("", String::new()),
                };
                if !class.is_empty() {
                    return Some(Err(throw(class, Some(message))));
                }
            }
        }
        // Empty AbstractList sub-lists inherit the root's range behavior:
        // adding is refused, while searches/removal/clear/sort do no work.
        if class == "java/util/AbstractList$RandomAccessSubList"
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
        {
            let null_argument = matches!(args.first(), Some(Value::Ref(None)));
            return match r.name.as_str() {
                "add" | "addAll" => {
                    Some(Err(throw("java/lang/UnsupportedOperationException", None)))
                }
                "remove" if r.descriptor.starts_with("(Ljava/lang/Object;") => {
                    Some(Ok(Value::Int(0)))
                }
                "set" | "remove" => Some(self.unknown_host_call(r)),
                "clear" | "sort" => Some(Ok(Value::Void)),
                "removeAll" | "retainAll" | "removeIf" | "replaceAll" if null_argument => {
                    Some(Err(throw("java/lang/NullPointerException", None)))
                }
                "removeAll" | "retainAll" | "removeIf" | "replaceAll" => {
                    Some(Ok(if r.descriptor.ends_with(")Z") {
                        Value::Int(0)
                    } else {
                        Value::Void
                    }))
                }
                _ => None,
            };
        }
        // An empty sub-list of `nCopies` is still immutable.  Its indexed
        // mutators check the root's unsupported operation before applying the
        // sub-list's range check, so index 0 gets UOE rather than IOOBE.
        if (class == "java/util/ImmutableCollections$SubList"
            || class == "java/util/Collections$CopiesList")
            && self.unmodifiable_collections.contains_key(marker)
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
            && matches!(r.name.as_str(), "set" | "add" | "remove")
            && (r.name != "remove" || r.descriptor == "(I)Ljava/lang/Object;")
        {
            return Some(Err(throw("java/lang/UnsupportedOperationException", None)));
        }
        if class == "java/util/AbstractList$RandomAccessSubList"
            && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                == Some(0)
            && matches!(r.name.as_str(), "set" | "remove")
            && (r.name != "remove" || r.descriptor == "(I)Ljava/lang/Object;")
        {
            // SingletonList/EmptyList use AbstractList.SubList. Its indexed
            // set/remove range check runs before the immutable root write.
            let index = match args.first() {
                Some(Value::Int(index)) => *index,
                _ => 0,
            };
            return Some(Err(throw(
                "java/lang/IndexOutOfBoundsException",
                Some(format!("Index {index} out of bounds for length 0")),
            )));
        }
        if MUTATORS.contains(&r.name.as_str())
            && self.empty_collections.contains(marker)
            && let Some(answer) = empty_collection_member(r, args)
        {
            return Some(answer);
        }
        if MUTATORS.contains(&r.name.as_str()) && self.unmodifiable_collections.contains_key(marker)
        {
            if self.is_map_of_abstract_remove_if(r, marker) {
                return None;
            }
            if class.contains("SubList")
                && repeated_size.or_else(|| self.mutable_collections.get(marker).map(Vec::len))
                    == Some(0)
                && matches!(r.name.as_str(), "set" | "remove")
            {
                return Some(self.unknown_host_call(r));
            }
            return Some(Err(throw("java/lang/UnsupportedOperationException", None)));
        }
        if (r.name.as_str(), r.descriptor.as_str()) != ("equals", "(Ljava/lang/Object;)Z") {
            // `ImmutableCollections.ListN.get` indexes its backing array
            // directly.  Java 25 therefore exposes AIOOBE for the empty
            // `List.of()` instance, with the array's standard message.
            if class == "java/util/ImmutableCollections$ListN"
                && r.name == "get"
                && r.descriptor == "(I)Ljava/lang/Object;"
                && self
                    .mutable_collections
                    .get(marker)
                    .is_some_and(Vec::is_empty)
            {
                let index = match args.first() {
                    Some(Value::Int(index)) => *index,
                    _ => 0,
                };
                return Some(Err(throw(
                    "java/lang/ArrayIndexOutOfBoundsException",
                    Some(format!("Index {index} out of bounds for length 0")),
                )));
            }
            return None;
        }
        // Fabric's metadata uses `Collections.unmodifiableCollection`, whose
        // wrapper inherits Object.equals/hashCode rather than a collection
        // contract. It delegates only toString and iteration.
        if crate::runtime::jar_object::collection_class(marker)
            == "java/util/Collections$UnmodifiableCollection"
        {
            return Some(Ok(Value::Int(i32::from(crate::runtime::object_methods::identical(
                &crate::runtime::jar_object::collection(marker.to_owned()),
                args.first()?,
            )))));
        }
        None
    }

    /// `Map.of` (`Map1`/`MapN`) `keySet()`/`values()` inherit `AbstractMap`'s
    /// views and `Collection.removeIf` (`requireNonNull`, then `Iterator.remove()`
    /// throws `UOE("remove")` only when the predicate matches); leave `removeIf`
    /// to `map_compute.rs::remove_if_on_map_source`.
    #[inline(never)]
    fn is_map_of_abstract_remove_if(&self, r: &MethodRef, marker: &str) -> bool {
        r.name == "removeIf"
            && crate::runtime::Host::view_copy_kind(self, marker).as_deref() != Some("entrySet")
            && crate::runtime::Host::view_copy_source(self, marker).is_some_and(|source| {
                matches!(
                    crate::runtime::jar_object::collection_class(&source),
                    "java/util/ImmutableCollections$Map1" | "java/util/ImmutableCollections$MapN"
                )
            })
    }
}

/// `Collections.emptyList()`/`emptySet()`/`emptyMap()` mutators that JDK 25
/// does not refuse: `replaceAll`/`removeIf` only check their argument
/// (`removeIf` answers `false`), `sort` does nothing, and the members
/// inherited from `AbstractCollection`/`AbstractList`/`AbstractMap` that
/// walk the (empty) collection (`remove`, `removeAll`, `retainAll`,
/// `clear`, adding nothing) find nothing to do. `None`: the member refuses.
fn empty_collection_member(r: &MethodRef, args: &[Value]) -> Option<Result<Value, NativeError>> {
    let nothing = || -> Value {
        if r.descriptor.ends_with(")Z") {
            Value::Int(0)
        } else if r.descriptor.ends_with(")V") {
            Value::Void
        } else {
            Value::Ref(None)
        }
    };
    let null_argument = matches!(args.first(), Some(Value::Ref(None)));
    match r.name.as_str() {
        "replaceAll" | "removeIf" | "removeAll" | "retainAll" if null_argument => {
            Some(Err(throw("java/lang/NullPointerException", None)))
        }
        "replaceAll" | "removeIf" | "sort" | "clear" | "removeAll" | "retainAll" => {
            Some(Ok(nothing()))
        }
        // `remove(Object)`: a walk that finds nothing. `List.remove(int)`
        // is `AbstractList`'s refusal.
        "remove" if r.descriptor.starts_with("(Ljava/lang/Object;") => Some(Ok(nothing())),
        _ => None,
    }
}
