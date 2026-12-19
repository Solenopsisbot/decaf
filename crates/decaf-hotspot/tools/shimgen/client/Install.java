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
    private static final String CATEGORY = "net/minecraft/client/KeyMapping$Category";
    private static final String INPUT = "com/mojang/blaze3d/platform/InputConstants";

    public static void main(String[] args) throws Exception {
        try (var shims = new JarFile(args[0]);
             var out = new JarOutputStream(Files.newOutputStream(Path.of(args[2])))) {
            String order = "decaf/rt/ClientCategoryOrder.class";
            var helper = Path.of(args[1], order);
            if (Files.exists(helper)) {
                var entry = new JarEntry(order);
                entry.setTime(0);
                out.putNextEntry(entry);
                Files.copy(helper, out);
                out.closeEntry();
            }
            for (String owner : List.of(CATEGORY, INPUT, INPUT + "$Type", INPUT + "$Key")) {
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

    // Keep the boxed shim's constructor route so host-side KeyMapping
    // constructors can still resolve the category. A null record component
    // is legal in Java and has no identifier to register with that host.
    private static Consumer<CodeBuilder> categoryConstructor(
            MethodModel shim, Consumer<CodeBuilder> recordConstructor, ClassDesc self) {
        return b -> {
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

    private static byte[] install(String owner, ClassModel shim, ClassModel template) {
        var self = shim.thisClass().asSymbol();
        var bodies = new HashMap<String, Consumer<CodeBuilder>>();
        for (var method : template.methods()) {
            String name = method.methodName().stringValue();
            boolean constructor = name.equals("<init>");
            if (constructor && owner.equals(INPUT)) continue;
            bodies.put(name + method.methodType().stringValue(), b -> {
                // Preserve refusal on use, including javac's synthesized record methods.
                if (!constructor && !method.flags().has(STATIC)) check(b, 0, owner + "#" + name);
                if (name.equals("equals")) check(b, 1, owner + "#equals");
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
                if (stat) b.getstatic(self, name, type);
                else {
                    check(b, 0, owner + "#" + name);
                    b.aload(0).getfield(self, name, type);
                }
                b.return_(TypeKind.from(type));
            });
        }
        byte[] result = ShimGen.CF.transformClass(shim, (cb, element) -> {
            if (element instanceof MethodModel m) {
                String name = m.methodName().stringValue();
                var body = bodies.remove(name + m.methodType().stringValue());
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
