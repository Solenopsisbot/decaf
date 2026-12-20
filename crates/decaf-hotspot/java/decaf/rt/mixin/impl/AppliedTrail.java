package decaf.rt.mixin.impl;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.ConcurrentHashMap;

import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.MixinEnvironment;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
import org.spongepowered.asm.mixin.transformer.ext.IExtension;
import org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext;

/**
 * I1 game-class island (docs/hotspot/island.md, "Health"): which Mixins Mixin really applied to
 * each class it transformed.
 *
 * <p>Mixin's own records do not say. {@code ClassInfo#getAppliedMixins} is filled on the
 * mixin's {@code ClassInfo}, not the target's ({@code MixinInfo#postApply} in 0.17.5), and the
 * audit trail's {@code onApply} fires when the target context is created, before anything is
 * applied. A Mixin that is not {@code required} and fails is suppressed: Mixin logs it, drops it
 * from the pass and goes on ({@code MixinApplicatorStandard#apply},
 * {@code TargetClassContext#addSuppressed}). This extension runs after the passes
 * ({@code TargetClassContext#postApply} calls the extensions) and records the context's mixins
 * minus the ones it suppressed.
 *
 * <p>Registered only in island mode ({@link MixinWeaver#islandMode}), so a launch without an
 * island transforms exactly as before.
 */
final class AppliedTrail implements IExtension {
    private final Map<String, Set<String>> applied = new ConcurrentHashMap<>();
    private final Field mixins;
    private final Method suppressed;

    AppliedTrail() throws ReflectiveOperationException {
        Class<?> context = Class.forName("org.spongepowered.asm.mixin.transformer.TargetClassContext", false,
                IExtension.class.getClassLoader());
        mixins = context.getDeclaredField("mixins");
        mixins.setAccessible(true);
        suppressed = context.getDeclaredMethod("getSuppressedExceptions");
        suppressed.setAccessible(true);
    }

    /** The Mixins applied to {@code binaryName} by its last transformation; null if none ran. */
    Set<String> applied(String binaryName) {
        Set<String> names = applied.get(binaryName);
        return names == null ? null : Set.copyOf(names);
    }

    @Override
    public boolean checkActive(MixinEnvironment environment) {
        return true;
    }

    @Override
    public void preApply(ITargetClassContext context) {
    }

    @Override
    public void postApply(ITargetClassContext context) {
        Set<String> names = new TreeSet<>();
        try {
            for (Object mixin : (Collection<?>) mixins.get(context)) names.add(((IMixinInfo) mixin).getClassName());
            for (Object failure : (List<?>) suppressed.invoke(context)) {
                IMixinInfo mixin = ((org.spongepowered.asm.mixin.transformer.throwables.InvalidMixinException) failure).getMixin();
                // A suppressed failure with no mixin named cannot be placed: nothing is known applied.
                if (mixin == null) {
                    names.clear();
                    names.add("?");
                    break;
                }
                names.remove(mixin.getClassName());
            }
        } catch (ReflectiveOperationException e) {
            names.clear();
            names.add("?");
        }
        ClassNode node = context.getClassNode();
        applied.put(node.name.replace('/', '.'), names);
    }

    @Override
    public void export(MixinEnvironment environment, String name, boolean force, ClassNode classNode) {
    }
}
