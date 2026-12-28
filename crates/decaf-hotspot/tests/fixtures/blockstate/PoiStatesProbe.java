package fixture.blocks;

import decaf.rt.sandbox.Tweaks;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.TagKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;

/** Operands of {@code PoiTypes.registerBlockStates} and the two reads of its map. */
public final class PoiStatesProbe {
    private PoiStatesProbe() {}

    /** A holder of the mod's own: the game stores it and calls nothing on it. */
    static final class Held extends Holder.Reference<PoiType> {
        Held() {
            super(Type.STAND_ALONE, null, null, null);
        }
    }

    /** Its iteration is mod code. */
    static final class Odd extends LinkedHashSet<BlockState> {}

    public static Object holder() {
        return new Held();
    }

    private static List<BlockState> all(Block block) {
        return block.getStateDefinition().getPossibleStates();
    }

    /** A type of the mod's own: its constructor is answered, or counted when asked. */
    public static Object type(Block block, boolean counted) {
        Set<BlockState> set = counted ? new Odd() : new LinkedHashSet<>();
        set.add(all(block).getFirst());
        return new PoiType(set, 1, 1);
    }

    @SuppressWarnings("unchecked")
    public static Object tag(Object registry) {
        return TagKey.create((ResourceKey<? extends Registry<Block>>) registry, Identifier.parse("demo:tag"));
    }

    /** States {@code from} to {@code to} in that order, with a null element or a subclass if asked. */
    public static Object states(Block block, int from, int to, String kind) {
        Set<BlockState> set = kind.equals("subclass") ? new Odd() : new LinkedHashSet<>();
        set.addAll(all(block).subList(from, to));
        if (kind.equals("null")) set.add(null);
        return set;
    }

    /** Each of those states answers {@code holder}, by identity. */
    public static void holds(Block block, int from, int to, Object holder) {
        for (BlockState state : all(block).subList(from, to)) {
            Optional<Holder<PoiType>> found = PoiTypes.forState(state);
            if (found.orElseThrow() != holder || !PoiTypes.hasPoi(state)) {
                throw new AssertionError("point of interest of " + from + ".." + to);
            }
        }
    }

    /** One read each. The caller reads the counts. */
    public static void read(Block block, int at, boolean has) {
        BlockState state = all(block).get(at);
        if (has) PoiTypes.hasPoi(state);
        else PoiTypes.forState(state);
    }

    private static MethodHandle site(MethodType type) {
        return Tweaks.counted(MethodHandles.lookup(), "TYPE_BY_STATE", type,
                "net/minecraft/world/entity/ai/village/poi/PoiTypes", "TYPE_BY_STATE", ":Ljava/util/Map;", 0)
                .getTarget();
    }

    /** What a {@code getstatic TYPE_BY_STATE} opened by an access widener becomes. */
    @SuppressWarnings("unchecked")
    public static Object map() throws Throwable {
        return (Map<Object, Object>) site(MethodType.methodType(Map.class)).invoke();
    }

    /** What the same read becomes where only a put with a dropped result receives it. */
    public static Object receiver() {
        return Tweaks.poiMapReceiver();
    }

    /** A {@code putstatic} of the same field. */
    public static void replace() throws Throwable {
        site(MethodType.methodType(void.class, Map.class)).invoke((Map<?, ?>) new HashMap<>());
    }

    public static Object state(Block block, int at) {
        return all(block).get(at);
    }

    /** Put state {@code at}: null for -1, and no block state for -2. */
    @SuppressWarnings("unchecked")
    public static Object put(Object map, Block block, int at, Object holder) {
        Object state = at == -1 ? null : at == -2 ? "state" : all(block).get(at);
        return ((Map<Object, Object>) map).put(state, holder);
    }

    /** One use of the map that is not a put. */
    @SuppressWarnings("unchecked")
    public static void use(Object object, Block block, String what) {
        Map<Object, Object> map = (Map<Object, Object>) object;
        BlockState state = all(block).getFirst();
        switch (what) {
            case "get" -> map.get(state);
            case "containsKey" -> map.containsKey(state);
            case "size" -> map.size();
            case "remove" -> map.remove(state);
            case "clear" -> map.clear();
            case "putIfAbsent" -> map.putIfAbsent(state, null);
            case "putAll" -> map.putAll(Map.of());
            case "entrySet" -> map.entrySet();
            case "copy" -> new HashMap<>(map);
            case "replaceAll" -> map.replaceAll((key, value) -> value);
            default -> throw new IllegalArgumentException(what);
        }
    }
}
