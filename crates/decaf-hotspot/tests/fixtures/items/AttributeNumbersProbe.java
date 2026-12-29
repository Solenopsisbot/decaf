package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.Consumer;
import java.util.jar.JarEntry;
import java.util.jar.JarOutputStream;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ToolMaterial;
import net.minecraft.world.item.component.ItemAttributeModifiers;

/** {@link #verify} inspects classes and runs none. {@link #run} runs a mod's, as its loader defines them. */
public final class AttributeNumbersProbe {
    static float input;

    static class Sites {
        static final ToolMaterial MATERIAL = ToolMaterial.IRON;

        static AttributeModifier sum(ToolMaterial material, float damage, Identifier id) {
            return new AttributeModifier(id, material.attackDamageBonus() + damage,
                    AttributeModifier.Operation.ADD_VALUE);
        }
        static AttributeModifier stored(ToolMaterial material, float damage, Identifier id) {
            damage = input;
            return new AttributeModifier(id, damage + material.attackDamageBonus(),
                    AttributeModifier.Operation.ADD_VALUE);
        }
        static AttributeModifier product(ToolMaterial material, float damage, Identifier id) {
            return new AttributeModifier(id, damage * material.attackDamageBonus(),
                    AttributeModifier.Operation.ADD_VALUE);
        }
        static AttributeModifier speed(ToolMaterial material, float damage, Identifier id) {
            return new AttributeModifier(id, damage + material.speed(), AttributeModifier.Operation.ADD_VALUE);
        }
        static AttributeModifier constants(Identifier id) { return sum(MATERIAL, 5.0F, id); }
        // The caller's own sum and parameter are a second step.
        static AttributeModifier twice(float damage, Identifier id) { return sum(MATERIAL, damage, id); }
        static AttributeModifier summed(Identifier id) {
            return sum(MATERIAL, 5.0F + MATERIAL.attackDamageBonus(), id);
        }
    }

    static class Lists {
        static ItemAttributeModifiers fresh() {
            return ItemAttributeModifiers.builder().build();
        }
        static ItemAttributeModifiers choose(boolean flag) {
            return flag ? fresh() : fresh();
        }
        static void direct(Item.Properties p) { p.attributes(ItemAttributeModifiers.builder().build()); }
        static void factory(Item.Properties p) { p.attributes(fresh()); }
        static void wrapped(Item.Properties p, boolean flag) { p.attributes(choose(flag)); }
        static void argument(Item.Properties p, ItemAttributeModifiers list) { p.attributes(list); }
        static void branch(Item.Properties p, boolean flag) {
            var one = fresh();
            var two = fresh();
            p.attributes(flag ? one : two);
        }
    }

    private static void verifyLists() throws IOException {
        var model = model(Lists.class);
        var numbers = new AttributeNumbers();
        numbers.record(Lists.class, model, model);
        var found = new TreeSet<String>();
        AttributeNumbers.sites(model).forEach((site, call) -> {
            if (numbers.direct(call)) found.add(site.method());
        });
        if (!found.equals(Set.of("direct", "factory"))) throw new AssertionError(found.toString());
    }

    public static void verify() throws IOException {
        verifyLists();
        var model = model(Sites.class);
        var calls = new HashMap<String, AttributeNumbers.Call>();
        AttributeNumbers.sites(model).forEach((site, call) -> calls.put(site.method(), call));
        var recorded = new TreeSet<>(Set.of("sum", "stored", "speed", "constants", "twice", "summed"));
        if (!recorded.equals(new TreeSet<>(calls.keySet()))) throw new AssertionError(calls.keySet().toString());

        var material = new AttributeNumbers.Static("decaf/rt/AttributeNumbersProbe$Sites", "MATERIAL");
        check(new AttributeNumbers.Added(5.0F, material), "sum", "constants", calls);
        for (String outer : new String[] {"twice", "summed", null}) check(null, "sum", outer, calls);
        check(null, "stored", "constants", calls);
        check(null, "speed", "constants", calls);

        verifyFields();
    }

    private static void check(Object expected, String method, String outer,
            Map<String, AttributeNumbers.Call> calls) {
        Object found = AttributeNumbers.amount(new Object[] {null, 7.0, null}, calls.get(method), calls.get(outer));
        if (!java.util.Objects.equals(expected, found)) throw new AssertionError(method + " " + outer + " " + found);
    }

    private static final ClassDesc HOLDER = ClassDesc.of("example.Holder");
    private static final ClassDesc MATERIAL = ClassDesc.ofInternalName(ToolNumbers.MATERIAL);

