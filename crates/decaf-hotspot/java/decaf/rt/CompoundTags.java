package decaf.rt;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.Map;

/**
 * A {@code CompoundTag} a mod built itself, run on the shim's own {@code private final Map tags},
 * as 26.3's bodies run it ({@code javap -c -p net.minecraft.nbt.CompoundTag}).
 *
 * <p>The host has no contents for such a tag: {@code new CompoundTag()} was one counted call, and
 * {@code copy()} an unknown value whose first use was refused. But the contents are known, because
 * the mod's own code made every one of them. The bridge's {@code call} native
 * ({@code bridge/mod.rs}, {@code Fast::CompoundTag}) asks {@link #call} first, with no bridge
 * state held.
 *
 * <p><b>Only while nothing else can have changed it.</b> A null {@code tags} field means the
 * contents are not known here, and every member then takes its route, counted, as before. That is
 * so for a tag the host made, and for a placeholder. It becomes so for good ({@link #forget}) the
 * first time the tag crosses to the host, as the receiver of a member this class does not run
 * ({@code putString}, {@code merge}, {@code store}, a getter that finds an entry) or as another
 * call's argument: the real method may have changed the tag, and the host does not say how.
 *
 * <p>An {@code int} the mod put is kept as an {@link OwnInt}, which is no {@code Tag} and never
 * leaves this class: the shim's {@code IntTag} could only be made by the host. {@code putInt} runs
 * here only while the bridge allows it ({@code bridge/own_tag_ints.rs}). A call that would hand
 * the entry out ({@code get}, {@code remove}, or a {@code put} over it) or copy it takes its route,
 * and the tag is unknown from then on. {@link #ints} is the one reader.
 *
 * <p>After a counted call has answered a number, the bridge asks for {@link #PUT_INT_LITERAL}
 * or {@link #PUT_INT_PROVEN} instead: the number is kept only if {@link TagLiterals} shows it, and
 * so is a tag that holds one when {@code ints} reads it.
 */
public final class CompoundTags {
    private CompoundTags() {}

    // The members, as bridge/mod.rs's COMPOUND_TAG_OPS numbers them.
    static final int INIT = 0;
    static final int INIT_MAP = 1;
    static final int COPY = 2;
    static final int CONTAINS = 3;
    static final int GET = 4;
    static final int PUT = 5;
    static final int REMOVE = 6;
    static final int SIZE = 7;
    static final int IS_EMPTY = 8;
    static final int GET_OR = 9;
    static final int PUT_INT = 10;
    /** {@code putInt} once a counted call has answered a number. No route has this one. */
    static final int PUT_INT_LITERAL = 11;
    /** The same, while {@code DyeColor.getId} is exact: a dye constant's id is proven too. */
    static final int PUT_INT_PROVEN = 12;

    /**
     * An entry {@code putInt} made: what {@code IntTag.valueOf(value)} holds. {@code literal} is
     * whether it was kept by {@link #PUT_INT_LITERAL} or {@link #PUT_INT_PROVEN}.
     */
    private record OwnInt(int value, boolean literal) {}

    /**
     * The map of {@code new CompoundTag()}. Only this one takes an {@link OwnInt}: the mod may
     * hold the map it gave {@code CompoundTag(Map)}, and would find the record in it.
     */
    private static final class OwnMap extends HashMap<Object, Object> {
        private static final long serialVersionUID = 1L;
    }

    private static final String COMPOUND = "net.minecraft.nbt.CompoundTag";
    private static final String LIST = "net.minecraft.nbt.ListTag";
    /** NBT's own nesting limit ({@code NbtAccounter}). A deeper tag, or a cycle, is not walked. */
    private static final int MAX_DEPTH = 512;

    /**
     * The shim's {@code tags} (or {@code ListTag}'s {@code list}). Null when it cannot be had:
     * reflection resolves every field's type, and a runtime may lack one ({@code Logger}). No
     * contents are ever known then, so every member takes its route.
     */
    private static final ClassValue<Field> CONTENTS = new ClassValue<>() {
        @Override protected Field computeValue(Class<?> type) {
            try {
                Field field = type.getDeclaredField(type.getName().equals(COMPOUND) ? "tags" : "list");
                field.setAccessible(true);
                return field;
            } catch (NoSuchFieldException | LinkageError e) {
                return null;
            }
        }
    };

