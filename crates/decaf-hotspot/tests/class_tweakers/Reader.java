import java.io.BufferedReader;
import java.io.StringReader;
import java.nio.file.Files;
import java.nio.file.Path;

import net.fabricmc.loader.impl.lib.classtweaker.api.ClassTweaker;
import net.fabricmc.loader.impl.lib.classtweaker.api.ClassTweakerReader;
import net.fabricmc.loader.impl.lib.classtweaker.reader.ClassTweakerFormatException;

/** Use Loader's own buffered reader and visitor on the resolver class path, outside Decaf. */
class Reader {
    private static ClassTweaker read(String text) throws Exception {
        var table = ClassTweaker.newInstance();
        ClassTweakerReader.create(table).read(new BufferedReader(new StringReader(text)), "official");
        return table;
    }

    private static class Transformed extends ClassLoader {
        private final ClassTweaker table;

        Transformed(ClassTweaker table) {
            super(Reader.class.getClassLoader());
            this.table = table;
        }

        // Declare the same parents as the mod subclass on the transformed Item.
        // The public constructor is the subclass's only method.
        Class<?> child() {
            var writer = new org.objectweb.asm.ClassWriter(0);
            writer.visit(org.objectweb.asm.Opcodes.V25, org.objectweb.asm.Opcodes.ACC_PUBLIC | org.objectweb.asm.Opcodes.ACC_SUPER, "fixture/Child", null, "game/Item",
                    new String[] { "java/util/function/IntSupplier", "java/util/function/Function", "fixture/Parent" });
            var init = writer.visitMethod(org.objectweb.asm.Opcodes.ACC_PUBLIC, "<init>", "()V", null, null);
            init.visitCode();
            init.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 0);
            init.visitMethodInsn(org.objectweb.asm.Opcodes.INVOKESPECIAL, "game/Item", "<init>", "()V", false);
            init.visitInsn(org.objectweb.asm.Opcodes.RETURN);
            init.visitMaxs(1, 1);
            init.visitEnd();
            writer.visitEnd();
            byte[] bytes = writer.toByteArray();
            return defineClass(null, bytes, 0, bytes.length);
        }

