package demo;

import java.util.*;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.network.chat.Component;
import net.minecraftforge.eventbus.api.Event;
import net.minecraftforge.eventbus.api.IEventBus;

public final class Probe {
    public static int blockPos(int count, BlockPos pos) {
        int sum = 0;
        for (int i = 0; i < count; i++) sum += pos.getX();
        return sum;
    }

    public static int registry(int count, Registry registry, Identifier key) {
        int found = 0;
        for (int i = 0; i < count; i++) if (registry.containsKey(key)) found++;
        return found;
    }

    public static int event(int count, IEventBus bus, Event event) {
        int cancelled = 0;
        for (int i = 0; i < count; i++) if (bus.post(event)) cancelled++;
        return cancelled;
    }

    public static int component(int count) {
        int built = 0;
        for (int i = 0; i < count; i++) if (Component.literal("hello") != null) built++;
        return built;
    }

    public static int collection(int count) {
        List<String> list = Collections.singletonList("x");
        int sum = 0;
        for (int i = 0; i < count; i++) sum += list.size();
        return sum;
    }

    public static String run() {
        return Integer.toString(collection(128));
    }

    public static void main(String[] args) {
        System.out.println(run());
    }
}
