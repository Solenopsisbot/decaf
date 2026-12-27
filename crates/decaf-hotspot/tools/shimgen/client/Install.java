package decaf.rt;

import static java.lang.reflect.AccessFlag.STATIC;
import static java.lang.constant.ConstantDescs.*;

import java.lang.classfile.*;
import java.lang.constant.*;
import java.nio.file.*;
import java.util.*;
import java.util.function.Consumer;
import java.util.jar.*;

/**
 * Install Decaf-authored bodies into the release ABI. The only class files read
 * here are release shims and newly compiled templates. No game classpath.
 */
public final class Install {
    private static final String MAPPING = "net/minecraft/client/KeyMapping";
    private static final String CATEGORY = "net/minecraft/client/KeyMapping$Category";
    private static final String INPUT = "com/mojang/blaze3d/platform/InputConstants";
    // Built with --fabric-api: register also sorts as Fabric's Mixin does.
    private static boolean fabricSort;

    public static void main(String[] args) throws Exception {
        try (var shims = new JarFile(args[0]);
             var out = new JarOutputStream(Files.newOutputStream(Path.of(args[2])))) {
            String order = "decaf/rt/ClientCategoryOrder.class";
            var helper = Path.of(args[1], order);
            fabricSort = Files.exists(helper);
            if (fabricSort) {
                var entry = new JarEntry(order);
                entry.setTime(0);
                out.putNextEntry(entry);
                Files.copy(helper, out);
                out.closeEntry();
            }
            for (String owner : List.of(MAPPING, CATEGORY, INPUT, INPUT + "$Type", INPUT + "$Key")) {
                var entry = new JarEntry(owner + ".class");
                entry.setTime(0);
                try (var in = shims.getInputStream(shims.getJarEntry(entry.getName()))) {
                    var shim = ShimGen.CF.parse(in.readAllBytes());
                    var template = ShimGen.CF.parse(Path.of(args[1], entry.getName()));
                    byte[] bytes = install(owner, shim, template);
                    Abi.verify(shim, bytes);
                    out.putNextEntry(entry);
                    out.write(bytes);
                    out.closeEntry();
                }
            }
        }
    }

    private static void check(CodeBuilder b, int slot, String site) {
        b.aload(slot).ldc(site).invokestatic(ClassDesc.of("decaf.rt.Placeholders"), "check",
                MethodTypeDesc.of(CD_void, CD_Object, CD_String));
    }

    private static void checkReceiver(CodeBuilder b, String owner, String name) {
        check(b, 0, owner + "#" + name);
        if (owner.equals(MAPPING)) {
            b.aload(0).getfield(ClassDesc.ofInternalName(MAPPING), "defaultKey",
                    ClassDesc.ofInternalName(INPUT + "$Key"))
                    .invokestatic(ClassDesc.of("decaf.rt.fabric.ClientKeyAccessor"), "requireInitialized",
                            MethodTypeDesc.of(CD_void, CD_Object));
        }
    }

    // The registry's own initializer builds the constants before any selection
    // is asked for: DEBUG, the last one, is still null there. Afterwards every
    // way to a category asks first. Gate the uses, not the initializer, whose
    // failure would leave the class unusable after the selection settles.
    private static void requireCategories(CodeBuilder b, String name, String desc) {
        var category = ClassDesc.ofInternalName(CATEGORY);
        var initializing = b.newLabel();
        b.getstatic(category, "DEBUG", category).ifnull(initializing);
        if (fabricSort) b.iconst_1();
        else b.iconst_0();
        b.ldc(name).ldc(desc)
                .invokestatic(ClassDesc.of("decaf.rt.fabric.ClientKeyAccessor"), "requireCategories",
                        MethodTypeDesc.of(CD_void, CD_boolean, CD_String, CD_String))
                .labelBinding(initializing);
    }

    // Keep the boxed shim's constructor route so host-side KeyMapping
    // constructors can still resolve the category. A null record component
    // is legal in Java and has no identifier to register with that host.
    private static Consumer<CodeBuilder> categoryConstructor(
            MethodModel shim, Consumer<CodeBuilder> recordConstructor, ClassDesc self) {
        return b -> {
            requireCategories(b, "<init>", "(Lnet/minecraft/resources/Identifier;)V");
            var mapped = b.newLabel();
            b.aload(1).ifnonnull(mapped);
            recordConstructor.accept(b);
            b.labelBinding(mapped);
            check(b, 1, CATEGORY + "#<init>");
            b.transform(shim.code().orElseThrow(), (CodeTransform) (c, e) -> {
                if (e instanceof Instruction i && i.opcode() == Opcode.RETURN) {
                    c.aload(0).aload(1).putfield(self, "id",
                            ClassDesc.of("net.minecraft.resources.Identifier"));
                }
                c.with(e);
            });
        };
    }

