package decaf.rt.mixin.impl;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import org.spongepowered.asm.service.IGlobalPropertyService;
import org.spongepowered.asm.service.IPropertyKey;

/**
 * Mixin's global blackboard: a plain map, as Fabric's own property service is. Mixin finds
 * this service through {@code ServiceLoader}, which would need a {@code META-INF/services}
 * file on the parent class path; {@link MixinWeaver#open} installs it directly instead.
 */
final class Properties implements IGlobalPropertyService {
    private record Key(String name) implements IPropertyKey {}

    private final Map<String, Object> values = new ConcurrentHashMap<>();

    @Override
    public IPropertyKey resolveKey(String name) {
        return new Key(name);
    }

    @Override
    @SuppressWarnings("unchecked")
    public <T> T getProperty(IPropertyKey key) {
        return (T) values.get(((Key) key).name());
    }

    @Override
    public void setProperty(IPropertyKey key, Object value) {
        if (value == null) values.remove(((Key) key).name());
        else values.put(((Key) key).name(), value);
    }

    @Override
    @SuppressWarnings("unchecked")
    public <T> T getProperty(IPropertyKey key, T defaultValue) {
        return (T) values.getOrDefault(((Key) key).name(), defaultValue);
    }

    @Override
    public String getPropertyString(IPropertyKey key, String defaultValue) {
        Object value = values.get(((Key) key).name());
        return value == null ? defaultValue : value.toString();
    }
}
