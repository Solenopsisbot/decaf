package decaf.rt;

import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Objects;
import java.util.function.Supplier;
import java.util.function.UnaryOperator;

/**
 * Fabric data attachments on one server player life, run as fabric-data-attachment-api-v1
 * 2.2.37 (fabric-api 0.168.0+26.3) runs them on an {@code Entity}.
 *
 * <p>In the real game {@code AttachmentTargetsMixin} gives every entity a private
 * {@code IdentityHashMap<AttachmentType<?>, Object> dataAttachments}, made on the first non-null
 * {@code setAttached}, and the {@code AttachmentTarget} interface's defaults compose every other
 * member out of {@code getAttached}/{@code setAttached}. On HotSpot every one of those members is
 * a shim stub that reaches the bridge, and the host model cannot run the mod's
 * {@code Supplier}/{@code UnaryOperator}. So the bridge ({@code fabric_attachment.rs}, "Holder
 * calls") checks the receiver is the running server's player of a known life and the type is a
 * registered, verified attachment type, then calls {@link #call} here with no bridge state held:
 * the mod's lambdas run on this thread, and their own shim calls re-enter the bridge as any Java
 * code's do. One {@link Target} per player life, as one map per {@code ServerPlayer} object.
 *
 * <p>Each branch below is the pinned bytecode's, in its order (javap of the jar, cited per
 * method). The helpful NullPointerException texts are spelled out because this runtime is built
 * without local variable tables, and the JVM would otherwise name {@code <parameter2>} where
 * Fabric's own frames (compiled with them) name the local.
 *
 * <p>What the bridge cannot do exactly is counted, never dropped: a change Fabric would sync to
 * clients ({@link Target#syncs}), a set whose {@code onAttachedSet} listeners did not run
 * ({@link Target#unheard}), a persistent type's first value on a life, whose save Fabric owes
 * from then on at every player save, autosave and {@code /save-all} included, none of which
 * HotSpot hears ({@link Target#owedNew}), and the persistent values Fabric would save
 * ({@link #unsaved}). The bridge drains the first three after each call ({@link #drain}) and
 * counts the last at the save points it hears (a logout, the server stopping).
 */
public final class Attachments {
    private Attachments() {}

    /** {@code AttachmentType.copyOnDeath()}: kept through a death's respawn ({@link #transfer}). */
    public static final int COPY_ON_DEATH = 1;
    /** {@code AttachmentType.isSynced()}: the builder's {@code syncWith} ran. */
    public static final int SYNCED = 2;
    /** {@code AttachmentType.isPersistent()}: the builder's {@code persistent} ran. */
    public static final int PERSISTENT = 4;

    // The members, as fabric_attachment.rs's TargetOp numbers them.
    static final int GET = 0;
    static final int GET_OR_THROW = 1;
    static final int GET_OR_SET = 2;
    static final int GET_OR_CREATE = 3;
    static final int GET_OR_CREATE_DEFAULT = 4;
    static final int GET_OR_ELSE = 5;
    static final int GET_OR_GET = 6;
    static final int SET = 7;
    static final int HAS = 8;
    static final int REMOVE = 9;
    static final int MODIFY = 10;

    /** One player life's attachments: the mixin's fields, plus what the bridge must count. */
    public static final class Target {
        /** {@code dataAttachments}: null until the first non-null set, as the mixin's. */
        private IdentityHashMap<Object, Object> data;
        /** Each type's flags as the bridge read them from its carrier, by type identity. */
        private final IdentityHashMap<Object, Integer> flags = new IdentityHashMap<>();
        /** Types whose {@code onAttachedSet(type)} event a mod asked this target for. */
        private IdentityHashMap<Object, Boolean> listened;
        /** Changes Fabric would have synced since the last {@link #drain}. */
        private int syncs;
        /** Sets since the last {@link #drain} whose {@code onAttachedSet} listeners did not run. */
        private int unheard;
        /** Persistent types that have held a value on this life (each counted once). */
        private IdentityHashMap<Object, Boolean> owed;
        /** Persistent types whose first value on this life came since the last {@link #drain}. */
        private int owedNew;
    }