        Class<?> transform(String path) throws Exception {
            var reader = new org.objectweb.asm.ClassReader(Files.readAllBytes(Path.of(path)));
            var writer = new org.objectweb.asm.ClassWriter(0);
            reader.accept(table.createClassVisitor(org.objectweb.asm.Opcodes.ASM9, writer, null), 0);
            byte[] bytes = writer.toByteArray();
            if (reader.getClassName().equals("game/Mode")
                    && java.lang.classfile.ClassFile.of().parse(bytes).fields().stream()
                            .filter(f -> f.fieldName().equalsString("C"))
                            .flatMap(f -> f.attributes().stream())
                            .noneMatch(a -> a.attributeName().equalsString("org.spongepowered.asm.mixin.StubEnumConstant"))) {
                throw new AssertionError("missing StubEnumConstant attribute on C");
            }
            return defineClass(null, bytes, 0, bytes.length);
        }
    }

    private static void checkVisitor(ClassTweaker table, String modePath, String itemPath) throws Exception {
        var loader = new Transformed(table);
        Class<?> mode = loader.transform(modePath);
        Class<?> first = loader.transform(Path.of(modePath).resolveSibling("Mode$1.class").toString());
        Class<?> second = loader.transform(Path.of(modePath).resolveSibling("Mode$2.class").toString());
        var field = mode.getField("C");
        if (!first.getField("C").equals(field) || second.getField("C").getDeclaringClass() != second
                || java.util.Arrays.stream(second.getFields()).noneMatch(field::equals))
            throw new AssertionError("inherited enum field");
        try {
            first.getDeclaredField("C");
            throw new AssertionError("inherited field reported as declared");
        } catch (NoSuchFieldException expected) {}
        System.out.println("Mode.A inherits C, Mode.B hides C, getFields includes both");
        int flags = field.getModifiers();
        Object[] values = (Object[]) mode.getMethod("values").invoke(null);
        if (!field.isEnumConstant() || !java.lang.reflect.Modifier.isPublic(flags)
                || !java.lang.reflect.Modifier.isStatic(flags) || !java.lang.reflect.Modifier.isFinal(flags)
                || field.get(null) != null || values.length != 2
                || values[0] != mode.getField("A").get(null) || values[1] != mode.getField("B").get(null)
                || !java.util.Arrays.equals(values, mode.getEnumConstants())) throw new AssertionError(field);
        try {
            mode.getMethod("valueOf", String.class).invoke(null, "C");
            throw new AssertionError("initialized C");
        } catch (java.lang.reflect.InvocationTargetException expected) {
            if (!(expected.getCause() instanceof IllegalArgumentException)) throw expected;
        }
        System.out.println(field + " StubEnumConstant enum=true value=null values=[A, B] valueOf(C)=IllegalArgumentException");

        Class<?> item = loader.transform(itemPath);
        // Define the factory's return type and implementation with the transformed Item.
        Class<?> owner = loader.transform(Path.of(itemPath).resolveSibling("PackageItem.class").toString());
        loader.transform(Path.of(itemPath).resolveSibling("ConcreteItem.class").toString());
        Object supplied = item.getMethod("packageItem").invoke(null);
        if (!java.lang.reflect.Modifier.isPublic(owner.getModifiers()) || !owner.isInstance(supplied)
                || ((java.util.function.IntSupplier) supplied).getAsInt() != 4)
            throw new AssertionError("opened owner or concrete override");
        Object instance = item.getConstructor().newInstance();
        @SuppressWarnings("unchecked")
        var composed = ((java.util.function.Function<Object,Object>) instance).andThen(x -> x);
        if (!"ok".equals(composed.apply("ok"))
                || item.getMethod("andThen", java.util.function.Function.class).getDeclaringClass()
                        != java.util.function.Function.class) throw new AssertionError("default method");
        System.out.println("Item inherits Function.andThen");
        Class<?> child = loader.child();
        Object real = child.getConstructor().newInstance();
        @SuppressWarnings("unchecked")
        var function = (java.util.function.Function<Object, Object>) real;
        if (((java.util.function.IntSupplier) real).getAsInt() != 7
                || !"injected".equals(function.compose(x -> x).apply("ok"))
                || !"ok".equals(function.andThen(x -> x).apply("ok"))
                || !Integer.valueOf(8).equals(child.getMethod("inherited").invoke(real)))
            throw new AssertionError("wrong default selected");
        System.out.println("Child: getAsInt=7, compose=injected, andThen=ok, inherited=8");
        Class<?> parent = Class.forName("fixture.Parent");
        if (((java.util.function.IntSupplier) instance).getAsInt() != 7
                || !parent.isInstance(instance) || parent.cast(instance) != instance
                || !parent.isAssignableFrom(item) || !parent.arrayType().isInstance(java.lang.reflect.Array.newInstance(item, 0))
                || !parent.arrayType().arrayType().isAssignableFrom(item.arrayType().arrayType())
                || !java.util.function.Function.class.isInstance(instance)) throw new AssertionError(item);
        System.out.println("Item IntSupplier=7 Parent queries, arrays and Function=true");
    }

    public static void main(String[] args) throws Exception {
        String fixture = Files.readString(Path.of(args[0]));
        if (read(fixture).getEnumExtensions("game/Mode").size() != 1) {
            throw new AssertionError("missing enum extension");
        }
        checkVisitor(read(fixture), args[1], args[2]);
        try {
            read(fixture.replaceFirst("v2", "v1"));
            throw new AssertionError("v1 accepted extend-enum");
        } catch (ClassTweakerFormatException expected) {
            if (!expected.getMessage().contains("Unknown access type: extend-enum")) throw expected;
        }

        String header = "accessWidener v2 official\n";
        var ctor = read(header + "accessible method game/Secret <init> ()V");
        var field = read(header + "accessible field game/Secret hidden I");
        var method = read(header + "extendable method game/Sealed mark ()I");
        var mutable = read(header + "mutable field game/Secret FLAG I");
        if (!ctor.getAccessWidener("game/Secret").getClassAccess().isAccessible()
                || !field.getAccessWidener("game/Secret").getClassAccess().isAccessible()
                || !method.getAccessWidener("game/Sealed").getClassAccess().isExtendable()
                || mutable.getAccessWidener("game/Secret").getClassAccess().isChanged()) {
            throw new AssertionError("unexpected owner widening");
        }
    }
}
