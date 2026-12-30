package m;

import java.util.function.ToIntFunction;

import g.Thing;

/** Defined as a hidden class by {@link Reads}. */
public class Peek implements ToIntFunction<Thing> {
    @Override public int applyAsInt(Thing t) {
        return t.age;
    }
}
