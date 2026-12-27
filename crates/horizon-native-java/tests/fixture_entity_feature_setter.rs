//! A mod can hand `EntityType$Builder.requiredFeatures` an array Decaf cannot name, ignore the
//! counted result and keep using the builder. The interpreter counts that call before `StdHost`
//! sees it. A product built afterwards must not answer the replaced set.
//!
//! The same holds when the setter sits behind a call whose body the interpreter skips: a functional
//! interface given an opaque argument, or `Method.invoke` on a game class.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;
use horizon_native_java::{MixinSide, NativeError, StdHost, Value};
use javac_fixture::Fixture;

const PROBE: &str = "demoprobe/Probe";
const CALLBACKS: &str = "demoprobe/Callbacks";
const APPLY: &str = "java/util/function/Function#apply(Ljava/lang/Object;)Ljava/lang/Object;";
const SETTER: &str = "net/minecraft/world/entity/EntityType$Builder#requiredFeatures([Lnet/minecraft/world/flag/FeatureFlag;)Lnet/minecraft/world/entity/EntityType$Builder;";
const GETTER: &str = "net/minecraft/world/entity/EntityType#requiredFeatures()Lnet/minecraft/world/flag/FeatureFlagSet;";
const FLAGS: &str = "other/Flags#all()[Lnet/minecraft/world/flag/FeatureFlag;";