    /** Which stores show the constant of a field, before the loader's rewrite and after it. */
    private static void verifyFields() {
        Consumer<CodeBuilder> plain = code -> store(plain(code, "IRON"));
        Consumer<CodeBuilder> checked = code -> store(checked(code, "IRON", message("IRON")));
        fields("exact", Map.of("M", "IRON"), true, plain, checked);
        fields("not final", Map.of(), false, plain, checked);

        fields("another constant defined", Map.of(), true, plain,
                code -> store(checked(code, "GOLD", message("GOLD"))));
        fields("not rewritten", Map.of(), true, plain, plain);
        fields("no plain read before", Map.of(), true, checked, checked);
        fields("no check", Map.of(), true, plain, code -> store(checked(code, "IRON", null)));
        fields("another field's check", Map.of(), true, plain,
                code -> store(checked(code, "IRON", message("GOLD"))));

        // A method that may have branched. The bytes of the class itself have no jump.
        Consumer<CodeBuilder> picked =
                code -> store(code.invokestatic(HOLDER, "pick", MethodTypeDesc.of(MATERIAL)));
        fields("picked", Map.of(), true, picked, picked);
        fields("picked before", Map.of(), true, picked, checked);
        fields("picked after", Map.of(), true, plain, picked);

        fields("two stores", Map.of(), true, plain.andThen(plain), checked.andThen(checked));
        // The same field by a subclass's name.
        Consumer<CodeBuilder> again = code -> code.aconst_null()
                .putstatic(ClassDesc.of("example.Lower"), "M", MATERIAL);
        fields("a store by another name", Map.of(), true, plain.andThen(again), checked.andThen(again));
        Consumer<CodeBuilder> branch = code -> {
            var end = code.newLabel();
            code.iconst_0().ifeq(end).nop().labelBinding(end);
        };
        fields("after a branch", Map.of(), true, branch.andThen(plain), branch.andThen(checked));
    }

    private static void fields(String what, Map<String, String> expected, boolean isFinal,
            Consumer<CodeBuilder> original, Consumer<CodeBuilder> defined) {
        var found = AttributeNumbers.fixedFields(holder(isFinal, original), holder(isFinal, defined));
        if (!found.equals(expected)) throw new AssertionError(what + " " + found);
    }

    private static ClassModel holder(boolean isFinal, Consumer<CodeBuilder> initializer) {
        int flags = ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC | (isFinal ? ClassFile.ACC_FINAL : 0);
        return ClassFile.of().parse(ClassFile.of().build(HOLDER, type -> type
                .withField("M", MATERIAL, flags)
                .withMethodBody("<clinit>", MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_STATIC,
                        code -> {
                            initializer.accept(code);
                            code.return_();
                        })));
    }

    private static CodeBuilder plain(CodeBuilder code, String constant) {
        return code.getstatic(MATERIAL, constant, MATERIAL);
    }

    /** The read as the loader writes it; with no {@code message}, its check is left out. */
    private static CodeBuilder checked(CodeBuilder code, String constant, String message) {
        new ShimFields.Access(MATERIAL, "$decaf$get$" + constant, MethodTypeDesc.of(MATERIAL), false, message)
                .emit(code);
        return code;
    }

    private static String message(String constant) {
        return "counted static field " + ToolNumbers.MATERIAL + "#" + constant + "L" + ToolNumbers.MATERIAL + ";";
    }

    private static void store(CodeBuilder code) {
        code.putstatic(HOLDER, "M", MATERIAL);
    }

    private static ClassModel model(Class<?> type) throws IOException {
        String file = type.getName().substring(type.getName().lastIndexOf('.') + 1) + ".class";
        try (var stream = type.getResourceAsStream(file)) {
            return ClassFile.of().parse(stream.readAllBytes());
        }
    }

    private static final String SHAPES = "skilletshapes";

    /** Move the compiled {@code SkilletShapes} to a mod jar, and open the session's loader on it. */
    public static void open(String facts) throws Exception {
        System.setProperty("decaf.rewrite.cache", "off");
        Path root = Path.of(AttributeNumbersProbe.class.getProtectionDomain().getCodeSource().getLocation().toURI());
        Path jar = root.resolve(SHAPES + ".jar");
        try (var out = new JarOutputStream(Files.newOutputStream(jar)); var files = Files.list(root.resolve(SHAPES))) {
            for (Path file : files.toList()) {
                out.putNextEntry(new JarEntry(SHAPES + "/" + file.getFileName()));
                out.write(Files.readAllBytes(file));
                out.closeEntry();
                // The parent would define it first, as it is.
                Files.delete(file);
            }
        }
        Driver.loader = decaf.rt.fabric.AttributeTestLoader.open(jar.toString(), facts);
        if (shape("Skillet").getClassLoader() != Driver.loader) throw new AssertionError("not the mod's loader");
    }

    private static Class<?> shape(String name) throws ClassNotFoundException {
        return Class.forName(SHAPES + ".SkilletShapes$" + name, true, Driver.loader);
    }

    /** The list {@code SkilletShapes.Runs} gives; {@code reflected} is the skillet's call with reflection in between. */
    public static Object run(String method) throws Throwable {
        try {
            if (!method.equals("reflected")) return shape("Runs").getMethod(method).invoke(null);
            var skillet = shape("Skillet");
            return skillet.getMethod("createAttributes", ToolMaterial.class, float.class, float.class)
                    .invoke(null, skillet.getField("SKILLET_MATERIAL").get(null), 5.0F, -3.1F);
        } catch (java.lang.reflect.InvocationTargetException thrown) {
            throw thrown.getCause();
        }
    }

    /** Give {@code SkilletShapes.Runs.refused} its attribute. */
    public static void attribute(Object holder) throws ReflectiveOperationException {
        shape("Given").getField("attribute").set(null, holder);
    }

    public static Object knockbackId() throws ReflectiveOperationException {
        return shape("Skillet").getField("KNOCKBACK_ID").get(null);
    }

    private AttributeNumbersProbe() {}
}
