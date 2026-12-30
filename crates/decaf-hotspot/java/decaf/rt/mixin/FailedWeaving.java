package decaf.rt.mixin;

import decaf.rt.Refused;

import java.util.ArrayList;
import java.util.List;

/**
 * H7: the weave of a launch whose Mixin could not be opened: a second Fabric launch in one
 * JVM (Mixin is a JVM-wide singleton), two mods naming one config, an unreadable config, or
 * an unregistered {@link Counted}. The launcher reports {@link #failure} as a bootstrap
 * failure, so no entrypoint runs; a mod class that loads anyway is refused and counted.
 */
final class FailedWeaving implements Weaving {
    private final String failure;
    private final List<String> counts = new ArrayList<>();

    FailedWeaving(String failure) {
        this.failure = failure;
    }

    @Override
    public synchronized byte[] weave(String name, byte[] bytes) {
        counts.add(name);
        decaf.rt.sandbox.Boundary.noteBufferedLoaderCount();
        throw new Refused("Mixin could not start before " + name + " loaded: " + failure);
    }

    @Override
    public byte[] generate(String name) {
        return null;
    }

    @Override
    public void loaded(String name) {}

    @Override
    public java.util.Map<String, String> keptTargets() {
        return java.util.Map.of();
    }

    @Override
    public synchronized String[] counts() {
        return counts.toArray(String[]::new);
    }

    /** Mixin never selected, so no plugin ran in the JVM (H7 adversarial round). */
    @Override
    public boolean pluginExact(String name) {
        return false;
    }

    @Override
    public String summary() {
        return "{\"weaver\":null,\"failure\":\"" + failure.replace("\\", "\\\\").replace("\"", "\\\"")
                .replaceAll("[\\x00-\\x1f]", " ") + "\"}";
    }

    @Override
    public boolean mixinPackage(String name) {
        return false;
    }

    @Override
    public void start() {}

    @Override
    public String failure() {
        return failure;
    }
}