/// Only `demo/` and `demoprobe/` ship. `other.Flags` stands for a library Decaf does not model.
const SOURCES: &[(&str, &str)] = &[
    (
        "net/minecraft/resources/Identifier.java",
        r#"package net.minecraft.resources;
public final class Identifier { public static Identifier parse(String s) { return null; } }"#,
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        r#"package net.minecraft.resources;
public final class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> parent, Identifier id) { return null; }
}"#,
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public class Registries { public static final ResourceKey<?> ENTITY_TYPE = null; }"#,
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        r#"package net.minecraft.core.registries;
import net.minecraft.core.DefaultedRegistry;
public class BuiltInRegistries { public static final DefaultedRegistry ENTITY_TYPE = null; }"#,
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry extends Registry {}",
    ),
    (
        "net/minecraft/core/Registry.java",
        r#"package net.minecraft.core;
import net.minecraft.resources.Identifier;
public interface Registry {
    static Object register(Registry r, Identifier id, Object o) { return null; }
}"#,
    ),
    (
        "net/minecraft/tags/TagKey.java",
        "package net.minecraft.tags; public final class TagKey<T> {}",
    ),
    (
        "net/minecraft/world/flag/FeatureFlag.java",
        "package net.minecraft.world.flag; public class FeatureFlag {}",
    ),
    (
        "net/minecraft/world/flag/FeatureFlagSet.java",
        "package net.minecraft.world.flag; public final class FeatureFlagSet {}",
    ),
    (
        "net/minecraft/world/flag/FeatureFlags.java",
        r#"package net.minecraft.world.flag;
public class FeatureFlags { public static final FeatureFlagSet VANILLA_SET = null; }"#,
    ),
    (
        "net/minecraft/world/entity/MobCategory.java",
        "package net.minecraft.world.entity; public enum MobCategory { MISC }",
    ),
    (
        "net/minecraft/world/entity/EntityType.java",
        r#"package net.minecraft.world.entity;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.flag.*;
public class EntityType {
    public FeatureFlagSet requiredFeatures() { return null; }
    public boolean fireImmune() { return false; }
    public float getWidth() { return 0; }
    public static class Builder {
        public static Builder createNothing(MobCategory c) { return null; }
        public Builder fireImmune() { return null; }
        public Builder vehicleAttachment(net.minecraft.world.phys.Vec3 p) { return null; }
        public Builder passengerAttachments(float... y) { return null; }
        public Builder passengerAttachments(net.minecraft.world.phys.Vec3... p) { return null; }
        public Builder attach(EntityAttachment k, net.minecraft.world.phys.Vec3 p) { return null; }
        public Builder noSave() { return null; }
        public Builder sized(float w, float h) { return null; }
        public Builder immuneTo(net.minecraft.tags.TagKey<?> t) { return null; }
        public Builder requiredFeatures(FeatureFlag... f) { return null; }
        public EntityType build(ResourceKey<?> k) { return null; }
    }
}"#,
    ),
    (
        "net/minecraft/world/phys/Vec3.java",
        "package net.minecraft.world.phys; public class Vec3 { public Vec3(double x, double y, double z) {} }",
    ),
    (
        "net/minecraft/world/entity/EntityAttachment.java",
        "package net.minecraft.world.entity; public enum EntityAttachment { VEHICLE }",
    ),
    (
        "other/Setter.java",
        "package other; public interface Setter { Object set(net.minecraft.world.flag.FeatureFlag[] flags); }",
    ),
    (
        "other/Flags.java",
        r#"package other;
import net.minecraft.world.flag.FeatureFlag;
public class Flags {
    public static java.util.function.Function<Object,Object> next() { return null; }
    public static net.minecraft.world.phys.Vec3 vec() { return null; }
    public static net.minecraft.world.phys.Vec3[] vectors() { return null; }
    public static Object[] arguments() { return null; }
    public static FeatureFlag[] all() { return null; }
    public static net.minecraft.tags.TagKey<?> tag() { return null; }
}"#,
    ),
    (
        "demoprobe/Probe.java",
        r#"package demoprobe;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;
import net.minecraft.world.flag.*;
import other.Flags;

public class Probe {
    public static EntityType.Builder shared;
    public static FeatureFlag[] flags;

    static EntityType.Builder builder() {
        return EntityType.Builder.createNothing(MobCategory.MISC).noSave().sized(2, 3);
    }
    static EntityType register(EntityType.Builder b, String name) {
        var id = Identifier.parse("check:" + name);
        var type = b.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, type);
        return type;
    }

    /** Only the product built after the call is in doubt, and only about its features. */
    public static int discarded() {
        var b = builder();
        var other = builder();
        var earlier = register(b, "earlier");
        b.requiredFeatures(Flags.all());
        var later = register(b, "later");
        var clean = register(other, "clean");
        if (earlier.requiredFeatures() != FeatureFlags.VANILLA_SET) return 1;
        if (clean.requiredFeatures() != FeatureFlags.VANILLA_SET) return 2;
        if (later.getWidth() != 2) return 3;
        later.requiredFeatures();
        return 0;
    }

    /** 1 is the stale answer. The game would compare the set `Flags.all()` selects. */
    public static int compared() {
        var b = builder();
        b.requiredFeatures(Flags.all());
        return register(b, "compared").requiredFeatures() == FeatureFlags.VANILLA_SET ? 1 : 0;
    }

    /** 26.3 throws on the null array before it stores. Another setter says nothing about features. */
    public static int kept() {
        var b = builder();
        try { b.requiredFeatures((FeatureFlag[]) null); return 1; }
        catch (NullPointerException expected) {}
        b.immuneTo(Flags.tag());
        return register(b, "kept").requiredFeatures() == FeatureFlags.VANILLA_SET ? 0 : 2;
    }

    public static int prepare() { shared = builder(); flags = Flags.all(); return 0; }
    public static int finish() { register(shared, "hooked").requiredFeatures(); return 0; }
}"#,
    ),
    (
        "demoprobe/Callbacks.java",
        r#"package demoprobe;
import java.util.function.*;
import net.minecraft.tags.TagKey;
import net.minecraft.world.entity.*;
import net.minecraft.world.flag.*;
import other.Flags;

/** 1 means the product still answers the setting its builder had before the call. */
@SuppressWarnings({"unchecked","rawtypes"})
public class Callbacks {
    interface Setter { Object set(FeatureFlag[] flags); }
    static EntityType.Builder held;

    static int vanilla(EntityType.Builder b) {
        return Probe.register(b, "later").requiredFeatures() == FeatureFlags.VANILLA_SET ? 1 : 0;
    }

    interface FlagOp extends Function<FeatureFlag[], EntityType.Builder> {}
    interface Sub extends Setter {}
    public static int derived() {
        var b = Probe.builder();
        FlagOp f = b::requiredFeatures;
        f.apply(Flags.all());
        return vanilla(b);
    }
    public static int derivedSetter() {
        var b = Probe.builder();
        Sub f = b::requiredFeatures;
        f.set(Flags.all());
        return vanilla(b);
    }
    public static int externalSetter() {
        var b = Probe.builder();
        other.Setter f = b::requiredFeatures;
        f.set(Flags.all());
        return vanilla(b);
    }
    public static int reflectedFunction() throws Exception {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        Function.class.getMethod("apply", Object.class).invoke(f, (Object) new FeatureFlag[0]);
        return vanilla(b);
    }
    public static int resultAlias() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        Function<EntityType.Builder, EntityType.Builder> g = x -> x.sized(9, 9);
        ((Function) g).apply(((Function) f).apply(Flags.all()));
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int directAlias() {
        var b = Probe.builder();
        Function<EntityType.Builder, EntityType.Builder> g = x -> x.sized(9, 9);
        g.apply(b.requiredFeatures(Flags.all()));
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int unboundAlias() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        Function<EntityType.Builder, EntityType.Builder> g = EntityType.Builder::fireImmune;
        ((Function) g).apply(((Function) f).apply(Flags.all()));
        return Probe.register(b, "later").fireImmune() ? 0 : 1;
    }
    public static int reflectedAlias() throws Exception {
        var b = Probe.builder();
        Function<EntityType.Builder, EntityType.Builder> g = x -> x.sized(9, 9);
        ((Function) g).apply(EntityType.Builder.class.getMethod("requiredFeatures", FeatureFlag[].class)
            .invoke(b, (Object) new FeatureFlag[0]));
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int aliasSibling() {
        var b = Probe.builder();
        var other = Probe.builder();
        Function<EntityType.Builder, EntityType.Builder> g = EntityType.Builder::fireImmune;
        g.apply(b.requiredFeatures(Flags.all()));
        return vanilla(other);
    }
    public static void writeShared(FeatureFlag[] flags) {
        Probe.shared.requiredFeatures(flags);
    }
    public static int reflectedBody() throws Exception {
        Probe.shared = Probe.builder();
        Callbacks.class.getMethod("writeShared", FeatureFlag[].class).invoke(null, Flags.arguments());
        return vanilla(Probe.shared);
    }
    // The method's declaration is outside the jar. Its implementation isn't.
    static class Resize implements Function<Object,Object> {
        public Object apply(Object o) { return Probe.shared.sized(9, 9); }
    }
    static int afterReflection() {
        return Probe.register(Probe.shared, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int reflectedOverride() throws Exception {
        Probe.shared = Probe.builder();
        Function.class.getMethod("apply", Object.class).invoke(new Resize(), "x");
        return afterReflection();
    }
    public static int reflectedOverrideArray() throws Exception {
        Probe.shared = Probe.builder();
        Function.class.getMethod("apply", Object.class).invoke(new Resize(), Flags.arguments());
        return afterReflection();
    }
    interface Inv { Object call(Object o, Object[] args) throws Exception; }
    public static Object resize(Object ignored) { return Probe.shared.sized(9, 9); }
    public static int reflectedReference() throws Exception {
        Probe.shared = Probe.builder();
        Inv invoke = Callbacks.class.getMethod("resize", Object.class)::invoke;
        invoke.call(null, Flags.arguments());
        return afterReflection();
    }
    public static int reflectedArgument() throws Exception {
        var b = Probe.builder();
        Function<Object,Object> f = new Function<>() {
            public Object apply(Object o) { return ((EntityType.Builder)o).sized(9,9); }
        };
        Function.class.getMethod("apply", Object.class).invoke(f, b);
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int reflectedSibling() throws Exception {
        Probe.shared = Probe.builder();
        var other = Probe.builder();
        Function.class.getMethod("apply", Object.class).invoke(new Resize(), "x");
        return vanilla(other);
    }
    public static int reflectedNotCalled() throws Exception {
        Probe.shared = Probe.builder();
        Inv invoke = Callbacks.class.getMethod("resize", Object.class)::invoke;
        return afterReflection();
    }
    public static int reflectedLibrary() throws Exception {
        Probe.shared = Probe.builder();
        Inv invoke = String.class.getMethod("trim")::invoke;
        invoke.call(" trim ", Flags.arguments());
        return afterReflection();
    }
    public static int reflectedComparison() throws Exception {
        Probe.shared = Probe.builder();
        Function<Object,Boolean> same = Callbacks.class.getMethod("resize", Object.class)::equals;
        same.apply(Flags.tag());
        return afterReflection();
    }
    interface Invoker { Object call(java.lang.reflect.Method m, Object o, Object[] a) throws Exception; }
    public static int reflectedUnbound() throws Exception {
        Probe.shared = Probe.builder();
        Invoker invoke = java.lang.reflect.Method::invoke;
        invoke.call(Callbacks.class.getMethod("resize", Object.class), null, Flags.arguments());
        return afterReflection();
    }
    public static int reflectedString() throws Exception {
        Probe.shared = Probe.builder();
        String.class.getMethod("trim").invoke(" trim ");
        return afterReflection();
    }
    public static int nestedReference() {
        Probe.shared = Probe.builder();
        Function<Object,Object> f = x -> Probe.shared.sized(9,9);
        Function<Object,Object> g = f::apply;
        g.apply(Flags.tag());
        return Probe.register(Probe.shared,"later").getWidth() == 2 ? 1 : 0;
    }
    public static int nestedObject() {
        Probe.shared = Probe.builder();
        Function<Object,Object> f = new Function<>() {
            public Object apply(Object o) { return Probe.shared.sized(9,9); }
        };
        Function<Object,Object> g = f::apply;
        g.apply(Flags.tag());
        return Probe.register(Probe.shared,"later").getWidth() == 2 ? 1 : 0;
    }
    public static int nestedArgument() {
        Probe.shared = Probe.builder();
        Consumer<Object> c = x -> Probe.shared.sized(9,9);
        BiConsumer<Consumer<Object>,Object> f = Consumer::accept;
        f.accept(c,Flags.tag());
        return Probe.register(Probe.shared,"later").getWidth() == 2 ? 1 : 0;
    }
    public static int knownDirectAlias() {
        var b = Probe.builder();
        Function<EntityType.Builder,EntityType.Builder> g = x -> x.sized(9,9);
        g.apply(b.requiredFeatures(new FeatureFlag[0]));
        return Probe.register(b,"later").getWidth() == 2 ? 1 : 0;
    }
    public static int knownBoundAlias() {
        var b = Probe.builder();
        Function<FeatureFlag[],EntityType.Builder> f = b::requiredFeatures;
        Function<EntityType.Builder,EntityType.Builder> g = x -> x.sized(9,9);
        ((Function)g).apply(((Function)f).apply(new FeatureFlag[0]));
        return Probe.register(b,"later").getWidth() == 2 ? 1 : 0;
    }
    public static int knownSibling() {
        var b = Probe.builder();
        var other = Probe.builder();
        Function<EntityType.Builder,EntityType.Builder> g = EntityType.Builder::fireImmune;
        g.apply(b.requiredFeatures(new FeatureFlag[0]));
        return vanilla(other);
    }
    public static int vehicle() {
        var b = Probe.builder();
        b.vehicleAttachment(Flags.vec());
        return vanilla(b);
    }
    public static int passengerHeights() {
        var b = Probe.builder();
        var sibling = Probe.builder();
        Probe.register(b, "early");
        b.passengerAttachments(4f);
        return Probe.register(b, "later").getWidth() == 2 && Probe.register(sibling, "other").requiredFeatures() == FeatureFlags.VANILLA_SET ? 1 : 0;
    }
    public static int passengerPoints() {
        var b = Probe.builder();
        var sibling = Probe.builder();
        Probe.register(b, "early");
        b.passengerAttachments(new net.minecraft.world.phys.Vec3[]{new net.minecraft.world.phys.Vec3(3, 4, 5)});
        return Probe.register(b, "later").getWidth() == 2 && Probe.register(sibling, "other").requiredFeatures() == FeatureFlags.VANILLA_SET ? 1 : 0;
    }
    public static int passengerNull() {
        var b = Probe.builder();
        try { b.passengerAttachments((float[]) null); return 0; }
        catch (NullPointerException expected) {}
        try { b.passengerAttachments((net.minecraft.world.phys.Vec3[]) null); return 0; }
        catch (NullPointerException expected) {}
        return vanilla(b);
    }
    public static int passengers() {
        var b = Probe.builder();
        b.passengerAttachments(Flags.vectors());
        return vanilla(b);
    }
    public static int attachment() {
        var b = Probe.builder();
        b.attach(EntityAttachment.VEHICLE,Flags.vec());
        return vanilla(b);
    }
    public static int sharedLambda() {
        Consumer<FeatureFlag[]> f = x -> Probe.shared.sized(9,9);
        f.accept(Probe.flags);
        return 0;
    }
    public static int harmless() {
        Function<TagKey<?>, String> f = String::valueOf;
        f.apply(Flags.tag());
        return 0;
    }
    public static int reflectedObject() throws Exception {
        EntityType.Builder.class.getMethod("toString").invoke(Probe.shared);
        return 0;
    }
    public static int predicate() {
        Predicate<FeatureFlag[]> p = x -> Probe.shared.requiredFeatures(x) != null;
        p.test(Probe.flags);
        return 0;
    }

    // The call site names the setter and its receiver.
    public static int bound() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        f.apply(Flags.all());
        return vanilla(b);
    }
    public static int unbound() {
        var b = Probe.builder();
        BiFunction<EntityType.Builder, FeatureFlag[], EntityType.Builder> f = EntityType.Builder::requiredFeatures;
        f.apply(b, Flags.all());
        return vanilla(b);
    }
    public static int jarInterface() {
        var b = Probe.builder();
        Setter f = b::requiredFeatures;
        f.set(Flags.all());
        return vanilla(b);
    }
    public static int reflected() throws Exception {
        var b = Probe.builder();
        EntityType.Builder.class.getMethod("requiredFeatures", FeatureFlag[].class).invoke(b, (Object) Flags.all());
        return vanilla(b);
    }
    /** Nothing here is unknown. No flags select the empty set, not the vanilla one. */
    public static int reflectedKnown() throws Exception {
        var b = Probe.builder();
        EntityType.Builder.class.getMethod("requiredFeatures", FeatureFlag[].class).invoke(b, (Object) new FeatureFlag[0]);
        return vanilla(b);
    }

    // The call site names only a body, which can reach any builder and any setter.
    public static int composed() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        Function<Object, Object> same = x -> x;
        f.andThen(same).apply(Flags.all());
        return vanilla(b);
    }
    public static int lambda() {
        var b = Probe.builder();
        Consumer<FeatureFlag[]> f = x -> b.requiredFeatures(x);
        f.accept(Flags.all());
        return vanilla(b);
    }
    public static int lambdaThrows() {
        var b = Probe.builder();
        Consumer<FeatureFlag[]> f = x -> { b.requiredFeatures(x); throw new IllegalStateException(); };
        try { f.accept(Flags.all()); } catch (IllegalStateException afterTheWrite) {}
        return vanilla(b);
    }
    public static int lambdaSize() {
        var b = Probe.builder();
        Consumer<FeatureFlag[]> f = x -> b.requiredFeatures(x).sized(9, 9);
        f.accept(Flags.all());
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 0;
    }
    public static int lambdaArray() {
        var b = Probe.builder();
        EntityType.Builder[] box = {b};
        Consumer<FeatureFlag[]> f = x -> box[0].requiredFeatures(x);
        f.accept(Flags.all());
        return vanilla(b);
    }
    /** Captures nothing. `Flags.all()` runs after the static is written and before the call. */
    public static int lambdaStatic() {
        held = Probe.builder();
        Consumer<FeatureFlag[]> f = x -> held.requiredFeatures(x);
        f.accept(Flags.all());
        return vanilla(held);
    }

    public static int noInvoke() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        f.andThen(Flags.next());
        return vanilla(b);
    }

    public static int lambdaSibling() {
        var b = Probe.builder();
        var other = Probe.builder();
        var old = Probe.register(b, "old");
        Consumer<FeatureFlag[]> f = x -> b.requiredFeatures(x).sized(9, 9);
        f.accept(Flags.all());
        if (old.getWidth() != 2 || old.requiredFeatures() != FeatureFlags.VANILLA_SET) return 2;
        return vanilla(other);
    }

    public static int indirectField() {
        var b = Probe.builder();
        var box = new Box();
        box.builder = b;
        Consumer<FeatureFlag[]> f = x -> box.builder.requiredFeatures(x);
        f.accept(Flags.all());
        return vanilla(b);
    }
    static class Box { EntityType.Builder builder; }

    // The captured array exceeds the walk bound before it reaches the builder.
    public static int truncated() {
        var b = Probe.builder();
        var box = new EntityType.Builder[5000];
        box[4999]=b;
        Consumer<FeatureFlag[]> f = x -> box[4999].requiredFeatures(x);
        f.accept(Flags.all());
        return vanilla(b);
    }

    // These bodies run, or cannot write the set.
    public static int anonymousClass() {
        var b = Probe.builder();
        Setter f = new Setter() { public Object set(FeatureFlag[] x) { return b.requiredFeatures(x); } };
        f.set(Flags.all());
        return vanilla(b);
    }
    public static int knownArray() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        f.apply(new FeatureFlag[0]);
        return vanilla(b);
    }
    public static int neverCalled() {
        var b = Probe.builder();
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        Flags.all();
        return f == null ? 2 : vanilla(b);
    }
    public static int otherSetter() {
        var b = Probe.builder();
        Function<TagKey<?>, EntityType.Builder> f = b::immuneTo;
        f.apply(Flags.tag());
        return vanilla(b);
    }
    public static int onlyThatSet() {
        var b = Probe.builder();
        var other = Probe.builder();
        var earlier = Probe.register(b, "earlier");
        Function<FeatureFlag[], EntityType.Builder> f = b::requiredFeatures;
        f.apply(Flags.all());
        if (earlier.requiredFeatures() != FeatureFlags.VANILLA_SET) return 2;
        if (Probe.register(other, "clean").requiredFeatures() != FeatureFlags.VANILLA_SET) return 3;
        return Probe.register(b, "later").getWidth() == 2 ? 1 : 4;
    }

    /** `Probe.finish` builds this builder in a later entrypoint. */
    public static int shared() {
        Function<FeatureFlag[], EntityType.Builder> f = Probe.shared::requiredFeatures;
        f.apply(Probe.flags);
        return 0;
    }
}"#,
    ),
];

