package decisionmod;

import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

/**
 * A config plugin that decides by the clock (tests/island/decision.sh, which writes the moment in):
 * its Mixins apply from then on. Nothing a launch key holds changes at that moment. A listed Mixin
 * is decided in {@code shouldApplyMixin}, an unlisted one in {@code getMixins}.
 */
public final class Plugin implements IMixinConfigPlugin {
    // No static field: Decaf counts loads of a plugin with state unless it asked it all Fabric does.
    private static boolean late() {
        return System.currentTimeMillis() >= @DEADLINE@L;
    }

    @Override
    public void onLoad(String mixinPackage) {}

    @Override
    public String getRefMapperConfig() {
        return null;
    }

    @Override
    public boolean shouldApplyMixin(String target, String mixin) {
        return late();
    }

    @Override
    public void acceptTargets(Set<String> mine, Set<String> others) {}

    @Override
    public List<String> getMixins() {
        return late() && !"@ADDED@".isEmpty() ? List.of("@ADDED@") : null;
    }

    @Override
    public void preApply(String target, ClassNode node, String mixin, IMixinInfo info) {}

    @Override
    public void postApply(String target, ClassNode node, String mixin, IMixinInfo info) {}
}
