package decaf.rt.mixin.impl;

import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_void;

import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassModel;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.TypeKind;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.util.Set;

/**
 * H7 adversarial round (docs/hotspot/mixin.md, "Mixin never touches host files"): Mixin's two
 * extensions that use the file system, redefined in Mixin's own loader before Mixin boots.
 *
 * <p>{@code ExtensionClassExporter} deleted {@code .mixin.out/class} under the host's working
 * directory in its constructor, which every transformer runs, and wrote woven classes there
 * when a mixin said {@code @Debug(export = true)} or the {@code DEBUG_EXPORT} option was on.
 * {@code ExtensionCheckInterfaces} writes an audit report under {@code .mixin.out/audit} when
 * {@code CHECK_IMPLEMENTS} is on. Real Fabric does all of this; Decaf must not touch the host.
 *
 * <p>The redefined classes keep every decision Mixin makes and replace only the file work: the
 * constructor deletes nothing and starts no decompiler (the decompiler writes beside the
 * export); {@code dumpClass}, the one method that writes a class, counts and answers
 * {@code null}, as does each report writer. A count is Decaf's "unknown host effect": the run
 * is not clean, and nothing was written. {@code dumpClass} is also what Mixin's failure path
 * calls, so a failed weave under {@code DEBUG_EXPORT} counts the same way.
 *
 * <p>The classes are defined through a private lookup on {@code ExtensionLVTCleaner}, a class of
 * the same package that loads nothing else, so they land in Mixin's loader and package with
 * Mixin's protection domain. A class already loaded unpatched fails the launch.
 */
final class MixinFiles {
    private static final String PACKAGE = "org/spongepowered/asm/mixin/transformer/ext/extensions/";
    private static final String EXPORTER = PACKAGE + "ExtensionClassExporter";
    private static final String CHECK_INTERFACES = PACKAGE + "ExtensionCheckInterfaces";
    private static final ClassDesc BOUNDARY = ClassDesc.of("decaf.rt.sandbox.Boundary");
    private static final MethodTypeDesc COUNT = MethodTypeDesc.of(CD_void, CD_String, CD_String, CD_String);

    private MixinFiles() {}

    static void install(ClassLoader loader) throws Exception {
        var host = MethodHandles.privateLookupIn(
                Class.forName(PACKAGE.replace('/', '.') + "ExtensionLVTCleaner", false, loader),
                MethodHandles.lookup());
        define(host, loader, EXPORTER, Set.of("dumpClass"));
        define(host, loader, CHECK_INTERFACES, Set.of("start", "appendToCSVReport", "appendToTextReport"));
    }

    private static void define(MethodHandles.Lookup host, ClassLoader loader, String name, Set<String> counted)
            throws IOException, IllegalAccessException {
        byte[] original;
        try (InputStream in = loader.getResourceAsStream(name + ".class")) {
            if (in == null) throw new IllegalStateException("Mixin class not found: " + name);
            original = in.readAllBytes();
        }
        // Stack maps are recomputed; resolve Mixin's types from Mixin's own loader.
        var files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.ofResourceParsing(loader).orElse(ClassHierarchyResolver.defaultResolver())));
        ClassModel model = files.parse(original);
        ClassTransform transform = (builder, element) -> {
            if (element instanceof MethodModel method && counted.contains(method.methodName().stringValue())) {
                builder.withMethodBody(method.methodName(), method.methodType(), method.flags().flagsMask(),
                        code -> countAndReturn(code, name, method));
            } else if (element instanceof MethodModel method && method.methodName().equalsString("<init>")) {
                builder.transformMethod(method, MethodTransform.transformingCode(constructor()));
            } else {
                builder.with(element);
            }
        };
        byte[] patched = files.transformClass(model, transform);
        try {
            host.defineClass(patched);
        } catch (LinkageError loaded) {
            throw new IllegalStateException("Mixin's " + name + " loaded before Decaf could stop its file"
                    + " writes; refusing to run Mixin", loaded);
        }
    }

    /** Count the call under its own member key, then answer null or nothing. */
    private static void countAndReturn(CodeBuilder code, String owner, MethodModel method) {
        code.ldc(owner).ldc(method.methodName().stringValue()).ldc(method.methodType().stringValue());
        code.invokestatic(BOUNDARY, "countTrusted", COUNT);
        TypeKind result = TypeKind.from(method.methodTypeSymbol().returnType());
        if (result == TypeKind.VOID) {
            code.return_();
        } else {
            // Every counted method returns void or a reference (dumpClass: File).
            code.aconst_null().areturn();
        }
    }

    /**
     * The exporter's constructor: drop {@code Files.deleteRecursively(classExportDir)} (its
     * argument is already on the stack) and answer no decompiler. {@code initDecompiler(env,
     * dir)} takes this, the environment and the directory, and returns the decompiler.
     */
    private static CodeTransform constructor() {
        return (code, element) -> {
            if (element instanceof InvokeInstruction call &&
                    call.owner().asInternalName().equals("org/spongepowered/asm/util/Files") &&
                    call.name().equalsString("deleteRecursively")) {
                code.pop();
            } else if (element instanceof InvokeInstruction call && call.name().equalsString("initDecompiler")) {
                code.pop().pop().pop().aconst_null();
            } else {
                code.with(element);
            }
        };
    }
}