fn run(fixture: &Fixture, method: &str, host: &mut StdHost) -> Result<Value, NativeError> {
    fixture.jar.invoke_method(PROBE, method, "()I", None, host)
}

fn run_callback(fixture: &Fixture, method: &str, host: &mut StdHost) -> Result<Value, NativeError> {
    fixture
        .jar
        .invoke_method(CALLBACKS, method, "()I", None, host)
}

fn counted_host(fixture: &Fixture) -> StdHost {
    fixture
        .jar
        .seed_host(StdHost::with_counted_history().with_neoforge_game_classes(false))
}

fn assert_counts(host: &StdHost, expected: &[&str]) {
    let mut calls = host.unknown_host_calls();
    calls.sort();
    let mut expected: Vec<_> = expected.iter().map(|&call| (call.to_owned(), 1)).collect();
    expected.sort();
    assert_eq!(calls, expected);
}

#[test]
fn a_discarded_unknown_flag_array_leaves_no_stale_set() {
    let fixture = Fixture::build("entity-feature-setter", SOURCES);
    let mut host = counted_host(&fixture);
    assert_eq!(
        run(&fixture, "discarded", &mut host).unwrap(),
        Value::Int(0)
    );
    assert_eq!(host.registrations().len(), 3);
    assert_counts(&host, &[GETTER, SETTER, FLAGS]);

    let mut host = counted_host(&fixture);
    let result = run(&fixture, "compared", &mut host);
    assert!(
        matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.name == "requiredFeatures"
            && call.owner == "net/minecraft/world/entity/EntityType"),
        "{result:?}"
    );
    assert_eq!(host.registrations().len(), 1);
    assert_counts(&host, &[GETTER, SETTER, FLAGS]);
}

