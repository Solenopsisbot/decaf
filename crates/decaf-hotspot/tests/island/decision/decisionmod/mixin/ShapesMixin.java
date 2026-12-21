package decisionmod.mixin;

import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Changes an island class's answer: once it applies, every box is a full block. */
@Mixin(Shapes.class)
public abstract class ShapesMixin {
    @Inject(method = "box", at = @At("HEAD"), cancellable = true)
    private static void decision$box(double x1, double y1, double z1, double x2, double y2, double z2, CallbackInfoReturnable<VoxelShape> info) {
        info.setReturnValue(Shapes.block());
    }
}
