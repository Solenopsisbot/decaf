package demo;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import net.fabricmc.fabric.api.resource.IdentifiableResourceReloadListener;
import net.fabricmc.fabric.api.resource.ResourceManagerHelper;
import net.fabricmc.fabric.api.resource.ResourceReloadListenerKeys;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.fabricmc.fabric.api.resource.v1.reloader.ResourceReloaderKeys;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.PreparableReloadListener;

/** Identified reload listeners whose answers live in their own Java fields. */
public final class ReloadListenerProbe {
    /** The shape of MoogsStructureLib's {@code FabricReloadListener}: the default dependencies. */
    static class Plain implements IdentifiableResourceReloadListener {
        Identifier id;

        Plain(Identifier id) {
            this.id = id;
        }

        @Override
        public Identifier getFabricId() {
            return id;
        }

        @Override
        public CompletableFuture<Void> reload(PreparableReloadListener.SharedState state, Executor prepare,
                PreparableReloadListener.PreparationBarrier barrier, Executor apply) {
            throw new AssertionError("nothing reloads");
        }
    }

    static final class Ordered extends Plain {
        final List<String> calls = new ArrayList<>();
        final Collection<Identifier> dependencies;

        Ordered(Identifier id, Collection<Identifier> dependencies) {
            super(id);
            this.dependencies = dependencies;
        }

        @Override
        public Identifier getFabricId() {
            calls.add("id");
            return id;
        }

        @Override
        public Collection<Identifier> getFabricDependencies() {
            calls.add("dependencies");
            return dependencies;
        }
    }

    static Identifier id(String path) {
        return Identifier.fromNamespaceAndPath("demo", path);
    }

    /** The accessor the mod loader rewrites a {@code getstatic} to; this class is not rewritten. */
    static Identifier key(Class<?> owner, String name) {
        try {
            return (Identifier) owner.getMethod("$decaf$get$" + name).invoke(null);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    static String thrown(Runnable run) {
        try {
            run.run();
            return "none";
        } catch (IllegalStateException | IllegalArgumentException | NullPointerException e) {
            return e.getClass().getSimpleName() + ": " + e.getMessage();
        }
    }

    public static String run() {
        StringBuilder out = new StringBuilder();
        ResourceManagerHelper data = ResourceManagerHelper.get(PackType.SERVER_DATA);
        ResourceManagerHelper client = ResourceManagerHelper.get(PackType.CLIENT_RESOURCES);

        Plain one = new Plain(id("one"));
        out.append("field=").append(thrown(() -> data.registerReloadListener(one))).append('\n');
        out.append("default=").append(one.getFabricDependencies() == Collections.<Identifier>emptyList()).append('\n');
        out.append("duplicate=").append(thrown(() -> data.registerReloadListener(new Plain(id("one"))))).append('\n');
        out.append("client=").append(thrown(() -> client.registerReloadListener(new Plain(id("one"))))).append('\n');
        one.id = id("two");
        out.append("same=").append(thrown(() -> data.registerReloadListener(one))).append('\n');
        // The helper and the v1 loader share one table.
        out.append("v1=").append(thrown(() -> ResourceLoader.get(PackType.SERVER_DATA)
                .registerReloadListener(id("one"), new Plain(id("other"))))).append('\n');

        Ordered ordered = new Ordered(id("ordered"), Arrays.asList(id("a"), id("b")));
        out.append("ordered=").append(thrown(() -> data.registerReloadListener(ordered)))
                .append(' ').append(ordered.calls).append('\n');
        out.append("self=").append(thrown(() -> data.registerReloadListener(
                new Ordered(id("self"), Arrays.asList(id("self")))))).append('\n');
        out.append("null-dependency=").append(thrown(() -> data.registerReloadListener(
                new Ordered(id("null_dependency"), Arrays.asList((Identifier) null))))).append('\n');
        out.append("null-dependencies=").append(thrown(() -> data.registerReloadListener(
                new Ordered(id("null_dependencies"), null)))).append('\n');

        out.append("null-id=").append(thrown(() -> data.registerReloadListener(new Plain(null)))).append('\n');
        IllegalStateException boom = new IllegalStateException("boom");
        try {
            data.registerReloadListener(new Plain(null) {
                @Override
                public Identifier getFabricId() {
                    throw boom;
                }
            });
            out.append("threw=none\n");
        } catch (IllegalStateException e) {
            out.append("threw=").append(e == boom).append('\n');
        }

        // Traveler's Backpack's StarModelReloadListener depends on the legacy MODELS key.
        Identifier models = key(ResourceReloadListenerKeys.class, "MODELS");
        Identifier made = Identifier.withDefaultNamespace("models");
        out.append("models=").append(models == key(ResourceReloadListenerKeys.class, "MODELS"))
                .append(' ').append(models == key(ResourceReloaderKeys.Client.class, "MODELS"))
                .append(' ').append(models == made)
                .append(' ').append(models).append('\n');
        Ordered star = new Ordered(id("star_model"), List.of(models));
        out.append("models-dependency=").append(thrown(() -> client.registerReloadListener(star)))
                .append(' ').append(star.calls).append('\n');
        // The dependency reaches the loader as minecraft:models.
        out.append("models-self=").append(thrown(() -> client.registerReloadListener(
                new Ordered(made, List.of(models))))).append('\n');
        return out.toString();
    }
}