#[test]
fn exact_throws_and_other_setters_keep_the_set() {
    let fixture = Fixture::build("entity-feature-kept", SOURCES);
    let mut host = counted_host(&fixture);
    assert_eq!(run(&fixture, "kept", &mut host).unwrap(), Value::Int(0));
    assert_eq!(host.registrations().len(), 1);
    assert_counts(
        &host,
        &[
            "net/minecraft/world/entity/EntityType$Builder#immuneTo(Lnet/minecraft/tags/TagKey;)Lnet/minecraft/world/entity/EntityType$Builder;",
            "other/Flags#tag()Lnet/minecraft/tags/TagKey;",
        ],
    );
}

#[test]
fn a_skipped_reference_or_reflected_setter_only_forgets_the_features() {
    let fixture = Fixture::build("entity-feature-refs", SOURCES);
    for method in [
        "bound",
        "unbound",
        "jarInterface",
        "derived",
        "derivedSetter",
        "externalSetter",
        "reflectedFunction",
        "reflected",
        "reflectedKnown",
    ] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownValueUsed { call })
            if call.owner=="net/minecraft/world/entity/EntityType" && call.name=="requiredFeatures"),
            "{method}: {result:?}"
        );
        assert_eq!(host.registrations().len(), 1, "{method}");
        let counts = host.unknown_host_calls();
        assert!(
            counts.contains(&(GETTER.to_owned(), 1)),
            "{method}: {counts:?}"
        );
        assert_eq!(
            host.unknown_host_call_count(),
            if matches!(method, "reflectedKnown" | "reflectedFunction") {
                2
            } else {
                3
            },
            "{method}"
        );
    }
}