    /** A new life's empty target (the mixin's constructor leaves every field null). */
    public static Target target() {
        return new Target();
    }

    /**
     * One {@code AttachmentTarget} member on {@code t}. {@code flags} are {@code type}'s
     * ({@link #COPY_ON_DEATH}, {@link #SYNCED}, {@link #PERSISTENT}); {@code arg} is the member's
     * second argument, or for {@link #GET_OR_CREATE_DEFAULT} the type's {@code initializer()}.
     * A boolean answer is a {@link Boolean}, which the shim's {@code Bridge.unZ} reads.
     */
    public static Object call(Target t, int op, Object type, int flags, Object arg) {
        t.flags.put(type, flags);
        switch (op) {
            case GET:
                return get(t, type);
            case GET_OR_THROW:
                // getAttachedOrThrow @0-9: requireNonNull(getAttached(type), "No value was attached")
                return Objects.requireNonNull(get(t, type), "No value was attached");
            case GET_OR_SET: {
                // getAttachedOrSet @0-31: the default is checked before the read.
                Objects.requireNonNull(arg, "default value cannot be null");
                Object attached = get(t, type);
                if (attached != null) {
                    return attached;
                }
                set(t, type, arg);
                return arg;
            }
            case GET_OR_CREATE_DEFAULT:
                // getAttachedOrCreate(type) @0-29: the initializer is read first, so a type without
                // one throws even when a value is attached.
                if (arg == null) {
                    throw new IllegalArgumentException(
                            "Single-argument getAttachedOrCreate is reserved for attachment types with default initializers");
                }
                return getOrCreate(t, type, arg);
            case GET_OR_CREATE:
                return getOrCreate(t, type, arg);
            case GET_OR_ELSE: {
                // getAttachedOrElse @0-17
                Object attached = get(t, type);
                return attached == null ? arg : attached;
            }
            case GET_OR_GET: {
                // getAttachedOrGet @0-29: the supplier is checked before the read.
                Objects.requireNonNull(arg, "default value supplier cannot be null");
                Object attached = get(t, type);
                return attached == null ? ((Supplier<?>) arg).get() : attached;
            }
            case SET:
                return set(t, type, arg);
            case HAS:
                // AttachmentTargetsMixin.hasAttached @0-23
                return t.data != null && t.data.containsKey(type);
            case REMOVE:
                // removeAttached: setAttached(type, null)
                return set(t, type, null);
            case MODIFY: {
                // modifyAttached @0-20: setAttached(type, modifier.apply(getAttached(type))), whose
                // answer is setAttached's: the PREVIOUS value, not the new one.
                Object current = get(t, type);
                if (arg == null) {
                    throw new NullPointerException(
                            "Cannot invoke \"java.util.function.UnaryOperator.apply(Object)\" because \"modifier\" is null");
                }
                @SuppressWarnings("unchecked")
                UnaryOperator<Object> modifier = (UnaryOperator<Object>) arg;
                return set(t, type, modifier.apply(current));
            }
            default:
                throw new IllegalArgumentException("attachment op " + op);
        }
    }

    /** AttachmentTargetsMixin.getAttached @0-19 */
    private static Object get(Target t, Object type) {
        return t.data == null ? null : t.data.get(type);
    }

    /** getAttachedOrCreate(type, initializer) @0-39 */
    private static Object getOrCreate(Target t, Object type, Object initializer) {
        Object attached = get(t, type);
        if (attached != null) {
            return attached;
        }
        if (initializer == null) {
            throw new NullPointerException(
                    "Cannot invoke \"java.util.function.Supplier.get()\" because \"initializer\" is null");
        }
        Object initialized = Objects.requireNonNull(((Supplier<?>) initializer).get(),
                "initializer result cannot be null");
        set(t, type, initialized);
        return initialized;
    }