    /**
     * One member on {@code tag}. Answers {@code args} itself, which no member can answer, when the
     * call must take its route instead; nothing has changed then.
     */
    public static Object call(int op, Object tag, Object[] args) throws Throwable {
        // An unknown operand is the route's to refuse, a null value included in what it may be.
        for (Object arg : args) {
            if (Placeholders.isPlaceholder(arg)) return args;
        }
        if (op == INIT || op == INIT_MAP) {
            // CompoundTag() is this(new HashMap()); CompoundTag(Map) is this.tags = tags. Another
            // map class could run a mod's code from forget(), which holds the bridge.
            Object map = op == INIT ? new OwnMap() : args[0];
            Field field = CONTENTS.get(tag.getClass());
            if (field == null || map == null
                    || op == INIT_MAP && map.getClass() != HashMap.class) return args;
            field.set(tag, map);
            return null;
        }
        Map<Object, Object> tags = tags(tag);
        if (tags == null) return args;
        switch (op) {
            case COPY:
                return copyable(tag, 0) ? copy(tag) : args;
            case CONTAINS:
                return tags.containsKey(args[0]);
            case GET: {
                Object entry = tags.get(args[0]);
                return entry instanceof OwnInt ? args : entry;
            }
            case PUT:
                // Vanilla stores a null, NeoForge throws: the route's.
                return args[1] == null || tags.get(args[0]) instanceof OwnInt
                        ? args : tags.put(args[0], args[1]);
            case REMOVE:
                return tags.get(args[0]) instanceof OwnInt ? args : tags.remove(args[0]);
            case SIZE:
                return tags.size();
            case IS_EMPTY:
                return tags.isEmpty();
            case GET_OR:
                // getBooleanOr, getIntOr, getStringOr: no entry is no NumericTag or StringTag, so
                // the fallback. An entry's value is the host's to read.
                return tags.containsKey(args[0]) ? args : args[1];
            case PUT_INT:
                // tags.put(key, IntTag.valueOf(value)), and the old entry is dropped.
                if (!(tags instanceof OwnMap) || !(args[1] instanceof Integer value)) return args;
                tags.put(args[0], new OwnInt(value, false));
                return null;
            case PUT_INT_LITERAL:
            case PUT_INT_PROVEN:
                if (!(tags instanceof OwnMap) || !(args[1] instanceof Integer constant)
                        || !TagLiterals.put(args[0], constant, op == PUT_INT_PROVEN)) return args;
                tags.put(args[0], new OwnInt(constant, true));
                return null;
            default:
                throw new IllegalArgumentException("CompoundTag op " + op);
        }
    }

    /**
     * The entries of {@code tag} as key, {@code Integer}, key, ... when it is a non-empty tag
     * whose contents are known and all {@code int}s under real keys. Null otherwise. With an
     * {@code int} kept after a counted number, the {@code CustomData.of} being answered must be
     * one {@link TagLiterals} shows to hold exactly these; {@code dyeIds} is whether a dye
     * constant's id counts as shown. Changes nothing, and runs with the bridge's state held, so it
     * only touches JDK classes and that record.
     */
    public static Object[] ints(Object tag, boolean dyeIds) throws IllegalAccessException {
        if (tag == null || !tag.getClass().getName().equals(COMPOUND)) return null;
        Map<Object, Object> tags = tags(tag);
        if (tags == null || tags.isEmpty()) return null;
        ArrayList<Object> out = new ArrayList<>();
        HashMap<String, Integer> contents = new HashMap<>();
        boolean literal = false;
        for (Map.Entry<Object, Object> entry : tags.entrySet()) {
            if (!(entry.getKey() instanceof String key)
                    || !(entry.getValue() instanceof OwnInt own)) return null;
            out.add(key);
            out.add(own.value());
            contents.put(key, own.value());
            literal |= own.literal();
        }
        return literal && !TagLiterals.data(contents, dyeIds) ? null : out.toArray();
    }

    private static Object contents(Object tag) throws IllegalAccessException {
        Field field = CONTENTS.get(tag.getClass());
        return field == null ? null : field.get(tag);
    }

    @SuppressWarnings("unchecked")
    private static Map<Object, Object> tags(Object tag) throws IllegalAccessException {
        return (Map<Object, Object>) contents(tag);
    }

    /** Whether {@code tag} holds only compounds whose contents are known, all the way down. */
    private static boolean copyable(Object tag, int depth) throws IllegalAccessException {
        Map<Object, Object> tags = tags(tag);
        if (tags == null || depth > MAX_DEPTH) return false;
        for (Object child : tags.values()) {
            // Every other tag's copy() is the host's.
            if (child == null || child.getClass() != tag.getClass() || !copyable(child, depth + 1)) {
                return false;
            }
        }
        return true;
    }

    /** copy() @0-31: a new HashMap of each entry's copy(), then {@code new CompoundTag(map)}. */
    private static Object copy(Object tag) throws Throwable {
        HashMap<Object, Object> copied = new HashMap<>();
        for (Map.Entry<Object, Object> entry : tags(tag).entrySet()) {
            copied.put(entry.getKey(), copy(entry.getValue()));
        }
        Constructor<?> constructor = tag.getClass().getDeclaredConstructor(Map.class);
        constructor.setAccessible(true);
        try {
            // The shim's constructor re-enters the bridge, which answers it with INIT_MAP.
            return constructor.newInstance(copied);
        } catch (InvocationTargetException e) {
            throw e.getCause();
        }
    }

    /**
     * {@code object}, a {@code CompoundTag} or {@code ListTag}, crosses to the host for the first
     * time: from now on the host may change it, and every compound in it, unseen. Runs with the
     * bridge's state held, so it only walks JDK collections. A compound added to a
     * {@code ListTag} after that list crossed is not found here.
     */
    public static void forget(Object object) throws IllegalAccessException {
        ArrayList<Object> pending = new ArrayList<>();
        pending.add(object);
        IdentityHashMap<Object, Boolean> lists = new IdentityHashMap<>();
        while (!pending.isEmpty()) {
            Object tag = pending.removeLast();
            if (tag == null) continue;
            String name = tag.getClass().getName();
            if (name.equals(COMPOUND)) {
                Map<Object, Object> tags = tags(tag);
                if (tags == null) continue;
                // Cleared before its children are walked, so a cycle ends here.
                CONTENTS.get(tag.getClass()).set(tag, null);
                pending.addAll(tags.values());
            } else if (name.equals(LIST) && lists.put(tag, Boolean.TRUE) == null
                    && contents(tag) instanceof ArrayList<?> elements
                    && elements.getClass() == ArrayList.class) {
                pending.addAll(elements);
            }
        }
    }
}