#[test]
fn a_skipped_body_can_change_any_reachable_builder_setting() {
    let fixture = Fixture::build("entity-feature-bodies", SOURCES);
    for method in [
        "composed",
        "lambda",
        "lambdaThrows",
        "lambdaSize",
        "lambdaArray",
        "lambdaStatic",
        "indirectField",
        "truncated",
        "nestedReference",
        "nestedObject",
        "nestedArgument",
        "knownDirectAlias",
        "knownBoundAlias",
        "directAlias",
        "reflectedAlias",
        "reflectedBody",
        "resultAlias",
        "unboundAlias",
    ] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownHostCall(call))
            if call.owner=="net/minecraft/world/entity/EntityType$Builder" && call.name=="build"),
            "{method}: {result:?}"
        );
        assert!(host.registrations().is_empty(), "{method}");
        assert_eq!(
            host.unknown_host_call_count(),
            if matches!(method, "unboundAlias" | "directAlias" | "resultAlias") {
                4
            } else {
                3
            },
            "{method}"
        );
    }
}

#[test]
fn callbacks_that_run_or_cannot_write_the_set_keep_their_answers() {
    let fixture = Fixture::build("entity-feature-callback-controls", SOURCES);
    for method in ["anonymousClass", "knownArray"] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownValueUsed { call }) if call.name == "requiredFeatures"
                && call.owner == "net/minecraft/world/entity/EntityType"),
            "{method}: {result:?}"
        );
    }
    for method in [
        "neverCalled",
        "otherSetter",
        "onlyThatSet",
        "noInvoke",
        "lambdaSibling",
        "aliasSibling",
        "knownSibling",
    ] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert_eq!(result.unwrap(), Value::Int(1), "{method}");
    }
}

