package probe;

import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.Event;
import net.fabricmc.fabric.api.message.v1.ServerMessageDecoratorEvent;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.sounds.SoundEvent;

public final class StaticIdentifierRegistration implements ModInitializer {
    public void onInitialize() {
        var registry = BuiltInRegistries.SOUND_EVENT;
        var id = Event.DEFAULT_PHASE;
        var sound = SoundEvent.createVariableRangeEvent(id);
        if (Registry.register(registry, id, sound) != sound || registry.getKey(sound) != id)
            throw new AssertionError("direct registration lost the static identifier");
        var equal = Identifier.parse("fabric:default");
        if (equal == id || !equal.equals(id) ||
                ResourceKey.create(Registries.SOUND_EVENT, equal).identifier() != id)
            throw new AssertionError("a later equal identifier replaced the static location");

        var first = Identifier.parse("fabric:content");
        var key = ResourceKey.create(Registries.SOUND_EVENT, first);
        var content = ServerMessageDecoratorEvent.CONTENT_PHASE;
        var other = SoundEvent.createVariableRangeEvent(content);
        if (first == content || !first.equals(content) ||
                Registry.register(registry, content, other) != other || registry.getKey(other) != first ||
                ResourceKey.create(Registries.SOUND_EVENT, content) != key || key.identifier() != first)
            throw new AssertionError("a static identifier replaced a live key's first location");

        var styling = ServerMessageDecoratorEvent.STYLING_PHASE;
        var third = SoundEvent.createVariableRangeEvent(styling);
        var holder = Registry.registerForHolder(registry, styling, third);
        if (holder.key().identifier() != styling || registry.getKey(third) != styling ||
                ResourceKey.create(Registries.SOUND_EVENT, Identifier.parse("fabric:styling")) != holder.key())
            throw new AssertionError("holder registration lost the static identifier");
    }
}
