package oracle;

import java.util.Locale;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.entity.EntityTypeIds;
import net.minecraft.world.entity.EntityTypes;

public final class EntityTypesCapture {
    public static void main(String[] args) throws ReflectiveOperationException {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registry = BuiltInRegistries.ENTITY_TYPE;
        for (var id : registry.keySet()) {
            var field = id.getPath().toUpperCase(Locale.ROOT);
            var type = registry.getValue(id);
            var late = Identifier.parse(id.toString());
            var key = ResourceKey.create(Registries.ENTITY_TYPE, late);
            if (type != EntityTypes.class.getField(field).get(null)
                    || key != EntityTypeIds.class.getField(field).get(null)
                    || key != registry.getResourceKey(type).orElseThrow()
                    || key.identifier() == late
                    || registry.getKey(type) != key.identifier()
                    || registry.getKey(type) != registry.getKey(type)) {
                throw new AssertionError(id);
            }
            System.out.println(id);
        }
    }
}