/// A strict host refuses the callback's own call. A later entrypoint can still build.
#[test]
fn a_callback_refused_by_a_strict_host_leaves_no_stale_set() {
    let fixture = Fixture::build("entity-feature-callback-strict", SOURCES);
    let mut host = counted_host(&fixture);
    assert_eq!(run(&fixture, "prepare", &mut host).unwrap(), Value::Int(0));
    host.set_strict_unknown_host_calls(true);
    let refused = run_callback(&fixture, "shared", &mut host);
    assert!(
        matches!(&refused, Err(NativeError::UnknownHostCall(call)) if call.name == "apply"),
        "{refused:?}"
    );
    host.set_strict_unknown_host_calls(false);
    assert_eq!(run(&fixture, "finish", &mut host).unwrap(), Value::Int(0));
    assert_counts(&host, &[APPLY, GETTER, FLAGS]);
}

#[test]
fn a_game_hook_callback_leaves_no_stale_set_either() {
    check_hook(
        "entity-feature-hook",
        "demoprobe.Probe.shared.requiredFeatures(demoprobe.Probe.flags);",
        SETTER,
        false,
    );
}

#[test]
fn a_method_reference_called_in_a_game_hook_leaves_no_stale_set() {
    check_hook(
        "entity-feature-hook-reference",
        "demoprobe.Callbacks.shared();",
        APPLY,
        false,
    );
}