    /**
     * AttachmentTargetsMixin.setAttached @0-162: a null value removes (and never makes the map),
     * anything else puts, making the map on first use; the answer is the previous value. Then the
     * target's {@code onAttachedSet} event for the type fires, if a mod asked for it (here:
     * counted, {@link Target#unheard}); and when the value changed ({@code Objects.equals}, which
     * runs the mod's own {@code equals}), {@code fabric_markChanged} (a no-op on an entity:
     * {@code AttachmentTargetImpl}'s default, which no entity mixin overrides) and, on a server
     * entity of a synced type, an {@code AttachmentChange} sent through {@code fabric_syncChange}
     * (here: counted, {@link Target#syncs}).
     */
    private static Object set(Target t, Object type, Object value) {
        Object old;
        if (value == null) {
            old = t.data == null ? null : t.data.remove(type);
        } else {
            if (t.data == null) {
                t.data = new IdentityHashMap<>();
            }
            old = t.data.put(type, value);
        }
        if (t.listened != null && t.listened.containsKey(type)) {
            t.unheard++;
        }
        // From a persistent type's first value on, Fabric's EntityMixin writes it through the
        // type's codec at every save of this player (PlayerList#saveAll on the autosave interval,
        // /save-all, a logout, the stop). HotSpot hears only the last two, so the save that is
        // owed is counted now, once per type and life (wave 1220 P11 review, P1-2).
        if (value != null && (t.flags.getOrDefault(type, 0) & PERSISTENT) != 0) {
            if (t.owed == null) {
                t.owed = new IdentityHashMap<>();
            }
            if (t.owed.put(type, Boolean.TRUE) == null) {
                t.owedNew++;
            }
        }
        if (!Objects.equals(old, value) && (t.flags.getOrDefault(type, 0) & SYNCED) != 0) {
            t.syncs++;
        }
        return old;
    }

    /**
     * A mod asked {@code t} for {@code onAttachedSet(type)}: Fabric would make the per-type event
     * and invoke its listeners on every later set of that type on this target. The bridge counts
     * the request itself; every later set is counted here too ({@link Target#unheard}).
     */
    public static void listen(Target t, Object type) {
        if (t.listened == null) {
            t.listened = new IdentityHashMap<>();
        }
        t.listened.put(type, Boolean.TRUE);
    }

    /**
     * The counts since the last drain and zero them, with how many persistent values {@code t}
     * holds now: {@code {syncs, unheard, unsaved(t), owedNew}}. The bridge keeps the third for the
     * save points it hears, which come with no Java call of their own.
     */
    public static int[] drain(Target t) {
        int[] counts = {t.syncs, t.unheard, unsaved(t), t.owedNew};
        t.syncs = 0;
        t.unheard = 0;
        t.owedNew = 0;
        return counts;
    }

    /**
     * {@code AttachmentTargetImpl.transfer(original, target, isDeath)} @0-104, which
     * {@code AttachmentEntrypoint} runs at {@code ServerPlayerEvents.AFTER_RESPAWN} (with
     * {@code isDeath = !alive}): every entry of the original's map, in the map's own order, is
     * set on the new target by reference, unless this is a death and the type is not
     * {@code copyOnDeath}. The sets are {@code setAttached}'s, so a synced type's change counts.
     * {@code fabric_clearDeferredSyncChanges} then drops the target's deferred changes, which
     * this target never holds (nothing is sent).
     */
    public static void transfer(Target original, Target target, boolean isDeath) {
        Map<Object, Object> attachments = original.data;
        if (attachments == null) {
            return;
        }
        for (Map.Entry<Object, Object> entry : attachments.entrySet()) {
            Object type = entry.getKey();
            int flags = original.flags.getOrDefault(type, 0);
            if (!isDeath || (flags & COPY_ON_DEATH) != 0) {
                target.flags.put(type, flags);
                set(target, type, entry.getValue());
            }
        }
    }

    /**
     * How many persistent types hold a value on {@code t}: what Fabric's {@code EntityMixin}
     * would write through each type's codec when the player is saved
     * ({@code fabric_writeAttachmentsToNbt}). The codec does not run on HotSpot, so the bridge
     * counts these at each save point it hears instead of saving them.
     */
    public static int unsaved(Target t) {
        if (t.data == null) {
            return 0;
        }
        int n = 0;
        for (Object type : t.data.keySet()) {
            if ((t.flags.getOrDefault(type, 0) & PERSISTENT) != 0) {
                n++;
            }
        }
        return n;
    }
}