    // All three public overloads reach the same vanilla constructor.
    // Keep the release's host registration and never initialize marker shells.
    private static Consumer<CodeBuilder> mappingConstructor(MethodModel m, ClassDesc self) {
        var type = ClassDesc.ofInternalName(INPUT + "$Type");
        var key = ClassDesc.ofInternalName(INPUT + "$Key");
        boolean typed = m.methodTypeSymbol().parameterType(1).equals(type);
        return b -> b.transform(m.code().orElseThrow(), (CodeTransform) (c, e) -> {
            c.with(e);
            if (e instanceof java.lang.classfile.instruction.InvokeInstruction call
                    && call.opcode() == Opcode.INVOKESPECIAL && call.name().equalsString("<init>")
                    && call.type().equalsString("(Ldecaf/rt/Marker;)V")) {
                c.aload(0).aload(1).putfield(self, "name", CD_String);
                c.aload(0).aload(0);
                if (typed) c.aload(2).iload(3);
                else c.getstatic(type, "KEYBOARD", type).iload(2);
                c.invokevirtual(type, "getOrCreate", MethodTypeDesc.of(key, CD_int))
                        .putfield(self, "key", key);
                c.aload(0).getfield(self, "key", key).putfield(self, "defaultKey", key);
                c.aload(0).aload(typed ? 4 : 3).putfield(self, "category", ClassDesc.ofInternalName(CATEGORY));
                c.aload(0);
                if (m.methodTypeSymbol().parameterCount() == 5) c.iload(5);
                else c.iconst_0();
                c.putfield(self, "order", CD_int);
                // The boxed host tracks registrations, but cannot reproduce
                // the live ALL and MAP tables or injected constructor state.
                c.ldc(MAPPING).ldc("<mappingTables>").ldc("()V")
                        .invokestatic(ClassDesc.of("decaf.rt.sandbox.Boundary"), "countTrusted",
                                MethodTypeDesc.of(CD_void, CD_String, CD_String, CD_String));
            }
        });
    }

    private static byte[] install(String owner, ClassModel shim, ClassModel template) {
        var self = shim.thisClass().asSymbol();
        var bodies = new HashMap<String, Consumer<CodeBuilder>>();
        for (var method : template.methods()) {
            String name = method.methodName().stringValue();
            boolean constructor = name.equals("<init>");
            if (constructor && (owner.equals(INPUT) || owner.equals(MAPPING))) continue;
            bodies.put(name + method.methodType().stringValue(), b -> {
                // Preserve refusal on use, including javac's synthesized record methods.
                if (!constructor && !method.flags().has(STATIC)) checkReceiver(b, owner, name);
                if (name.equals("equals")) check(b, 1, owner + "#equals");
                if (owner.equals(CATEGORY) && name.equals("register")) {
                    requireCategories(b, name, method.methodType().stringValue());
                }
                b.transform(method.code().orElseThrow(), CodeTransform.ACCEPT_ALL);
            });
        }
        // ShimFields rewrites mod field reads to these methods. Both paths must
        // observe the very same objects, including access-widened private fields.
        for (var field : template.fields()) {
            String name = field.fieldName().stringValue();
            ClassDesc type = field.fieldTypeSymbol();
            boolean stat = field.flags().has(STATIC);
            var getter = stat ? MethodTypeDesc.of(type) : MethodTypeDesc.of(type, self);
            String key = ShimGen.GET + name + getter.descriptorString();
            if (shim.methods().stream().noneMatch(m -> key.equals(
                    m.methodName().stringValue() + m.methodType().stringValue()))) continue;
            bodies.put(key, b -> {
                if (stat) {
                    if (owner.equals(CATEGORY)) requireCategories(b, name, type.descriptorString());
                    b.getstatic(self, name, type);
                } else {
                    checkReceiver(b, owner, name);
                    b.aload(0).getfield(self, name, type);
                }
                b.return_(TypeKind.from(type));
            });
        }
        byte[] result = ShimGen.CF.transformClass(shim, (cb, element) -> {
            if (element instanceof MethodModel m) {
                String name = m.methodName().stringValue();
                var body = bodies.remove(name + m.methodType().stringValue());
                if (owner.equals(MAPPING) && name.equals("<init>")
                        && m.flags().has(java.lang.reflect.AccessFlag.PUBLIC)) {
                    body = mappingConstructor(m, self);
                }
                if (owner.equals(MAPPING) && name.equals(ShimGen.PUT + "key")) {
                    // A protected putfield is non-virtual, unlike setKey.
                    var key = ClassDesc.ofInternalName(INPUT + "$Key");
                    body = b -> {
                        checkReceiver(b, MAPPING, "key");
                        check(b, 1, MAPPING + "#key");
                        b.aload(0).aload(1).putfield(self, "key", key).return_();
                    };
                }
                if (body != null) {
                    var replacement = owner.equals(CATEGORY) && name.equals("<init>")
                            ? categoryConstructor(m, body, self) : body;
                    cb.transformMethod(m, (mb, part) -> {
                        if (part instanceof CodeModel) mb.withCode(replacement);
                        else mb.with(part);
                    });
                    return;
                }
            }
            cb.with(element);
        });
        if (!bodies.isEmpty()) throw new IllegalStateException(owner + " unmatched " + bodies.keySet());
        return result;
    }
}
