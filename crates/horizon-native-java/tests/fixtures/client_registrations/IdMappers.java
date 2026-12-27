package demo;

import com.mojang.serialization.MapCodec;
import net.minecraft.client.renderer.item.ItemModels;
import net.minecraft.client.renderer.special.SpecialModelRenderers;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;

public class Probe {
  static final MapCodec<?> SPECIAL = MapCodec.unit("special");
  static final MapCodec<?> MODEL = MapCodec.unit("model");

  static Identifier id(String namespace, String path) {
    return Identifier.fromNamespaceAndPath(namespace, path);
  }

  public static String register() {
    LateBoundIdMapper<Identifier, MapCodec<?>> models = ItemModels.ID_MAPPER;
    LateBoundIdMapper<Identifier, MapCodec<?>> special = SpecialModelRenderers.ID_MAPPER;
    boolean chained =
        special.put(id("azurelib", "azurelib"), SPECIAL)
            == special.put(id("azurelib", "azurelib"), SPECIAL);
    models.put(id("demo", "first"), MapCodec.unit("replaced"));
    boolean returned = models.put(id("rechiseled", "chisel_stack_renderer"), MODEL) == models;
    models.put(id("demo", "first"), SPECIAL);
    return chained
        + "|"
        + returned
        + "|"
        + (models == ItemModels.ID_MAPPER)
        + "|"
        + (special == SpecialModelRenderers.ID_MAPPER)
        + "|"
        + ((Object) models == special);
  }

  public static String nulls() {
    return nullValue(id("demo", "null")) + "|" + nullValue(null);
  }

  static String nullValue(Identifier id) {
    try {
      ItemModels.ID_MAPPER.put(id, null);
      return "none";
    } catch (NullPointerException e) {
      return e.getMessage();
    }
  }
}