/// A game hook callback runs behind a wrapper around the jar's host. It shares the statics, so
/// it can hold a builder an entrypoint made and one another entrypoint finishes.
fn check_hook(test: &str, body: &str, skipped: &str, arbitrary_body: bool) {
    let mixin = r#"package demo;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@org.spongepowered.asm.mixin.Mixin(net.minecraft.server.level.ServerPlayer.class)
public class TickMixin {
    @Inject(method = "tick", at = @At("TAIL"))
    private static void tick(CallbackInfo ci) {
        BODY
    }
}"#
    .replace("BODY", body);
    let mut sources = SOURCES.to_vec();
    sources.extend([
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            r#"package org.spongepowered.asm.mixin;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface Mixin { Class<?>[] value(); }"#,
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            r#"package org.spongepowered.asm.mixin.injection;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface At { String value(); }"#,
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            r#"package org.spongepowered.asm.mixin.injection;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface Inject { String[] method(); At[] at(); }"#,
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo {}",
        ),
        (
            "net/minecraft/server/level/ServerPlayer.java",
            "package net.minecraft.server.level; public class ServerPlayer {}",
        ),
        ("demo/TickMixin.java", mixin.as_str()),
    ]);
    let fixture = Fixture::build_with_mod_json_and_extra(
        test,
        &sources,
        r#"{"schemaVersion":1,"id":"featureprobe","version":"1","mixins":["demo.mixins.json"]}"#,
        &[(
            "demo.mixins.json",
            br#"{"required":true,"package":"demo","mixins":["TickMixin"]}"#,
        )],
    );
    let jar = &fixture.jar;
    let hooks = jar
        .register_game_hooks(&jar.plan_load_time_weave_with_game_hooks(MixinSide::Server))
        .unwrap();
    for fired in [false, true] {
        let mut host = counted_host(&fixture);
        assert_eq!(run(&fixture, "prepare", &mut host).unwrap(), Value::Int(0));
        if fired {
            let player = Value::Ref(Some("player/7".into()));
            jar.run_game_hook(&hooks, "player_tick", Some(player), &[], &mut host)
                .unwrap();
            assert_counts(&host, &[skipped, FLAGS]);
        }
        if fired && arbitrary_body {
            let result = run(&fixture, "finish", &mut host);
            assert!(
                matches!(&result, Err(NativeError::UnknownHostCall(call)) if call.name=="build"),
                "{result:?}"
            );
            assert!(host.registrations().is_empty());
            continue;
        }
        assert_eq!(run(&fixture, "finish", &mut host).unwrap(), Value::Int(0));
        assert_eq!(host.registrations().len(), 1);
        if fired {
            assert_counts(&host, &[GETTER, skipped, FLAGS]);
        } else {
            assert_counts(&host, &[FLAGS]);
        }
    }
}

#[test]
fn external_references_and_reflection_leave_unrelated_builders_alone() {
    let fixture = Fixture::build("entity-feature-independent", SOURCES);
    for method in ["harmless", "reflectedObject"] {
        let mut host = counted_host(&fixture);
        assert_eq!(run(&fixture, "prepare", &mut host).unwrap(), Value::Int(0));
        assert_eq!(
            run_callback(&fixture, method, &mut host).unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            run(&fixture, "finish", &mut host).unwrap(),
            Value::Int(0),
            "{method}"
        );
        assert_eq!(host.registrations().len(), 1);
        assert!(
            !host
                .unknown_host_calls()
                .iter()
                .any(|(key, _)| key == GETTER)
        );
    }
}

