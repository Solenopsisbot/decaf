package demo;

import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.material.MapColor;
import net.neoforged.neoforge.server.permission.nodes.PermissionType;
import net.neoforged.neoforge.server.permission.nodes.PermissionTypes;

/** Constants the game and loaders answer before any mod runs. Each probe is one oracle row. */
public final class Probe {
    private Probe() {}

    public static String mapColorIce() {
        return MapColor.ICE.id + "," + MapColor.ICE.col;
    }

    public static String mapColorWater() {
        return MapColor.WATER.id + "," + MapColor.WATER.col;
    }

    public static String mapColorSame() {
        return "" + (MapColor.ICE == MapColor.ICE) + "," + MapColor.ICE.equals(MapColor.ICE);
    }

    public static String permissionBoolean() {
        return describe(PermissionTypes.BOOLEAN);
    }

    public static String permissionInteger() {
        return describe(PermissionTypes.INTEGER);
    }

    public static String permissionString() {
        return describe(PermissionTypes.STRING);
    }

    public static String permissionComponent() {
        return describe(PermissionTypes.COMPONENT);
    }

    public static String blockPosCodec() {
        // A static final field: present, and the same object on every read.
        return "" + (BlockPos.CODEC != null) + "," + (BlockPos.CODEC == BlockPos.CODEC);
    }

    public static String loaderInstance() {
        return "" + (FabricLoader.getInstance() == FabricLoader.getInstance());
    }

    public static String loaderGameDir() {
        FabricLoader loader = FabricLoader.getInstance();
        return "" + (loader.getGameDir() == loader.getGameDir()) + "," + loader.getGameDir().getFileName();
    }

    public static String loaderConfigDir() {
        FabricLoader loader = FabricLoader.getInstance();
        return "" + (loader.getConfigDir() == loader.getConfigDir()) + "," + loader.getConfigDir().getFileName();
    }

    private static String describe(PermissionType type) {
        return type.typeName() + "," + type.typeToken().getName();
    }
}
