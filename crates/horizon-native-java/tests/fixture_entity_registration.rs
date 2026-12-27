//! Captured Java 25 / real 26.3 server-game oracle rows for entity registration.
#[test]
fn captured_real_263_java25_rows_are_stable() {
    let captured = include_str!("fixtures/entity_registration/java25.txt");
    let rows: Vec<&str> = captured.lines().collect();
    assert_eq!(rows.len(), 14);
    assert!(rows.contains(&"serial=true,false"));
    assert!(rows.contains(&"base=0"));
    assert!(rows.contains(&"sub=1"));
    assert!(rows.contains(&"base2=1"));
    assert!(rows.contains(&"sibling=0"));
    assert!(
        rows.iter()
            .any(|r| r.starts_with("overflow=Data value id is too big with 255!"))
    );
    assert!(rows.contains(&"cat=CREATURE,creature,C,10,true,true,128,32,CREATURE"));
    assert!(rows.contains(&"cat=MISC,misc,MI,-1,true,true,128,32,MISC"));
}

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{StdHost, Value};
#[test]
fn probe_rows_match_java25_capture() {
    let probe: &'static str = Box::leak(
        format!(
            "package demo;\n{}",
            include_str!("fixtures/entity_registration/Probe.java")
        )
        .into_boxed_str(),
    );
    let sources = [
        ("demo/Probe.java", probe),
        (
            "net/minecraft/SharedConstants.java",
            include_str!("fixtures/entity_registration/stubs/net/minecraft/SharedConstants.java"),
        ),
        (
            "net/minecraft/server/Bootstrap.java",
            include_str!("fixtures/entity_registration/stubs/net/minecraft/server/Bootstrap.java"),
        ),
        (
            "net/minecraft/network/RegistryFriendlyByteBuf.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/RegistryFriendlyByteBuf.java"
            ),
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/codec/StreamCodec.java"
            ),
        ),
        (
            "net/minecraft/network/syncher/EntityDataSerializer.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/syncher/EntityDataSerializer.java"
            ),
        ),
        (
            "net/minecraft/network/syncher/EntityDataAccessor.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/syncher/EntityDataAccessor.java"
            ),
        ),
        (
            "net/minecraft/network/syncher/SyncedDataHolder.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/syncher/SyncedDataHolder.java"
            ),
        ),
        (
            "net/minecraft/network/syncher/SynchedEntityData.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/syncher/SynchedEntityData.java"
            ),
        ),
        (
            "net/minecraft/network/syncher/EntityDataSerializers.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/network/syncher/EntityDataSerializers.java"
            ),
        ),
        (
            "net/minecraft/world/entity/MobCategory.java",
            include_str!(
                "fixtures/entity_registration/stubs/net/minecraft/world/entity/MobCategory.java"
            ),
        ),
    ];
    let f = javac_fixture::Fixture::build("entity-registration", &sources);
    let mut h = f.jar.seed_host(StdHost::new());
    let v = f
        .jar
        .invoke_method("demo/Probe", "rows", "()Ljava/lang/String;", None, &mut h)
        .unwrap_or_else(|e| {
            panic!(
                "{e:?}; unknown_count={}; unknown={:?}",
                h.unknown_host_call_count(),
                h.unknown_host_calls()
            )
        });
    eprintln!(
        "unknown_count={} unknown={:?}",
        h.unknown_host_call_count(),
        h.unknown_host_calls()
    );
    assert_eq!(h.unknown_host_call_count(), 1);
    assert_eq!(
        h.unknown_host_calls()[0].0,
        "net/minecraft/network/syncher/EntityDataSerializer#equals(Ljava/lang/Object;)Z"
    );
    let Value::Ref(Some(s)) = v else {
        panic!("{v:?}")
    };
    assert_eq!(s, include_str!("fixtures/entity_registration/java25.txt"));
}

#[test]
fn mob_category_values_require_an_unmodified_enum() {
    use horizon_native_java::{
        GameMixins, LaunchMixinDecisions, NativeError, Selection, entity_builder::MOB_CATEGORY,
    };

    // Only the caller ships. A fresh array must contain the same objects as getstatic.
    let fixture = javac_fixture::Fixture::build(
        "mob-category-values",
        &[
            (
                "demo/Probe.java",
                r#"package demo;
import net.minecraft.world.entity.MobCategory;
public class Probe {
    public static int length() { return MobCategory.values().length; }
    public static int all() { return java.util.EnumSet.allOf(MobCategory.class).size(); }
    public static int identity() {
        MobCategory[] a = MobCategory.values();
        return a[1] == MobCategory.CREATURE && a[7] == MobCategory.MISC && a != MobCategory.values() ? 1 : 0;
    }
    public static int indirect() {
        java.util.function.Supplier<MobCategory[]> ref = MobCategory::values;
        return MobCategory.class.getEnumConstants()[7] == ref.get()[7] ? 1 : 0;
    }
    public static int direction() { return net.minecraft.core.Direction.values().length; }
}"#,
            ),
            (
                "net/minecraft/world/entity/MobCategory.java",
                include_str!(
                    "fixtures/entity_registration/stubs/net/minecraft/world/entity/MobCategory.java"
                ),
            ),
            (
                "net/minecraft/core/Direction.java",
                include_str!("fixtures/enumset_outside_jar/net/minecraft/core/Direction.java"),
            ),
        ],
    );
    let absent = fixture.jar.seed_host(StdHost::new());
    let mut empty = absent.clone();
    empty.set_launch_mixin_decisions(LaunchMixinDecisions::default());
    empty.install_game_mixins(GameMixins::Selected(Default::default()));
    let mut pending = absent.clone();
    pending.install_game_mixins(GameMixins::Pending);
    let mut incomplete = empty.clone();
    let mut selection = Selection::default();
    selection.mark_incomplete(&[MOB_CATEGORY.to_owned()].into());
    incomplete.install_game_mixins(GameMixins::Selected(selection.into()));

    // A certain, selected edit can extend $VALUES. No proof of its effects is available.
    let mut extended = absent.clone();
    let mixin = "test/ExtendCategories";
    extended.set_launch_mixin_decisions(
        LaunchMixinDecisions::parse(&[format!("{mixin}\t1\t{MOB_CATEGORY}")]).unwrap(),
    );
    let selected = [(mixin.to_owned(), [MOB_CATEGORY.to_owned()].into())].into();
    extended.install_game_mixins(GameMixins::Selected(
        Selection::build(&selected, vec![], &|_| None).into(),
    ));
    assert_eq!(extended.entity_mixins(MOB_CATEGORY).unwrap().len(), 1);

    let values =
        "net/minecraft/world/entity/MobCategory#values()[Lnet/minecraft/world/entity/MobCategory;";
    let all = "java/util/EnumSet#allOf(Ljava/lang/Class;)Ljava/util/EnumSet;";
    for (case, host, exact) in [
        ("absent", absent, true),
        ("empty", empty, true),
        ("extended", extended, false),
        ("pending", pending, false),
        ("incomplete", incomplete, false),
    ] {
        for (method, expected, source) in [
            ("length", 8, values),
            ("all", 8, all),
            ("identity", 1, values),
            ("indirect", 1, values),
            ("direction", 6, ""),
        ] {
            let mut probe = host.clone();
            let result = fixture
                .jar
                .invoke_method("demo/Probe", method, "()I", None, &mut probe);
            if exact || source.is_empty() {
                assert_eq!(result.unwrap(), Value::Int(expected), "{case}/{method}");
                assert!(probe.unknown_host_calls().is_empty(), "{case}/{method}");
            } else {
                let Err(NativeError::UnknownValueUsed { call }) = result else {
                    panic!("{case}/{method}: {result:?}");
                };
                assert_eq!(
                    format!("{}#{}{}", call.owner, call.name, call.descriptor),
                    source
                );
                assert_eq!(
                    probe.unknown_host_calls(),
                    [(source.to_owned(), 1)],
                    "{case}/{method}"
                );
            }
        }
    }
}

