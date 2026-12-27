package testprobe;

import decaf.rt.SymbolicCall;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.world.level.saveddata.SavedData;

/** Mods' own {@code SavedData} classes, in the shapes the 26.3 pack has. */
public final class SavedDataFlagProbe {
    private SavedDataFlagProbe() {}

    /** Overrides nothing. */
    static class Data extends SavedData {}

    /** JourneyMap's {@code PlayerData}: its constructor marks it. */
    static final class Marked extends SavedData {
        Marked() {
            setDirty();
        }
    }

    /** A field of its own with the game field's name and type. */
    static final class Shadow extends SavedData {
        boolean dirty = true;
    }

    /** Cardinal Components' {@code CcaSaveData}. */
    static final class Always extends SavedData {
        @Override
        public boolean isDirty() {
            return true;
        }
    }

    /** Sees each value, and passes it on. */
    static final class Relay extends SavedData {
        final List<Boolean> seen = new ArrayList<>();

        @Override
        public void setDirty(boolean dirty) {
            seen.add(dirty);
            super.setDirty(dirty);
        }
    }

    /** Never marked. */
    static final class Swallow extends SavedData {
        @Override
        public void setDirty(boolean dirty) {}
    }

    static final class Stop extends SavedData {
        static final IllegalStateException WHY = new IllegalStateException("mine");

        @Override
        public void setDirty(boolean dirty) {
            throw WHY;
        }
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** 26.3's answers; nothing here is counted. */
    public static void answered() {
        var data = new Data();
        var other = new Data();
        check(!data.isDirty(), "new");
        data.setDirty();
        check(data.isDirty() && !other.isDirty(), "set on one object");
        data.setDirty(true);
        check(data.isDirty(), "set twice");
        data.setDirty(false);
        check(!data.isDirty(), "cleared");
        data.setDirty(true);
        check(data.isDirty(), "set again");

        check(new Marked().isDirty(), "set in the constructor");

        var shadow = new Shadow();
        check(!shadow.isDirty(), "a mod's field is not the game's");
        shadow.dirty = false;
        shadow.setDirty();
        check(shadow.isDirty() && !shadow.dirty, "the game's field is not a mod's");

        var always = new Always();
        always.setDirty(false);
        check(always.isDirty(), "an override of isDirty");

        // setDirty() calls the virtual setDirty(boolean).
        var relay = new Relay();
        relay.setDirty();
        relay.setDirty(false);
        relay.setDirty();
        check(relay.seen.equals(List.of(true, false, true)) && relay.isDirty(), "relayed");
        var swallow = new Swallow();
        swallow.setDirty();
        check(!swallow.isDirty(), "swallowed");

        var stop = new Stop();
        try {
            stop.setDirty();
            throw new AssertionError("no throw");
        } catch (IllegalStateException thrown) {
            check(thrown == Stop.WHY, "the mod's own exception");
        }
        check(!stop.isDirty(), "stopped");
    }

    /** A call as the mod loader links it when the bytecode names the mod's class, not SavedData. */
    private static MethodHandle named(Class<?> owner, String name, MethodType type)
            throws ReflectiveOperationException {
        var lookup = MethodHandles.lookup();
        var original = lookup.findVirtual(owner, name, type);
        return SymbolicCall.bootstrap(lookup, name, original.type(), original,
                owner.getName().replace('.', '/')).dynamicInvoker();
    }

    private static final MethodType MARK = MethodType.methodType(void.class);
    private static final MethodType STORE = MethodType.methodType(void.class, boolean.class);
    private static final MethodType READ = MethodType.methodType(boolean.class);

    /** The same through the mod's own class name; nothing here is counted. */
    public static void answeredByName() throws Throwable {
        var data = new Data();
        var read = named(Data.class, "isDirty", READ);
        check(!(boolean) read.invoke(data), "new");
        named(Data.class, "setDirty", MARK).invoke(data);
        check((boolean) read.invoke(data), "set");
        named(Data.class, "setDirty", STORE).invoke(data, false);
        check(!(boolean) read.invoke(data), "cleared");

        var relay = new Relay();
        named(Relay.class, "setDirty", MARK).invoke(relay);
        check(relay.seen.equals(List.of(true)) && relay.isDirty(), "relayed");
    }

    /** {@code data.setDirty()} by the mod's class name. */
    public static void markByName(Object data) throws Throwable {
        named(Data.class, "setDirty", MARK).invoke((Data) data);
    }
}
