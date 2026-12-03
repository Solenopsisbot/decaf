package decaf.rt;

import java.lang.classfile.*;
import java.lang.classfile.attribute.*;
import java.util.*;

/** Re-encode the observable declarations with a fresh, deterministic constant pool.
 * Compare every original field, and every original method including private/synthetic ones.
 * Helpers are invisible to this projection only if they are additional synthetic members.
 */
final class Abi {
    static byte[] surface(ClassModel cm, Set<String> original) {
        return ShimGen.CF.build(cm.thisClass().asSymbol(), cb -> {
            for (ClassElement e : cm) {
                if (e instanceof MethodModel m) {
                    String key = m.methodName().stringValue() + m.methodType().stringValue();
                    if (!original.contains(key) && (m.flags().flagsMask() & ClassFile.ACC_SYNTHETIC) != 0) continue;
                    cb.withMethod(m.methodName(), m.methodType(), m.flags().flagsMask(), mb -> {
                        for (var a : m.attributes()) if (a instanceof MethodElement me && !(a instanceof CodeModel))
                            mb.with(me);
                    });
                } else if (!(e instanceof SourceDebugExtensionAttribute || e instanceof UnknownAttribute)) {
                    cb.with(e);
                }
            }
            cb.withVersion(ClassFile.JAVA_25_VERSION, 0);
        });
    }

    static void verify(ClassModel source, byte[] generated) {
        var original = new HashSet<String>();
        for (var m : source.methods()) original.add(m.methodName().stringValue() + m.methodType().stringValue());
        if (!Arrays.equals(surface(source, original), surface(ShimGen.CF.parse(generated), original)))
            throw new IllegalStateException("declaration parity failed: " + source.thisClass().asInternalName());
    }
}
