package demo;
import java.util.*;
import net.minecraft.world.entity.EquipmentSlot;
import net.neoforged.fml.loading.FMLPaths;

public class Probe {
  public static String slotAll() { return "" + EnumSet.allOf(EquipmentSlot.class).size(); }
  public static String slotComplement() { return "" + EnumSet.complementOf(EnumSet.of(EquipmentSlot.MAINHAND)).size(); }
  public static String slotRange() { return "" + EnumSet.range(EquipmentSlot.HEAD, EquipmentSlot.SADDLE).size(); }
  public static String slotMapOrder() {
    try {
      EnumMap<EquipmentSlot,String> map = new EnumMap<>(EquipmentSlot.class);
      map.put(EquipmentSlot.SADDLE, "s");
      map.put(EquipmentSlot.BODY, "b");
      map.put(EquipmentSlot.HEAD, "h");
      return map.toString() + "|" + map.get(EquipmentSlot.BODY) + "|" + map.size();
    } catch (RuntimeException e) { return "ERR:" + e.getClass().getName(); }
  }
  public static String slotAddAll() {
    EnumSet<EquipmentSlot> set = EnumSet.noneOf(EquipmentSlot.class);
    boolean changed = set.addAll(EnumSet.of(EquipmentSlot.SADDLE, EquipmentSlot.HEAD, EquipmentSlot.MAINHAND, EquipmentSlot.BODY));
    return changed + "|" + set.toString();
  }
  public static String fmlSingle() {
    EnumMap<FMLPaths,Integer> map = new EnumMap<>(FMLPaths.class);
    map.put(FMLPaths.MODSDIR, 1);
    return map.toString() + "|" + map.get(FMLPaths.MODSDIR) + "|" + map.size();
  }
  public static String fmlOrder() {
    EnumMap<FMLPaths,Integer> map = new EnumMap<>(FMLPaths.class);
    map.put(FMLPaths.MODSDIR, 1);
    map.put(FMLPaths.GAMEDIR, 2);
    return map.toString() + "|" + map.get(FMLPaths.MODSDIR) + "|" + map.size();
  }
  public static String fmlCopies() {
    EnumMap<FMLPaths,Integer> source = new EnumMap<>(FMLPaths.class);
    source.put(FMLPaths.MODSDIR, 1);
    EnumMap<FMLPaths,Integer> first = new EnumMap<>(source);
    EnumMap<FMLPaths,Integer> second = new EnumMap<>((Map<FMLPaths,Integer>)source);
    return first.toString() + "|" + second.toString() + "|" + second.get(FMLPaths.MODSDIR) + "|" + second.size();
  }
  public static String fmlPutAllOrder() {
    EnumMap<FMLPaths,Integer> source = new EnumMap<>(FMLPaths.class);
    source.put(FMLPaths.MODSDIR, 1); source.put(FMLPaths.GAMEDIR, 2);
    EnumMap<FMLPaths,Integer> target = new EnumMap<>(FMLPaths.class);
    target.put(FMLPaths.CONFIGDIR, 3); target.putAll(source);
    return target.toString() + "|" + target.size();
  }
  public static String fmlAll() { return "" + EnumSet.allOf(FMLPaths.class).size(); }
  public static String fmlComplement() { return "" + EnumSet.complementOf(EnumSet.of(FMLPaths.MODSDIR)).size(); }
  public static String fmlRange() { return "" + EnumSet.range(FMLPaths.GAMEDIR, FMLPaths.CONFIGDIR).size(); }
  public static String excludedOwner() { return "" + EnumSet.allOf(net.minecraft.client.ParticleStatus.class).size(); }
  public static String fmlUnknownKey() {
    EnumMap<FMLPaths,Integer> map = new EnumMap<>(FMLPaths.class);
    map.put(FMLPaths.FMLCONFIG, 1);
    return "" + map.size();
  }
}
