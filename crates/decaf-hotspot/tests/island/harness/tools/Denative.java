import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.MethodModel;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;

/**
 * Harness-only (tests/island/README.md): rewrite the native methods of compiled runtime classes
 * so Decaf's Java runs without the Rust host that registers them.
 *
 *   java Denative.java <runtime classes dir> <output dir> <member>...
 *
 * A native listed as a zero member ({@code owner#name}) returns 0: the harness has no host, so no
 * call is counted ({@code decaf/rt/mixin/Counted#total}) and none refused
 * ({@code decaf/rt/sandbox/Boundary#refusalCount}). A native listed as {@code log:owner#name}
 * (a {@code void} one taking a {@code String}, as {@code Boundary#logRefusal}) prints
 * {@code harness <name>: <message>} to stderr and returns: a {@code Refused} is still thrown by
 * its caller, but its own message is what the harness reports, not this rewrite's error. One
 * listed as {@code console:owner#name} (as {@code Boundary#writeConsole}) prints its text to
 * stderr as it is. One listed as {@code host:owner#name} calls the static method of the same name
 * and descriptor in the harness's {@code decaf.rt.island.HostStub}. Every
 * other native throws
 * {@code UnsatisfiedLinkError} naming itself, so a path that needs the host fails loudly. The
 * rewritten classes go into the harness's own directory, ahead of the runtime on its class path;
 * classes without natives are not copied, and the runtime build is untouched.
 */
public class Denative {
    public static void main(String[] a) throws Exception {
        Path rt = Path.of(a[0]);
        Path out = Path.of(a[1]);
        java.util.List<String> members = java.util.Arrays.asList(a).subList(2, a.length);
        Set<String> log = members.stream().filter(m -> m.startsWith("log:")).map(m -> m.substring(4)).collect(java.util.stream.Collectors.toSet());
        Set<String> console = members.stream().filter(m -> m.startsWith("console:")).map(m -> m.substring(8)).collect(java.util.stream.Collectors.toSet());
        Set<String> host = members.stream().filter(m -> m.startsWith("host:")).map(m -> m.substring(5)).collect(java.util.stream.Collectors.toSet());
        Set<String> zero = members.stream().filter(m -> !m.contains(":")).collect(java.util.stream.Collectors.toSet());
        ClassFile cf = ClassFile.of();
        java.util.List<Path> files;
        try (var walk = Files.walk(rt)) {
            files = walk.filter(f -> f.toString().endsWith(".class")).sorted().toList();
        }
        for (Path in : files) {
            ClassModel model = cf.parse(Files.readAllBytes(in));
            if (model.methods().stream().noneMatch(m -> (m.flags().flagsMask() & ClassFile.ACC_NATIVE) != 0)) {
                continue;
            }
            String owner = model.thisClass().asInternalName();
            byte[] bytes = cf.transformClass(model, (b, e) -> {
                if (e instanceof MethodModel m && (m.flags().flagsMask() & ClassFile.ACC_NATIVE) != 0) {
                    String key = owner + "#" + m.methodName().stringValue();
                    MethodTypeDesc type = m.methodTypeSymbol();
                    b.withMethodBody(m.methodName(), m.methodType(), m.flags().flagsMask() & ~ClassFile.ACC_NATIVE, code -> {
                        if (log.contains(key) || console.contains(key)) {
                            if (!type.descriptorString().equals("(Ljava/lang/String;)V")) {
                                throw new IllegalArgumentException(key + " is not a void native taking a String");
                            }
                            ClassDesc system = ClassDesc.of("java.lang.System"), stream = ClassDesc.of("java.io.PrintStream");
                            int slot = (m.flags().flagsMask() & ClassFile.ACC_STATIC) != 0 ? 0 : 1;
                            code.getstatic(system, "err", stream);
                            if (console.contains(key)) {
                                code.aload(slot).invokevirtual(stream, "print", MethodTypeDesc.ofDescriptor("(Ljava/lang/String;)V")).return_();
                            } else {
                                code.ldc("harness " + m.methodName().stringValue() + ": ").aload(slot)
                                        .invokevirtual(ClassDesc.of("java.lang.String"), "concat", MethodTypeDesc.ofDescriptor("(Ljava/lang/String;)Ljava/lang/String;"))
                                        .invokevirtual(stream, "println", MethodTypeDesc.ofDescriptor("(Ljava/lang/String;)V")).return_();
                            }
                        } else if (host.contains(key)) {
                            int slot = 0;
                            for (ClassDesc parameter : type.parameterList()) {
                                var kind = java.lang.classfile.TypeKind.from(parameter);
                                code.loadLocal(kind, slot);
                                slot += kind.slotSize();
                            }
                            code.invokestatic(ClassDesc.of("decaf.rt.island.HostStub"), m.methodName().stringValue(), type)
                                    .return_(java.lang.classfile.TypeKind.from(type.returnType()));
                        } else if (zero.contains(key)) {
                            ClassDesc r = type.returnType();
                            switch (r.descriptorString()) {
                                case "V" -> code.return_();
                                case "J" -> code.lconst_0().lreturn();
                                case "F" -> code.fconst_0().freturn();
                                case "D" -> code.dconst_0().dreturn();
                                case "Z", "B", "C", "S", "I" -> code.iconst_0().ireturn();
                                default -> code.aconst_null().areturn();
                            }
                        } else {
                            ClassDesc ule = ClassDesc.of("java.lang.UnsatisfiedLinkError");
                            code.new_(ule).dup().ldc("island harness has no host for " + key)
                                    .invokespecial(ule, "<init>", MethodTypeDesc.ofDescriptor("(Ljava/lang/String;)V")).athrow();
                        }
                    });
                } else {
                    b.with(e);
                }
            });
            Path target = out.resolve(owner + ".class");
            Files.createDirectories(target.getParent());
            Files.write(target, bytes);
        }
    }
}