#[test]
fn a_refused_predicate_cannot_leave_a_static_builder_exact() {
    let fixture = Fixture::build("entity-feature-predicate", SOURCES);
    let mut host = counted_host(&fixture);
    assert_eq!(run(&fixture, "prepare", &mut host).unwrap(), Value::Int(0));
    let result = run_callback(&fixture, "predicate", &mut host);
    assert!(
        matches!(result, Err(NativeError::UnknownValueUsed { .. })),
        "{result:?}"
    );
    let result = run(&fixture, "finish", &mut host);
    assert!(
        matches!(&result,Err(NativeError::UnknownHostCall(call)) if call.name=="build"),
        "{result:?}"
    );
    assert!(host.registrations().is_empty());
}

#[test]
fn primitive_static_fields_do_not_exhaust_the_builder_walk() {
    let mut sources = SOURCES.to_vec();
    let callbacks = sources
        .iter_mut()
        .find(|(path, _)| path.ends_with("Callbacks.java"))
        .unwrap();
    let fields = (0..4200)
        .map(|i| format!("static int n{i} = 1;"))
        .collect::<String>();
    let large = callbacks.1.replacen(
        "public class Callbacks {",
        &format!("public class Callbacks {{{fields}"),
        1,
    );
    callbacks.1 = &large;
    let fixture = Fixture::build("entity-feature-statics", &sources);
    let mut host = counted_host(&fixture);
    assert_eq!(
        run_callback(&fixture, "lambdaSibling", &mut host).unwrap(),
        Value::Int(1)
    );
}

#[test]
fn a_skipped_lambda_in_a_game_hook_reaches_statics() {
    check_hook(
        "entity-feature-hook-lambda",
        "demoprobe.Callbacks.sharedLambda();",
        "java/util/function/Consumer#accept(Ljava/lang/Object;)V",
        true,
    );
}

#[test]
fn an_opaque_attachment_only_forgets_attachments() {
    let fixture = Fixture::build("entity-feature-attachment", SOURCES);
    for method in ["vehicle", "passengers", "attachment"] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(matches!(result, Ok(Value::Int(1))), "{method}: {result:?}");
        assert_eq!(host.registrations().len(), 1);
        assert_eq!(host.unknown_host_call_count(), 2, "{method}");
        assert!(
            host.entity_type_attachments(&host.registrations()[0].value)
                .is_none()
        );
    }
}

#[test]
fn reflection_skips_can_reach_a_jar_override_or_captured_method() {
    let fixture = Fixture::build("entity-reflected-override", SOURCES);
    for (method, count) in [
        ("reflectedOverride", 2),
        ("reflectedOverrideArray", 3),
        ("reflectedArgument", 2),
        ("reflectedReference", 3),
        ("reflectedUnbound", 3),
    ] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(
            matches!(&result, Err(NativeError::UnknownHostCall(call))
                if call.owner == "net/minecraft/world/entity/EntityType$Builder" && call.name == "build"),
            "{method}: {result:?}"
        );
        assert!(host.registrations().is_empty(), "{method}");
        assert_eq!(host.unknown_host_call_count(), count, "{method}");
    }

    for (method, count) in [
        ("reflectedSibling", 1),
        ("reflectedNotCalled", 0),
        ("reflectedLibrary", 2),
        ("reflectedComparison", 2),
        ("reflectedString", 1),
    ] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(matches!(result, Ok(Value::Int(1))), "{method}: {result:?}");
        assert_eq!(host.registrations().len(), 1, "{method}");
        assert_eq!(host.unknown_host_call_count(), count, "{method}");
    }
}

#[test]
fn unreadable_passenger_arrays_only_forget_later_attachments() {
    let fixture = Fixture::build("entity-passenger-array", SOURCES);
    for method in ["passengerHeights", "passengerPoints"] {
        let mut host = counted_host(&fixture);
        let result = run_callback(&fixture, method, &mut host);
        assert!(matches!(result, Ok(Value::Int(1))), "{method}: {result:?}");
        let [early, later, other] = host.registrations() else {
            panic!("{method}")
        };
        assert!(host.entity_type_attachments(&early.value).is_some());
        assert!(
            host.entity_type_attachments(&later.value).is_none(),
            "{method}"
        );
        assert!(host.entity_type_attachments(&other.value).is_some());
        let setter = "net/minecraft/world/entity/EntityType$Builder#passengerAttachments(";
        assert_eq!(
            host.unknown_host_calls()
                .iter()
                .filter(|(name, _)| name.starts_with(setter))
                .map(|(_, n)| *n)
                .sum::<usize>(),
            1,
            "{method}"
        );
    }
    let mut host = counted_host(&fixture);
    assert_eq!(
        run_callback(&fixture, "passengerNull", &mut host).unwrap(),
        Value::Int(1)
    );
    assert!(
        host.entity_type_attachments(&host.registrations()[0].value)
            .is_some()
    );
    assert_counts(&host, &[]);
}
