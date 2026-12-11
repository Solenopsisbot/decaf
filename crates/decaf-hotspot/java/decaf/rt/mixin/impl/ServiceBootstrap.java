package decaf.rt.mixin.impl;

import org.spongepowered.asm.service.IMixinServiceBootstrap;

/** Mixin's boot service hook ({@code mixin.bootstrapService}); Decaf needs no early work. */
public final class ServiceBootstrap implements IMixinServiceBootstrap {
    public ServiceBootstrap() {}

    @Override public String getName() { return "Decaf/HotSpot"; }
    @Override public String getServiceClassName() { return net.fabricmc.loader.impl.launch.knot.MixinServiceKnot.class.getName(); }
    @Override public void bootstrap() {}
}
