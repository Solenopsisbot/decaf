package decaf.rt;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;
import static decaf.rt.SpikeShimGen.*;

import java.io.*;
import java.lang.classfile.*;
import java.lang.constant.*;
import java.lang.reflect.*;
import java.util.*;

/** Concrete receivers for host values whose public API type is abstract. */
final class HostAdapters {
    final SpikeShimGen model;
    final Set<String> sealed;
    final Map<String, List<Mem>> external = new HashMap<>();
    HostAdapters(SpikeShimGen model, Set<String> sealed) { this.model = model; this.sealed = sealed; }

    static String descriptor(Method m) {
        return java.lang.invoke.MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString();
    }

    List<Mem> libraryMethods(String owner) {
        try {
            Class<?> k = Class.forName(owner.replace('/', '.'), false, HostAdapters.class.getClassLoader());
            List<Mem> out = new ArrayList<>();
            for (Class<?> p = k; p != null; p = p.getSuperclass()) {
                for (Method m : ordered(p.getDeclaredMethods())) out.add(libMethod(m));
            }
            for (Method m : ordered(k.getMethods())) out.add(libMethod(m));
            return out;
        } catch (ClassNotFoundException | LinkageError e) {
            // An adapter cannot implement declarations whose library is absent.
            throw new IllegalArgumentException("missing adapter dependency " + owner, e);
        }
    }

    Mem libMethod(Method m) {
        return new Mem('M', -1, m.getModifiers(), m.getDeclaringClass().getName().replace('.', '/'),
                m.getName(), descriptor(m), true);
    }

    void collect(String name, Set<String> visited, Map<String,Mem> declared) {
        if (name.equals("java/lang/Object") || !visited.add(name)) return;
        Cls cls = model.classes.get(name);
        List<Mem> members = cls == null ? external.computeIfAbsent(name, this::libraryMethods)
                : model.members.getOrDefault(name, List.of());
        for (Mem m : members) {
            if ((m.flags() & (ACC_PRIVATE | ACC_STATIC)) != 0 || m.name().startsWith("<")) continue;
            declared.putIfAbsent(m.name() + m.desc(), m);
        }
        if (cls != null) {
            collect(cls.sup(), visited, declared);
            for (String i : cls.ifaces()) collect(i, visited, declared);
        }
    }

    byte[] make(Cls cls) {
        if ((cls.flags() & (ACC_PUBLIC | ACC_ABSTRACT)) != (ACC_PUBLIC | ACC_ABSTRACT)
                || sealed.contains(cls.name()) || cls.isEnum()) return null;
        var declarations = new LinkedHashMap<String,Mem>();
        collect(cls.name(), new HashSet<>(), declarations);
        var abstractMethods = declarations.values().stream().filter(m -> (m.flags() & ACC_ABSTRACT) != 0).toList();
        if (abstractMethods.stream().anyMatch(m -> (m.flags() & (ACC_PUBLIC | ACC_PROTECTED)) == 0)) return null;
        var self = ClassDesc.ofInternalName(cls.name());
        return ShimGen.CF.build(ClassDesc.ofInternalName(implName(cls.name())), cb -> {
            cb.withFlags(ACC_PUBLIC | ACC_FINAL | ACC_SUPER | ACC_SYNTHETIC);
            if (cls.isInterface()) cb.withSuperclass(CD_Object).withInterfaceSymbols(self);
            else cb.withSuperclass(self);
            Set<String> emitted = new HashSet<>();
            emitHostObjectMethods(cb, emitted);
            for (Mem m : abstractMethods) {
                if (!emitted.add(m.name() + m.desc())) continue;
                var mt = MethodTypeDesc.ofDescriptor(m.desc());
                cb.withMethodBody(m.name(), mt, ACC_PUBLIC, c -> {
                    if (m.id() >= 0) {
                        if (BridgeLanes.emit(c, m.id(), true, mt)) return;
                        BridgeLanes.route(c, m.id());
                        dispatchArguments(c, true, mt, 1);
                    } else {
                        c.ldc(m.owner()).ldc(m.name()).ldc(m.desc()).aload(0).invokestatic(BRIDGE, "arg", ARG);
                        args(c, mt, 1);
                        c.invokestatic(BRIDGE, "callNamed", CALL_NAMED);
                    }
                    unbox(c, mt.returnType());
                });
            }
        });
    }
}