#[test]
fn a_bundled_mob_category_cannot_supply_a_declined_universe() {
    use horizon_native_java::{
        GameMixins, LaunchMixinDecisions, NativeError, Selection, entity_builder::MOB_CATEGORY,
    };

    // Package an empty compile-time stub alongside the caller. Its own values()
    // must not replace the game's constants, even on indirect calls.
    let f = javac_fixture::Fixture::build_every_package(
        "mob-category-bundled",
        &[
            (
                "demo/Probe.java",
                r#"package demo;
import net.minecraft.world.entity.MobCategory;
public class Probe {
    enum Local { A, B }
    public static int local() { return java.util.EnumSet.allOf(Local.class).size(); }
    public static int other() { return net.minecraft.world.entity.Other.values().length; }
    public static int overload() { return MobCategory.values(1).length; }
    public static int length() { return MobCategory.values().length; }
    public static int reflect() { return MobCategory.class.getEnumConstants().length; }
    public static int reference() {
        java.util.function.Supplier<MobCategory[]> s = MobCategory::values;
        return s.get().length;
    }
    public static int all() { return java.util.EnumSet.allOf(MobCategory.class).size(); }
    public static int none() { return java.util.EnumSet.noneOf(MobCategory.class).size(); }
    public static int map() { return new java.util.EnumMap<MobCategory,Integer>(MobCategory.class).size(); }
    public static int named() { MobCategory.valueOf("MISC"); return 1; }
}"#,
            ),
            (
                "net/minecraft/world/entity/MobCategory.java",
                "package net.minecraft.world.entity; public enum MobCategory { ; public static MobCategory[] values(int n) { return values(); } }",
            ),
            (
                "net/minecraft/world/entity/Other.java",
                "package net.minecraft.world.entity; public enum Other { A, B, C }",
            ),
        ],
    );

    // The same primary class still belongs to a host without a game model.
    let mut plain = horizon_native_java::NullHost;
    assert_eq!(
        f.jar
            .invoke_method("demo/Probe", "length", "()I", None, &mut plain)
            .unwrap(),
        Value::Int(0)
    );

    let absent = f.jar.seed_host(StdHost::new());
    let mut pending = absent.clone();
    pending.install_game_mixins(GameMixins::Pending);
    let mut incomplete = absent.clone();
    incomplete.set_launch_mixin_decisions(LaunchMixinDecisions::default());
    let mut selection = Selection::default();
    selection.mark_incomplete(&[MOB_CATEGORY.to_owned()].into());
    incomplete.install_game_mixins(GameMixins::Selected(selection.into()));
    let mut edited = absent.clone();
    let mixin = "demo/Edit";
    edited.set_launch_mixin_decisions(
        LaunchMixinDecisions::parse(&[format!("{mixin}\t1\t{MOB_CATEGORY}")]).unwrap(),
    );
    let selected = [(mixin.to_owned(), [MOB_CATEGORY.to_owned()].into())].into();
    edited.install_game_mixins(GameMixins::Selected(
        Selection::build(&selected, vec![], &|_| None).into(),
    ));
    for (case, host, exact) in [
        ("absent", absent, true),
        ("pending", pending, false),
        ("edited", edited, false),
        ("incomplete", incomplete, false),
    ] {
        for (method, expected, member) in [
            ("local", 2, ""),
            ("other", 3, ""),
            ("overload", 0, "MobCategory#values(I)"),
            ("length", 8, "MobCategory#values("),
            ("reference", 8, "MobCategory#values("),
            ("reflect", 8, "MobCategory#values("),
            ("all", 8, "EnumSet#allOf("),
            ("none", 0, "EnumSet#noneOf("),
            ("map", 0, "EnumMap#<init>("),
            // Name lookup remains unsupported even without edits.
            ("named", 1, "MobCategory#valueOf("),
        ] {
            let mut probe = host.clone();
            let result = f
                .jar
                .invoke_method("demo/Probe", method, "()I", None, &mut probe);
            let calls = probe.unknown_host_calls();
            if member.is_empty() || (exact && !matches!(method, "named" | "overload")) {
                assert_eq!(result.unwrap(), Value::Int(expected), "{case}/{method}");
                assert!(calls.is_empty(), "{case}/{method}: {calls:?}");
            } else {
                assert!(
                    calls.iter().any(|(sig, n)| sig.contains(member) && *n == 1),
                    "{case}/{method}: {result:?} {calls:?}"
                );
                if method == "map" {
                    assert!(
                        calls
                            .iter()
                            .any(|(sig, n)| sig == "java/util/EnumMap#size()I" && *n == 1)
                    );
                    assert_eq!(calls.len(), 2);
                } else {
                    assert_eq!(calls.len(), 1, "{case}/{method}: {calls:?}");
                    if method == "named" {
                        assert_eq!(result.unwrap(), Value::Int(expected));
                    } else {
                        assert!(
                            matches!(result, Err(NativeError::UnknownValueUsed { .. })),
                            "{case}/{method}: {result:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn bundled_mob_category_uses_one_host_inventory_and_accounts_for_unknown_calls() {
    use horizon_native_java::{
        GameMixins, Host, HostKind, NativeError, entity_builder::MOB_CATEGORY,
    };

    let f = javac_fixture::Fixture::build_every_package(
        "mob-category-populated",
        &[
            (
                "demo/Probe.java",
                r#"package demo;
import java.util.*;
import java.util.function.*;
import net.minecraft.world.entity.MobCategory;
public class Probe {
    static List<String> reachable = new ArrayList<>();
    public static int identity() {
        MobCategory misc = MobCategory.MISC;
        MobCategory[] reflected = MobCategory.class.getEnumConstants();
        Supplier<MobCategory[]> ref = MobCategory::values;
        MobCategory[] direct = MobCategory.values();
        return reflected[7] == misc && direct[7] == misc && ref.get()[7] == misc
            && reflected != direct && direct != ref.get() && misc.getName().equals("misc") ? 1 : 0;
    }
    public static int types() throws Exception {
        Class<?> type = Class.forName("net.minecraft.world.entity.MobCategory");
        Object misc = type.getEnumConstants()[7];
        return type == MobCategory.class && type.isEnum() && type.getSuperclass() == Enum.class
            && Enum.class.isAssignableFrom(type) && Enum.class.isInstance(misc)
            && misc instanceof Enum && ((Enum<?>) misc).ordinal() == 7
            && MobCategory.MISC.ordinal() == 7 && MobCategory.MISC.getDeclaringClass() == type ? 1 : 0;
    }
    public static int ordinal() { Enum<?> misc = MobCategory.MISC; return misc.ordinal(); }
    public static int collections() {
        EnumMap<MobCategory, String> map = new EnumMap<>(MobCategory.class);
        map.put(MobCategory.MISC, "ok");
        MobCategory misc = MobCategory.values()[7];
        return map.containsKey(misc) && EnumSet.of(MobCategory.MISC).contains(misc) ? 1 : 0;
    }
    public static int reference() {
        Supplier<MobCategory[]> ref = MobCategory::values;
        ref.get();
        return reachable.size();
    }
    public static int reflect() { MobCategory.class.getEnumConstants(); return reachable.size(); }
    public static int direct() { MobCategory.values(); return reachable.size(); }
    public static int named() { MobCategory.valueOf("MISC"); return reachable.size(); }
    public static int namedRef() {
        Function<String, MobCategory> ref = MobCategory::valueOf;
        ref.apply("MISC");
        return reachable.size();
    }
    public static int lookup() { return Enum.valueOf(MobCategory.class, "MISC") == MobCategory.MISC ? 1 : 0; }
    public static int one() { return EnumSet.of(MobCategory.MISC).size(); }
}"#,
            ),
            (
                "net/minecraft/world/entity/MobCategory.java",
                include_str!(
                    "fixtures/entity_registration/stubs/net/minecraft/world/entity/MobCategory.java"
                ),
            ),
        ],
    );
    let base = f.jar.seed_host(StdHost::new());
    let invoke =
        |method, host: &mut StdHost| f.jar.invoke_method("demo/Probe", method, "()I", None, host);
    for method in ["identity", "types", "collections", "one"] {
        let mut host = base.clone();
        assert_eq!(
            invoke(method, &mut host).unwrap(),
            Value::Int(1),
            "{method}"
        );
        assert!(host.unknown_host_calls().is_empty(), "{method}");
    }

    // Even a successful reference to a game member must notify the hook guard.
    let mut hooked = base.clone();
    hooked.enforce_game_mixin_hooks();
    assert_eq!(invoke("reference", &mut hooked).unwrap(), Value::Int(0));
    assert!(hooked.unknown_host_calls().is_empty());
    assert!(hooked.defer_file_epoch_past_selection(false));
    let (cause, _) = hooked.deferred_file_epoch().unwrap();
    assert_eq!(
        (cause.owner.as_str(), cause.name.as_str()),
        (MOB_CATEGORY, "values")
    );

    let mut pending = base.clone();
    pending.install_game_mixins(GameMixins::Pending);
    // Discarding an opaque result does not undo the call's effects. Name
    // lookup is unsupported even with the vanilla inventory.
    for (method, initial, member) in [
        ("direct", &pending, "values"),
        ("reference", &pending, "values"),
        ("reflect", &pending, "values"),
        ("named", &base, "valueOf"),
        ("namedRef", &base, "valueOf"),
    ] {
        let mut host = initial.clone();
        invoke(method, &mut host).unwrap();
        assert!(host.defer_file_epoch_past_selection(false), "{method}");
        let (cause, _) = host.deferred_file_epoch().unwrap();
        assert_eq!(
            (cause.owner.as_str(), cause.name.as_str()),
            (MOB_CATEGORY, member),
            "{method}"
        );
        assert_eq!(
            host.unknown_host_calls(),
            [
                ("java/util/List#size()I".to_owned(), 1),
                (format!("{MOB_CATEGORY}#{member}{}", cause.descriptor), 1),
            ],
            "{method}"
        );
    }
    for (method, owner, name) in [
        ("lookup", "java/lang/Enum", "valueOf"),
        ("one", "java/util/EnumSet", "of"),
    ] {
        let mut host = pending.clone();
        let result = invoke(method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.owner == owner && call.name == name),
            "{method}: {result:?}"
        );
        assert_eq!(host.unknown_host_call_count(), 1, "{method}");
    }

    // A genuinely unknown inventory must also refuse under a strict host.
    for (method, name) in [
        ("direct", "values"),
        ("reference", "values"),
        ("reflect", "values"),
        ("ordinal", "ordinal"),
        ("named", "valueOf"),
    ] {
        let mut host = pending.clone().with_strict_unknown_host_calls();
        let result = invoke(method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownHostCall(call)) if call.name == name),
            "{method}: {result:?}"
        );
        assert_eq!(host.unknown_host_call_count(), 1, "{method}");
    }

    // The eighth constant can use the last available number, but the frame
    // must refuse on return. With one more number the result is a typed array.
    for left in [8, 9] {
        let mut host = base.clone();
        host.raise_allocation_floor(usize::MAX - left, 0);
        let result = f.jar.invoke_method(
            MOB_CATEGORY,
            "values",
            "()[Lnet/minecraft/world/entity/MobCategory;",
            None,
            &mut host,
        );
        if left == 8 {
            assert!(
                matches!(result, Err(NativeError::Metadata(ref message)) if message.contains("allocation numbers are exhausted")),
                "{result:?}"
            );
        } else {
            assert!(
                matches!(result, Ok(Value::Host(ref array)) if array.kind() == HostKind::Array && array.class() == Some("[Lnet/minecraft/world/entity/MobCategory;")),
                "{result:?}"
            );
        }
    }
}

const CATEGORY_STUB: (&str, &str) = (
    "net/minecraft/world/entity/MobCategory.java",
    include_str!("fixtures/entity_registration/stubs/net/minecraft/world/entity/MobCategory.java"),
);

/// Each method returns 1 on Java 25. The constants come from `values()`, so
/// this also compiles against an enum with no constants of its own.
const CATEGORY_TYPES: &str = r#"package demo;
import java.util.*;
import net.minecraft.world.entity.MobCategory;
@SuppressWarnings({"unchecked", "rawtypes"})
public class Types {
    enum Local { A }
    static boolean stores(Object[] a, Object v) {
        try { a[0] = v; return a[0] == v; }
        catch (ArrayStoreException e) {
            if (a[0] != null || !e.getMessage().equals(v.getClass().getName())) throw e;
            return false;
        }
    }
    static boolean casts(Class<?> type, Object v) {
        try { return type.cast(v) == v; } catch (ClassCastException e) { return false; }
    }
    public static int cast() {
        Object v = MobCategory.values()[7];
        try { String s = (String) v; return 0; } catch (ClassCastException e) { return 1; }
    }
    public static int store() {
        Object[] a = new String[1];
        try { a[0] = MobCategory.values()[7]; return 0; } catch (ArrayStoreException e) { return 1; }
    }
    public static int message() {
        Object v = MobCategory.values()[7];
        try { String s = (String) v; return 0; }
        catch (ClassCastException e) {
            return e.getMessage().equals("class net.minecraft.world.entity.MobCategory cannot be cast to class java.lang.String"
                + " (net.minecraft.world.entity.MobCategory is in unnamed module of loader 'app';"
                + " java.lang.String is in module java.base of loader 'bootstrap')") ? 1 : 0;
        }
    }
    public static int valid() {
        Object v = MobCategory.values()[7];
        Enum<?> e = (Enum<?>) v;
        Comparable<?> c = (Comparable<?>) v;
        java.io.Serializable s = (java.io.Serializable) v;
        MobCategory m = (MobCategory) v;
        return e == v && c == v && s == v && m == MobCategory.values()[7] && casts(Enum.class, v)
            && stores(new Enum[1], v) && stores(new Comparable[1], v)
            && stores(new MobCategory[1], v) && stores(new Object[1], v) ? 1 : 0;
    }
    /** No Mixin can give the enum another superclass. */
    public static int classes() {
        Object v = MobCategory.values()[7];
        try { Number n = (Number) v; return 0; } catch (ClassCastException e) {}
        try { Types t = (Types) v; return 0; } catch (ClassCastException e) {}
        try { int[] i = (int[]) v; return 0; } catch (ClassCastException e) {}
        try { Optional<?> o = (Optional<?>) v; return 0; } catch (ClassCastException e) {}
        return !casts(String.class, v) && !(v instanceof Number) && !(v instanceof Types)
            && !stores(new Number[1], v) && !stores(new Types[1], v) && !stores(new Local[1], v)
            && !stores(new String[1][], v) ? 1 : 0;
    }
    public static int interfaces() {
        Object v = MobCategory.values()[7];
        try { Runnable r = (Runnable) v; return 0; } catch (ClassCastException e) {}
        return !(v instanceof Runnable) && !casts(Runnable.class, v)
            && !stores(new Runnable[1], v) && !stores(new CharSequence[1], v) ? 1 : 0;
    }
    public static int copies() {
        Object[] all = {MobCategory.values()[7]};
        List<Object> list = new ArrayList<>(Arrays.asList(all));
        try { System.arraycopy(all, 0, new String[1], 0, 1); return 0; } catch (ArrayStoreException e) {}
        try { Arrays.copyOf(all, 1, String[].class); return 0; } catch (ArrayStoreException e) {}
        try { list.toArray(new String[0]); return 0; } catch (ArrayStoreException e) {}
        return list.toArray(new Enum[0])[0] == all[0] ? 1 : 0;
    }
    /** String data must not be decoded as booleans or class names. */
    public static int stringTarget() {
        for (Object v : new Object[] {"true", "false", "demo/Types"}) {
            try { MobCategory m = (MobCategory) v; return 0; }
            catch (ClassCastException e) {
                if (!e.getMessage().startsWith("class java.lang.String cannot be cast to class net.minecraft.world.entity.MobCategory")) return 0;
            }
            try { MobCategory.class.cast(v); return 0; }
            catch (ClassCastException e) {
                if (!e.getMessage().equals("Cannot cast java.lang.String to net.minecraft.world.entity.MobCategory")) return 0;
            }
        }
        return 1;
    }
    /** The enum as the target. Only its constants are members. */
    public static int target() {
        for (Object v : new Object[] {Local.A, new Types(), 7, "MISC", new ArrayList<Object>()}) {
            try { MobCategory m = (MobCategory) v; return 0; } catch (ClassCastException e) {}
            if (casts(MobCategory.class, v) || stores(new MobCategory[1], v)) return 0;
        }
        return (MobCategory) (Object) null == null && stores(new MobCategory[1], null) ? 1 : 0;
    }
    public static int controls() {
        Object local = Local.A, object = new Types();
        try { String s = (String) local; return 0; } catch (ClassCastException e) {}
        try { String s = (String) object; return 0; } catch (ClassCastException e) {}
        return (Enum<?>) local == Local.A && (Types) object == object
            && stores(new Enum[1], local) && stores(new Types[1], object)
            && !stores(new String[1], local) && !stores(new String[1], object)
            && !stores(new Enum[1], object) ? 1 : 0;
    }
}"#;

/// The same questions of a constant read from its field, which exists even
/// while the inventory cannot be trusted.
const CATEGORY_FIELDS: &str = r#"package demo;
import net.minecraft.world.entity.MobCategory;
public class Fields {
    public static int cast() {
        Object v = MobCategory.MISC;
        try { String s = (String) v; return 0; }
        catch (ClassCastException e) { return v == MobCategory.MISC ? 1 : 0; }
    }
    public static int store() {
        Object[] a = new String[1];
        try { a[0] = MobCategory.MISC; return 0; } catch (ArrayStoreException e) { return a[0] == null ? 1 : 0; }
    }
    public static int number() {
        Object v = MobCategory.MISC;
        try { Number n = (Number) v; return 0; } catch (ClassCastException e) {}
        try { Object[] a = new Number[1]; a[0] = v; return 0; }
        catch (ArrayStoreException e) { return 1; }
    }
    public static int valid() {
        Object v = MobCategory.MISC;
        Object[] a = new Enum[1], b = new MobCategory[1];
        a[0] = v;
        b[0] = v;
        return (Enum<?>) v == a[0] && (Comparable<?>) v == b[0] && (MobCategory) v == MobCategory.MISC ? 1 : 0;
    }
    public static int castRunnable() {
        Object v = MobCategory.MISC;
        try { Runnable r = (Runnable) v; return 0; } catch (ClassCastException e) { return 1; }
    }
    public static int storeRunnable() {
        Object[] a = new Runnable[1];
        try { a[0] = MobCategory.MISC; return 0; } catch (ArrayStoreException e) { return 1; }
    }
    public static int isRunnable() { Object v = MobCategory.MISC; return v instanceof Runnable ? 0 : 1; }
}"#;

#[test]
fn a_host_mob_category_keeps_its_type_without_a_class_file() {
    use horizon_native_java::{
        GameMixins, LaunchMixinDecisions, NativeError, Selection, entity_builder::MOB_CATEGORY,
    };
    use javac_fixture::Fixture;

    let types = ("demo/Types.java", CATEGORY_TYPES);
    let fields = ("demo/Fields.java", CATEGORY_FIELDS);
    let empty_stub = (
        CATEGORY_STUB.0,
        "package net.minecraft.world.entity; public enum MobCategory { ; }",
    );
    for (shape, fixture, has_fields) in [
        (
            "bundled",
            Fixture::build_every_package("category-type", &[types, fields, CATEGORY_STUB]),
            true,
        ),
        (
            "unbundled",
            Fixture::build("category-type", &[types, fields, CATEGORY_STUB]),
            true,
        ),
        (
            "empty",
            Fixture::build_every_package("category-type", &[types, empty_stub]),
            false,
        ),
        // A hidden multi-release copy does not make the type undecided.
        (
            "versioned",
            Fixture::build_with_lib(
                "category-type",
                &[types, fields, CATEGORY_STUB],
                &[
                    (
                        "META-INF/MANIFEST.MF",
                        b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n",
                    ),
                    (
                        "META-INF/versions/9/net/minecraft/world/entity/MobCategory.class",
                        b"",
                    ),
                ],
            ),
            true,
        ),
    ] {
        let absent = fixture.jar.seed_host(StdHost::new());
        let mut empty = absent.clone();
        empty.set_launch_mixin_decisions(LaunchMixinDecisions::default());
        empty.install_game_mixins(GameMixins::Selected(Default::default()));
        let mut pending = absent.clone();
        pending.install_game_mixins(GameMixins::Pending);
        let mut incomplete = empty.clone();
        let mut selection = Selection::default();
        selection.mark_incomplete(&[MOB_CATEGORY.to_owned()].into());
        incomplete.install_game_mixins(GameMixins::Selected(selection.into()));
        let mut edited = absent.clone();
        let mixin = "test/Edit";
        edited.set_launch_mixin_decisions(
            LaunchMixinDecisions::parse(&[format!("{mixin}\t1\t{MOB_CATEGORY}")]).unwrap(),
        );
        let selected = [(mixin.to_owned(), [MOB_CATEGORY.to_owned()].into())].into();
        edited.install_game_mixins(GameMixins::Selected(
            Selection::build(&selected, vec![], &|_| None).into(),
        ));

        for (state, host, exact) in [
            ("absent", absent, true),
            ("empty", empty, true),
            ("pending", pending, false),
            ("incomplete", incomplete, false),
            ("edited", edited, false),
        ] {
            let run = |class: &str, method: &str, mut host: StdHost| {
                let result = fixture
                    .jar
                    .invoke_method(class, method, "()I", None, &mut host);
                (result, host.unknown_host_calls())
            };
            for method in [
                "cast",
                "store",
                "message",
                "valid",
                "classes",
                "interfaces",
                "copies",
                "target",
                "stringTarget",
                "controls",
            ] {
                let case = format!("{shape}/{state}/Types.{method}");
                let (result, calls) = run("demo/Types", method, host.clone());
                if exact || matches!(method, "target" | "stringTarget" | "controls") {
                    assert_eq!(result.unwrap(), Value::Int(1), "{case}: {calls:?}");
                    assert!(calls.is_empty(), "{case}: {calls:?}");
                } else {
                    // The inventory itself is declined, as before.
                    assert!(
                        matches!(&result, Err(NativeError::UnknownValueUsed { call })
                            if call.owner == MOB_CATEGORY && call.name == "values"),
                        "{case}: {result:?}"
                    );
                    assert_eq!(calls.len(), 1, "{case}: {calls:?}");
                }
            }
            if !has_fields {
                continue;
            }
            // Nothing a Mixin can do changes the superclass chain.
            for method in ["cast", "store", "number", "valid"] {
                let case = format!("{shape}/{state}/Fields.{method}");
                let (result, calls) = run("demo/Fields", method, host.clone());
                assert_eq!(result.unwrap(), Value::Int(1), "{case}: {calls:?}");
                assert!(calls.is_empty(), "{case}: {calls:?}");
            }
            // It can add an interface. Only a settled selection rules it out.
            for (method, call, neutral) in [
                (
                    "castRunnable",
                    "java/lang/Runnable#<checkcast>(Ljava/lang/Object;)Ljava/lang/Runnable;",
                    0,
                ),
                (
                    "storeRunnable",
                    "[Ljava/lang/Runnable;#<aastore>(Ljava/lang/Object;)V",
                    0,
                ),
                (
                    "isRunnable",
                    "java/lang/Runnable#<instanceof>(Ljava/lang/Object;)Z",
                    1,
                ),
            ] {
                let case = format!("{shape}/{state}/Fields.{method}");
                let (result, calls) = run("demo/Fields", method, host.clone());
                if exact {
                    assert_eq!(result.unwrap(), Value::Int(1), "{case}: {calls:?}");
                    assert!(calls.is_empty(), "{case}: {calls:?}");
                    continue;
                }
                assert_eq!(result.unwrap(), Value::Int(neutral), "{case}: {calls:?}");
                assert_eq!(calls, [(call.to_owned(), 1)], "{case}");
                let strict = host.clone().with_strict_unknown_host_calls();
                let (result, _) = run("demo/Fields", method, strict);
                assert!(
                    matches!(&result, Err(NativeError::UnknownHostCall(_))),
                    "{case}: {result:?}"
                );
            }
        }
    }
}

/// A Mixin that certainly adds an interface makes the constants instances of
/// it, and one still waiting for its selection leaves that undecided. Either
/// way the superclass chain rules out every other class. The Mixin can be on
/// the enum or on the interface the game's enum implements. One that names
/// only that interface adds nothing.
#[test]
fn a_mixin_can_add_an_interface_to_the_host_mob_category() {
    use horizon_native_java::GameMixins;

    for (edited, adds, edit) in [
        (
            "enum",
            true,
            "package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)
public abstract class Edit implements Runnable { public void run() {} }",
        ),
        (
            "interface",
            true,
            "package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.util.StringRepresentable.class)
public interface Edit extends Runnable { default void run() {} }",
        ),
        (
            "same interface",
            false,
            "package demo.mixin;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)
public abstract class Edit implements net.minecraft.util.StringRepresentable {}",
        ),
    ] {
        let fixture = javac_fixture::Fixture::build_with_mod_json_and_extra(
            "category-mixin",
            &[
                ("demo/Fields.java", CATEGORY_FIELDS),
                ("demo/mixin/Edit.java", edit),
                MIXIN_STUB,
                REPRESENTABLE,
                CATEGORY_STUB,
            ],
            r#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
            &[(
                "demo.mixins.json",
                br#"{"required":true,"package":"demo.mixin","mixins":["Edit"]}"#,
            )],
        );
        let base = fixture.jar.seed_host(StdHost::new());
        let mut pending = base.clone();
        pending.install_game_mixins(GameMixins::Pending);
        for (state, base) in [("absent", base), ("pending", pending)] {
            for (method, interface) in [
                ("cast", false),
                ("store", false),
                ("number", false),
                ("valid", false),
                ("castRunnable", true),
                ("storeRunnable", true),
                ("isRunnable", true),
            ] {
                let mut host = base.clone();
                let result =
                    fixture
                        .jar
                        .invoke_method("demo/Fields", method, "()I", None, &mut host);
                let calls = host.unknown_host_calls();
                let counted = interface && state == "pending";
                let case = format!("{edited}/{state}/{method}");
                assert_eq!(calls.len(), usize::from(counted), "{case}: {calls:?}");
                // Java 25 answers 0 to each `Runnable` question once the
                // interface is woven in. A counted cast or store passes, and
                // a counted instanceof is still false.
                let expected = if counted {
                    method == "isRunnable"
                } else {
                    !(interface && adds)
                };
                assert_eq!(result.unwrap(), Value::Int(expected.into()), "{case}");
            }
        }
    }
}

/// 26.3's enum implements this interface, and NeoForge's patch adds the other
/// (`crates/decaf-hotspot/facts`).
const REPRESENTABLE: (&str, &str) = (
    "net/minecraft/util/StringRepresentable.java",
    "package net.minecraft.util; public interface StringRepresentable { String getSerializedName(); }",
);
const EXTENSIBLE: (&str, &str) = (
    "net/neoforged/fml/common/asm/enumextension/IExtensibleEnum.java",
    "package net.neoforged.fml.common.asm.enumextension; public interface IExtensibleEnum {}",
);
const MIXIN_STUB: (&str, &str) = (
    "org/spongepowered/asm/mixin/Mixin.java",
    "package org.spongepowered.asm.mixin;
import java.lang.annotation.*;
@Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE)
public @interface Mixin { Class<?>[] value() default {}; }",
);

/// The `real` methods return 1 on Java 25 whatever a Mixin adds. The others
/// ask one question each, so an undecided one is one counted call.
const CATEGORY_INTERFACES: &str = r#"package demo;
import java.util.*;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.entity.MobCategory;
import net.neoforged.fml.common.asm.enumextension.IExtensibleEnum;
public class Interfaces {
    public static String list() {
        String names = "";
        for (Class<?> type : MobCategory.class.getInterfaces()) names += type.getName() + " ";
        return names;
    }
    public static int realValues() {
        Object v = MobCategory.MISC;
        return (StringRepresentable) v == v && StringRepresentable.class.cast(v) == v
            && v instanceof StringRepresentable && StringRepresentable.class.isInstance(v) ? 1 : 0;
    }
    public static int realClasses() {
        return StringRepresentable.class.isAssignableFrom(MobCategory.class)
            && StringRepresentable[].class.isAssignableFrom(MobCategory[].class)
            && Comparable.class.isAssignableFrom(MobCategory.class)
            && Enum[].class.isAssignableFrom(MobCategory[].class)
            && !String.class.isAssignableFrom(MobCategory.class)
            && !String[].class.isAssignableFrom(MobCategory[].class) ? 1 : 0;
    }
    public static int realArrays() {
        Object a = new MobCategory[] {MobCategory.MISC};
        return (StringRepresentable[]) a == a && a instanceof StringRepresentable[]
            && a instanceof Enum[] && !(a instanceof String[]) ? 1 : 0;
    }
    public static int realStores() {
        Object v = MobCategory.MISC;
        Object[] a = new StringRepresentable[1], b = new StringRepresentable[2], from = {v};
        MobCategory[] typed = {MobCategory.MISC};
        a[0] = v;
        System.arraycopy(typed, 0, b, 0, 1);
        System.arraycopy(from, 0, b, 1, 1);
        List<Object> list = new ArrayList<>(Arrays.asList(from));
        return a[0] == v && b[0] == v && b[1] == v
            && Arrays.copyOf(typed, 1, StringRepresentable[].class)[0] == v
            && Arrays.copyOf(from, 1, StringRepresentable[].class)[0] == v
            && list.toArray(new StringRepresentable[0])[0] == v ? 1 : 0;
    }
    public static int cast() {
        Object v = MobCategory.MISC;
        try { Runnable r = (Runnable) v; return 1; } catch (ClassCastException e) { return 0; }
    }
    public static int classCast() {
        try { Runnable.class.cast(MobCategory.MISC); return 1; } catch (ClassCastException e) { return 0; }
    }
    public static int instance() { Object v = MobCategory.MISC; return v instanceof Runnable ? 1 : 0; }
    public static int isInstance() { return Runnable.class.isInstance(MobCategory.MISC) ? 1 : 0; }
    public static int assignable() { return Runnable.class.isAssignableFrom(MobCategory.class) ? 1 : 0; }
    public static int arrayCast() {
        Object a = new MobCategory[1];
        try { Runnable[] r = (Runnable[]) a; return 1; } catch (ClassCastException e) { return 0; }
    }
    public static int store() {
        Object[] a = new Runnable[1];
        try { a[0] = MobCategory.MISC; return 1; } catch (ArrayStoreException e) { return 0; }
    }
    public static int copy() {
        Object[] from = {MobCategory.MISC};
        try { Arrays.copyOf(from, 1, Runnable[].class); return 1; } catch (ArrayStoreException e) { return 0; }
    }
    public static int extensible() { Object v = MobCategory.MISC; return v instanceof IExtensibleEnum ? 1 : 0; }
    public static int extensibleCast() {
        Object v = MobCategory.MISC;
        try { IExtensibleEnum e = (IExtensibleEnum) v; return 1; } catch (ClassCastException e) { return 0; }
    }
    public static int extensibleStore() {
        Object[] out = new IExtensibleEnum[1];
        try { out[0] = MobCategory.MISC; return 1; } catch (ArrayStoreException e) { return 0; }
    }
    public static int itemStore() {
        Object[] out = new net.minecraft.world.level.ItemLike[1];
        try { out[0] = MobCategory.MISC; return 1; } catch (ArrayStoreException e) { return 0; }
    }
    public static int itemCopy() {
        Object[] from = {MobCategory.MISC};
        try { Arrays.copyOf(from, 1, net.minecraft.world.level.ItemLike[].class); return 1; }
        catch (ArrayStoreException e) { return 0; }
    }
}"#;

/// The host's constants have the interfaces of the real enum. A loader's
/// definition proves them, and so does the pinned base game. A local copy
/// proves nothing, whatever it declares. Ruling another interface out takes
/// every Mixin on the enum and on the interfaces it already has.
#[test]
fn a_host_mob_category_has_the_interfaces_of_the_real_enum() {
    use horizon_native_java::{
        ClassFile, GameMixins, LaunchMixinDecisions, NativeError, SelectedRow, Selection, Supplied,
        entity_builder::MOB_CATEGORY,
    };
    use javac_fixture::Fixture;
    use std::collections::{BTreeMap, BTreeSet};

    const STRING: &str = "net/minecraft/util/StringRepresentable";
    const LOADER: &str = "net/neoforged/fml/common/asm/enumextension/IExtensibleEnum";

    // What a loader resolves. The Mixins are only in this build, so nothing
    // but a selection can name them.
    let fabric = Fixture::build(
        "category-fabric",
        &[
            REPRESENTABLE,
            EXTENSIBLE,
            MIXIN_STUB,
            (
                CATEGORY_STUB.0,
                "package net.minecraft.world.entity;
public enum MobCategory implements net.minecraft.util.StringRepresentable {
    MISC; public String getSerializedName() { return \"misc\"; }
}",
            ),
            (
                "test/OwnerRuns.java",
                "package test;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)
abstract class OwnerRuns implements Runnable { public void run() {} }",
            ),
            (
                "test/OwnerKeeps.java",
                "package test;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.world.entity.MobCategory.class)
abstract class OwnerKeeps implements net.minecraft.util.StringRepresentable {}",
            ),
            (
                "test/InterfaceRuns.java",
                "package test;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.util.StringRepresentable.class)
interface InterfaceRuns extends Runnable { default void run() {} }",
            ),
            (
                "test/InterfaceKeeps.java",
                "package test;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.util.StringRepresentable.class)
interface InterfaceKeeps { default int kept() { return 1; } }",
            ),
            (
                "jdk0/lang/Runnable.java",
                "package jdk0.lang; public interface Runnable { void run(); }",
            ),
        ],
    );
    let neoforge = Fixture::build(
        "category-neoforge",
        &[
            REPRESENTABLE,
            EXTENSIBLE,
            (
                CATEGORY_STUB.0,
                "package net.minecraft.world.entity;
public enum MobCategory implements net.minecraft.util.StringRepresentable,
        net.neoforged.fml.common.asm.enumextension.IExtensibleEnum {
    MISC; public String getSerializedName() { return \"misc\"; }
}",
            ),
        ],
    );
    // A mod's stub with the real interface and one the game's enum lacks.
    let stub = (
        CATEGORY_STUB.0,
        "package net.minecraft.world.entity;
public enum MobCategory implements net.minecraft.util.StringRepresentable, Runnable {
    MISC; public String getSerializedName() { return \"misc\"; } public void run() {}
}",
    );
    let probe = ("demo/Interfaces.java", CATEGORY_INTERFACES);
    let item = (
        "net/minecraft/world/level/ItemLike.java",
        "package net.minecraft.world.level; public interface ItemLike {}",
    );
    let bundled = Fixture::build_every_package(
        "category-local",
        &[probe, item, REPRESENTABLE, EXTENSIBLE, stub],
    );
    let local = bundled.class_bytes(MOB_CATEGORY);
    let sources = [probe, item, REPRESENTABLE, EXTENSIBLE, CATEGORY_STUB];
    let shapes = [
        ("unbundled", Fixture::build("category-local", &sources)),
        (
            "versioned",
            Fixture::build_with_lib(
                "category-local",
                &sources,
                &[
                    (
                        "META-INF/MANIFEST.MF",
                        b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n",
                    ),
                    (
                        "META-INF/versions/9/net/minecraft/world/entity/MobCategory.class",
                        &local,
                    ),
                ],
            ),
        ),
        ("bundled", bundled),
    ];

    // The loader reads this one from the JDK. Only its name has to be right.
    let mut runnable = fabric.class_bytes("jdk0/lang/Runnable");
    let name = b"jdk0/lang/Runnable";
    let at = runnable
        .windows(name.len())
        .position(|w| w == name)
        .unwrap();
    runnable[at..at + 4].copy_from_slice(b"java");
    let mixins: BTreeMap<String, ClassFile> =
        ["OwnerRuns", "OwnerKeeps", "InterfaceRuns", "InterfaceKeeps"]
            .map(|name| {
                let name = format!("test/{name}");
                let file = ClassFile::parse(&fabric.class_bytes(&name)).unwrap();
                (name, file)
            })
            .into();

    // A settled launch: the loader's definition of the enum, the selected
    // Mixin with its target, whether its class was read, and the one target
    // whose other Mixins are not known.
    let launch = |definition: Supplied, edit: Option<(&str, &str)>, read: bool, unknown: &str| {
        let mut rows = Vec::new();
        let mut selected = BTreeMap::new();
        if let Some((mixin, target)) = edit {
            rows.push(format!("{mixin}\t1\t{target}"));
            selected.insert(mixin.to_owned(), BTreeSet::from([target.to_owned()]));
        }
        if !unknown.is_empty() {
            rows.push(format!("?\t{unknown}"));
        }
        let decisions = LaunchMixinDecisions::parse(&rows).unwrap();
        let lookup = |name: &str| mixins.get(name).filter(|_| read);
        let supplied = |name: &str| match name {
            MOB_CATEGORY => Some(definition.clone()),
            STRING | LOADER => Some(Supplied::Parent(fabric.class_bytes(name))),
            "java/lang/Runnable" => Some(Supplied::Parent(runnable.clone())),
            _ if name.starts_with("test/") => Some(Supplied::Mod(fabric.class_bytes(name))),
            _ => None,
        };
        let mut selection = Selection::build(&selected, vec![], &lookup);
        if !unknown.is_empty() {
            selection.mark_incomplete(&BTreeSet::from([unknown.to_owned()]));
        }
        selection.resolve_graph_classes(&lookup, &supplied);
        selection.resolve_versioned_types(&BTreeSet::from([MOB_CATEGORY.to_owned()]), &supplied);
        (decisions, selection)
    };
    let fabric_enum = || Supplied::Parent(fabric.class_bytes(MOB_CATEGORY));
    let neoforge_enum = || Supplied::Parent(neoforge.class_bytes(MOB_CATEGORY));
    let edited = |mixin: &str, target: &str, read: bool| {
        launch(fabric_enum(), Some((mixin, target)), read, "")
    };
    let restored = |(decisions, selection): (LaunchMixinDecisions, Selection)| {
        let selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
        (decisions, selection)
    };

    const REAL: &str = "net.minecraft.util.StringRepresentable ";
    const BOTH: &str = "net.minecraft.util.StringRepresentable \
                        net.neoforged.fml.common.asm.enumextension.IExtensibleEnum ";
    const RUNS: &str = "net.minecraft.util.StringRepresentable java.lang.Runnable ";
    // Java 25's `getInterfaces()`, whether the enum is a `Runnable` and whether
    // it is NeoForge's. `None` has to be counted.
    let launches = [
        ("empty", Default::default(), None, Some(0), None),
        (
            "fabric",
            launch(fabric_enum(), None, true, ""),
            Some(REAL),
            Some(0),
            Some(0),
        ),
        (
            "fabric restored",
            restored(launch(fabric_enum(), None, true, "")),
            Some(REAL),
            Some(0),
            Some(0),
        ),
        (
            "neoforge",
            launch(neoforge_enum(), None, true, ""),
            Some(BOTH),
            Some(0),
            Some(1),
        ),
        // The enum's own list does not depend on its interfaces' Mixins.
        (
            "enum incomplete",
            launch(fabric_enum(), None, true, MOB_CATEGORY),
            None,
            None,
            None,
        ),
        (
            "interface incomplete",
            restored(launch(fabric_enum(), None, true, STRING)),
            Some(REAL),
            None,
            None,
        ),
        (
            "loader interface incomplete",
            launch(neoforge_enum(), None, true, LOADER),
            Some(BOTH),
            None,
            Some(1),
        ),
        (
            "enum edit unread",
            edited("test/OwnerKeeps", MOB_CATEGORY, false),
            None,
            None,
            None,
        ),
        (
            "interface edit unread",
            edited("test/InterfaceKeeps", STRING, false),
            Some(REAL),
            None,
            None,
        ),
        (
            "enum edit adds it",
            edited("test/OwnerRuns", MOB_CATEGORY, true),
            Some(RUNS),
            Some(1),
            Some(0),
        ),
        (
            "interface edit adds it",
            restored(edited("test/InterfaceRuns", STRING, true)),
            Some(REAL),
            Some(1),
            Some(0),
        ),
        (
            "enum edit keeps them",
            edited("test/OwnerKeeps", MOB_CATEGORY, true),
            Some(REAL),
            Some(0),
            Some(0),
        ),
        (
            "interface edit keeps them",
            edited("test/InterfaceKeeps", STRING, true),
            Some(REAL),
            Some(0),
            Some(0),
        ),
        // None of these is the game's enum. The pinned base game still is.
        (
            "mod copy",
            restored(launch(Supplied::Mod(local.clone()), None, true, "")),
            None,
            Some(0),
            None,
        ),
        (
            "bare parent stub",
            launch(
                Supplied::Parent(shapes[0].1.class_bytes(MOB_CATEGORY)),
                None,
                true,
                "",
            ),
            None,
            Some(0),
            None,
        ),
        (
            "ambiguous",
            launch(Supplied::Unknown("two copies".into()), None, true, ""),
            None,
            Some(0),
            None,
        ),
        // Made late below.
        (
            "late",
            launch(fabric_enum(), None, true, ""),
            None,
            None,
            None,
        ),
    ]
    .map(|(state, (decisions, selection), list, runs, loader)| {
        let selection = GameMixins::Selected(selection.into());
        (state, Some((decisions, selection)), list, runs, loader)
    });

    for (shape, fixture) in &shapes {
        let absent = fixture.jar.seed_host(StdHost::new());
        let states = [
            ("absent", None, None, Some(0), None),
            (
                "pending",
                Some((LaunchMixinDecisions::default(), GameMixins::Pending)),
                None,
                None,
                None,
            ),
        ];
        for (state, selected, list, runs, loader) in states.iter().chain(&launches) {
            let mut base = absent.clone();
            if let Some((decisions, selection)) = selected {
                base.set_launch_mixin_decisions(decisions.clone());
                base.install_game_mixins(selection.clone());
            }
            if *state == "late" {
                assert!(base.note_game_mixin_rows(&[SelectedRow {
                    mod_id: "late".into(),
                    mixin: "test/Late".into(),
                    targets: vec!["net/minecraft/world/entity/Mob".into()],
                }]));
            }
            let run = |method: &str, descriptor: &str, mut host: StdHost| {
                let result = fixture.jar.invoke_method(
                    "demo/Interfaces",
                    method,
                    descriptor,
                    None,
                    &mut host,
                );
                let mut calls = host.unknown_host_calls();
                // The late selection's own row.
                calls.retain(|(call, _)| !call.starts_with("decaf/GameMixins#"));
                (result, calls)
            };
            let check = |method: &str, descriptor: &str, expected: Option<Value>, call: &str| {
                let case = format!("{shape}/{state}/{method}");
                let (result, calls) = run(method, descriptor, base.clone());
                if let Some(expected) = expected {
                    assert_eq!(result.unwrap(), expected, "{case}: {calls:?}");
                    assert!(calls.is_empty(), "{case}: {calls:?}");
                    return;
                }
                assert!(
                    matches!(result, Ok(_) | Err(NativeError::UnknownValueUsed { .. })),
                    "{case}: {result:?}"
                );
                assert_eq!(calls, [(call.to_owned(), 1)], "{case}");
                let strict = base.clone().with_strict_unknown_host_calls();
                let (result, _) = run(method, descriptor, strict);
                assert!(
                    matches!(result, Err(NativeError::UnknownHostCall(_))),
                    "{case}: {result:?}"
                );
            };
            for method in ["realValues", "realClasses", "realArrays", "realStores"] {
                check(method, "()I", Some(Value::Int(1)), "");
            }
            check(
                "list",
                "()Ljava/lang/String;",
                list.map(|names| Value::Ref(Some(names.to_owned()))),
                "java/lang/Class#getInterfaces()[Ljava/lang/Class;",
            );
            for (method, call) in [
                (
                    "cast",
                    "java/lang/Runnable#<checkcast>(Ljava/lang/Object;)Ljava/lang/Runnable;",
                ),
                (
                    "classCast",
                    "java/lang/Class#cast(Ljava/lang/Object;)Ljava/lang/Object;",
                ),
                (
                    "instance",
                    "java/lang/Runnable#<instanceof>(Ljava/lang/Object;)Z",
                ),
                (
                    "isInstance",
                    "java/lang/Class#isInstance(Ljava/lang/Object;)Z",
                ),
                (
                    "assignable",
                    "java/lang/Class#isAssignableFrom(Ljava/lang/Class;)Z",
                ),
                (
                    "arrayCast",
                    "[Ljava/lang/Runnable;#<checkcast>(Ljava/lang/Object;)[Ljava/lang/Runnable;",
                ),
                (
                    "store",
                    "[Ljava/lang/Runnable;#<aastore>(Ljava/lang/Object;)V",
                ),
                (
                    "copy",
                    "[Ljava/lang/Runnable;#<aastore>(Ljava/lang/Object;)V",
                ),
            ] {
                check(method, "()I", runs.map(Value::Int), call);
            }
            check(
                "extensible",
                "()I",
                loader.map(Value::Int),
                &format!("{LOADER}#<instanceof>(Ljava/lang/Object;)Z"),
            );
            check(
                "extensibleCast",
                "()I",
                loader.map(Value::Int),
                &format!("{LOADER}#<checkcast>(Ljava/lang/Object;)L{LOADER};"),
            );
            check(
                "extensibleStore",
                "()I",
                loader.map(Value::Int),
                &format!("[L{LOADER};#<aastore>(Ljava/lang/Object;)V"),
            );
            if matches!(*state, "absent" | "pending") {
                for method in ["itemStore", "itemCopy"] {
                    check(
                        method,
                        "()I",
                        (*state == "absent").then_some(Value::Int(0)),
                        "[Lnet/minecraft/world/level/ItemLike;#<aastore>(Ljava/lang/Object;)V",
                    );
                }
            }
        }
    }
}
