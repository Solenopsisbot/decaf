//! `MethodHandles.Lookup#findStatic`/`findVirtual`/`findConstructor` on a
//! library type whose class file the runtime does not hold (issue #742).
//!
//! The probe compiles with a nested interface and a nested class, but the jar
//! carries only `Probe.class`: the nested class files stay out, so the model
//! holds no method or constructor table for them. The lookups cannot be
//! answered either way and must be counted rather than throw
//! `NoSuchMethodException`. A miss on the held `Probe` class itself must still
//! throw `NoSuchMethodException` and count nothing.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{NativeJar, StdHost, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use zip::write::SimpleFileOptions;

const PROBE: &str = r##"package demo;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

public class Probe {
    public interface Library {
        Object iterator();

        static Library create() {
            return null;
        }
    }

    public interface Child extends Library {}

    public interface Empty {}

    public interface PrivateParent {
        private void helper() {}
    }

    public interface PrivateChild extends PrivateParent {}

    public static class LibraryClass {
        public LibraryClass() {}
    }

    public static class Audit {}

    public static class BaseHeld {
        public void baseVirt() {}

        public static void baseStat() {}
    }

    public static class SubHeld extends BaseHeld {}

    public interface SubRunnable extends Runnable {}

    public static class MyThread extends Thread {}

    static class HeldPkg {
        static Object heldStatic() {
            return null;
        }

        Object heldVirt() {
            return null;
        }
    }

    public static void statMethod() {}

    public void virtMethod() {}

    public static String unheldLibraryLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(Library.class, "iterator", MethodType.methodType(Object.class));
            out += "v-counted";
        } catch (NoSuchMethodException missing) {
            out += "v-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Library.class, "create", MethodType.methodType(Library.class));
            out += "|s-counted";
        } catch (NoSuchMethodException missing) {
            out += "|s-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findConstructor(LibraryClass.class, MethodType.methodType(void.class));
            out += "|c-counted";
        } catch (NoSuchMethodException missing) {
            out += "|c-no-such-method";
        }
        return out;
    }

    public static String nonVoidConstructorLookup() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findConstructor(LibraryClass.class, MethodType.methodType(LibraryClass.class));
            return "counted";
        } catch (NoSuchMethodException missing) {
            return "no-such-method";
        }
    }

    public static String reservedLookupNames() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findStatic(Probe.class, "<clinit>", MethodType.methodType(void.class));
            out += "s-found";
        } catch (NoSuchMethodException missing) {
            out += missing.getMessage();
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Probe.class, "<init>", MethodType.methodType(void.class));
            out += "|v-found";
        } catch (NoSuchMethodException missing) {
            out += "|" + missing.getMessage();
        }
        return out;
    }

    public static String inaccessibleLookupChecks() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findStatic(Library.class, "<init>", MethodType.methodType(void.class));
            out += "s-counted";
        } catch (NoSuchMethodException missing) {
            out += "s-nsme";
        } catch (IllegalAccessException denied) {
            out += "s-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Library.class, "<clinit>", MethodType.methodType(void.class));
            out += "|v-counted";
        } catch (NoSuchMethodException missing) {
            out += "|v-nsme";
        } catch (IllegalAccessException denied) {
            out += "|v-iae";
        }
        try {
            MethodHandles.publicLookup().findStatic(Library.class, "x", null);
            out += "|sn-counted";
        } catch (NullPointerException expected) {
            out += "|sn-npe";
        } catch (NoSuchMethodException missing) {
            out += "|sn-nsme";
        }
        try {
            MethodHandles.publicLookup().findVirtual(Library.class, "x", null);
            out += "|vn-counted";
        } catch (NullPointerException expected) {
            out += "|vn-npe";
        } catch (NoSuchMethodException missing) {
            out += "|vn-nsme";
        }
        try {
            MethodHandles.publicLookup().findConstructor(Library.class, null);
            out += "|cn-counted";
        } catch (NullPointerException expected) {
            out += "|cn-npe";
        } catch (NoSuchMethodException missing) {
            out += "|cn-nsme";
        }
        try {
            MethodHandles.publicLookup().findStatic(HeldPkg.class, "x", null);
            out += "|hn-counted";
        } catch (NullPointerException expected) {
            out += "|hn-npe";
        } catch (NoSuchMethodException missing) {
            out += "|hn-nsme";
        }
        try {
            MethodHandles.publicLookup().findConstructor(HeldPkg.class, null);
            out += "|hc-counted";
        } catch (NullPointerException expected) {
            out += "|hc-npe";
        } catch (NoSuchMethodException missing) {
            out += "|hc-nsme";
        }
        try {
            MethodHandles.lookup().in(Object.class)
                .findStatic(Probe.class, "<init>", MethodType.methodType(void.class));
            out += "|ns-counted";
        } catch (NoSuchMethodException missing) {
            out += "|ns-nsme";
        } catch (IllegalAccessException denied) {
            out += "|ns-iae";
        }
        try {
            MethodHandles.lookup().in(Object.class)
                .findVirtual(Probe.class, "missing", MethodType.methodType(void.class));
            out += "|nv-counted";
        } catch (NoSuchMethodException missing) {
            out += "|nv-nsme";
        } catch (IllegalAccessException denied) {
            out += "|nv-iae";
        }
        try {
            MethodHandles.lookup().in(Object.class).findConstructor(Probe.class, null);
            out += "|nc-counted";
        } catch (NullPointerException expected) {
            out += "|nc-npe";
        } catch (NoSuchMethodException missing) {
            out += "|nc-nsme";
        }
        return out;
    }

    public static String supertypeLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(Audit.class, "toString", MethodType.methodType(String.class));
            out += "toString-counted";
        } catch (NoSuchMethodException missing) {
            out += "toString-nsme";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Audit.class, "finalize", MethodType.methodType(void.class));
            out += "|finalize-counted";
        } catch (NoSuchMethodException missing) {
            out += "|finalize-nsme";
        } catch (IllegalAccessException denied) {
            out += "|finalize-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(SubRunnable.class, "run", MethodType.methodType(void.class));
            out += "|run-counted";
        } catch (NoSuchMethodException missing) {
            out += "|run-nsme";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(MyThread.class, "currentThread", MethodType.methodType(Thread.class));
            out += "|current-counted";
        } catch (NoSuchMethodException missing) {
            out += "|current-nsme";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(SubHeld.class, "baseVirt", MethodType.methodType(void.class));
            out += "|virt-counted";
        } catch (NoSuchMethodException missing) {
            out += "|virt-nsme";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(SubHeld.class, "baseStat", MethodType.methodType(void.class));
            out += "|stat-counted";
        } catch (NoSuchMethodException missing) {
            out += "|stat-nsme";
        }
        return out;
    }

    public static String heldClassMiss() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findVirtual(Probe.class, "missing", MethodType.methodType(void.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return missing.getMessage();
        }
    }

    public static String nullLookupTypes() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup().findStatic(Probe.class, "missing", null);
            out += "s-found";
        } catch (NullPointerException expected) {
            out += "s-npe";
        } catch (NoSuchMethodException missing) {
            out += "s-no-such-method";
        }
        try {
            MethodHandles.publicLookup().findConstructor(int.class, null);
            out += "|c-found";
        } catch (NullPointerException expected) {
            out += "|c-npe";
        } catch (NoSuchMethodException missing) {
            out += "|c-no-such-method";
        }
        try {
            MethodHandles.publicLookup().findVirtual(Probe.class, "missing", null);
            out += "|v-found";
        } catch (NullPointerException expected) {
            out += "|v-npe";
        } catch (NoSuchMethodException missing) {
            out += "|v-no-such-method";
        }
        return out;
    }

    public static String arrayAccessLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "finalize", MethodType.methodType(void.class));
            out += "finalize-counted";
        } catch (NoSuchMethodException missing) {
            out += "finalize-no-such-method";
        } catch (IllegalAccessException denied) {
            out += "finalize-illegal-access";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(int[].class, "wait0", MethodType.methodType(void.class, long.class));
            out += "|wait0-counted";
        } catch (NoSuchMethodException missing) {
            out += "|wait0-no-such-method";
        } catch (IllegalAccessException denied) {
            out += "|wait0-illegal-access";
        }
        return out;
    }

    public static String inheritedInterfaceLookup() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findVirtual(Child.class, "iterator", MethodType.methodType(Object.class));
            return "counted";
        } catch (NoSuchMethodException missing) {
            return "no-such-method";
        }
    }

    public static String inheritedInterfaceStaticLookup() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findStatic(Child.class, "missing", MethodType.methodType(void.class));
            return "counted";
        } catch (NoSuchMethodException missing) {
            return missing.getMessage();
        }
    }

    public static String superinterfaceStaticLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findStatic(Child.class, "iterator", MethodType.methodType(Object.class));
            out += "iterator-counted";
        } catch (NoSuchMethodException missing) {
            out += "iterator-nsme";
        } catch (IllegalAccessException denied) {
            out += "iterator-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Child.class, "missing", MethodType.methodType(void.class));
            out += "|missing-counted";
        } catch (NoSuchMethodException missing) {
            out += "|missing-nsme";
        } catch (IllegalAccessException denied) {
            out += "|missing-iae";
        }
        return out;
    }

    public static String inaccessibleNullNameLookups() throws Throwable {
        String out = "";
        MethodType mt = MethodType.methodType(void.class);
        try {
            MethodHandles.publicLookup().findStatic(HeldPkg.class, null, mt);
            out += "s-counted";
        } catch (NullPointerException expected) {
            out += "s-npe";
        } catch (NoSuchMethodException missing) {
            out += "s-nsme";
        } catch (IllegalAccessException denied) {
            out += "s-iae";
        }
        try {
            MethodHandles.publicLookup().findVirtual(HeldPkg.class, null, mt);
            out += "|v-counted";
        } catch (NullPointerException expected) {
            out += "|v-npe";
        } catch (NoSuchMethodException missing) {
            out += "|v-nsme";
        } catch (IllegalAccessException denied) {
            out += "|v-iae";
        }
        try {
            MethodHandles.lookup().in(Object.class).findStatic(Probe.class, null, mt);
            out += "|n-counted";
        } catch (NullPointerException expected) {
            out += "|n-npe";
        } catch (NoSuchMethodException missing) {
            out += "|n-nsme";
        } catch (IllegalAccessException denied) {
            out += "|n-iae";
        }
        return out;
    }

    public static String nonPublicJdkClassLookups() throws Throwable {
        Class<?> c = java.util.List.of("a").getClass();
        String out = "";
        MethodType mt = MethodType.methodType(void.class);
        try {
            MethodHandles.publicLookup().findStatic(c, "x", null);
            out += "s-counted";
        } catch (NullPointerException expected) {
            out += "s-npe";
        } catch (NoSuchMethodException missing) {
            out += "s-nsme";
        } catch (IllegalAccessException denied) {
            out += "s-iae";
        }
        try {
            MethodHandles.publicLookup().findStatic(c, "<init>", mt);
            out += "|i-counted";
        } catch (NullPointerException expected) {
            out += "|i-npe";
        } catch (NoSuchMethodException missing) {
            out += "|i-nsme";
        } catch (IllegalAccessException denied) {
            out += "|i-iae";
        }
        try {
            MethodHandles.publicLookup().findConstructor(c, null);
            out += "|cn-counted";
        } catch (NullPointerException expected) {
            out += "|cn-npe";
        } catch (NoSuchMethodException missing) {
            out += "|cn-nsme";
        } catch (IllegalAccessException denied) {
            out += "|cn-iae";
        }
        try {
            MethodHandles.publicLookup().findConstructor(c, mt);
            out += "|c-counted";
        } catch (NullPointerException expected) {
            out += "|c-npe";
        } catch (NoSuchMethodException missing) {
            out += "|c-nsme";
        } catch (IllegalAccessException denied) {
            out += "|c-iae";
        }
        return out;
    }

    public static String kindMismatchLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(Probe.class, "statMethod", MethodType.methodType(void.class));
            out += "v-ok";
        } catch (IllegalAccessException denied) {
            out += denied.getMessage();
        } catch (NoSuchMethodException missing) {
            out += "v-nsme:" + missing.getMessage();
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Probe.class, "virtMethod", MethodType.methodType(void.class));
            out += "|s-ok";
        } catch (IllegalAccessException denied) {
            out += "|" + denied.getMessage();
        } catch (NoSuchMethodException missing) {
            out += "|s-nsme:" + missing.getMessage();
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Audit.class, "toString", MethodType.methodType(String.class));
            out += "|o-ok";
        } catch (IllegalAccessException denied) {
            out += "|" + denied.getMessage();
        } catch (NoSuchMethodException missing) {
            out += "|o-nsme:" + missing.getMessage();
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Audit.class, "finalize", MethodType.methodType(void.class));
            out += "|f-ok";
        } catch (IllegalAccessException denied) {
            out += "|" + denied.getMessage();
        } catch (NoSuchMethodException missing) {
            out += "|f-nsme:" + missing.getMessage();
        }
        return out;
    }

    public static Object publicLookupHandle() { return MethodHandles.publicLookup(); }

    public static String hostInterfaceMiss() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findVirtual(Runnable.class, "missing", MethodType.methodType(void.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return missing.getMessage();
        }
    }

    public static String constructorMissOnHeldInterface() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findConstructor(Child.class, MethodType.methodType(void.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return missing.getMessage();
        }
    }

    public static String constructorMissOnArrayWithNullType() throws Throwable {
        try {
            MethodHandles.publicLookup().findConstructor(String[].class, null);
            return "found";
        } catch (NoSuchMethodException missing) {
            return missing.getMessage();
        } catch (Throwable other) {
            return other.getClass().getName() + ": " + other.getMessage();
        }
    }

    public static String arrayVirtualLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "iterator", MethodType.methodType(java.util.Iterator.class));
            out += "iterator-counted";
        } catch (NoSuchMethodException missing) {
            out += "iterator-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "toString", MethodType.methodType(String.class));
            out += "|toString-counted";
        } catch (NoSuchMethodException missing) {
            out += "|toString-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "clone", MethodType.methodType(Object.class));
            out += "|clone-counted";
        } catch (NoSuchMethodException missing) {
            out += "|clone-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(String[].class, "clone", MethodType.methodType(String[].class));
            out += "|cloneArray-counted";
        } catch (NoSuchMethodException missing) {
            out += "|cloneArray-no-such-method";
        }
        return out;
    }

    public static String interfaceObjectMethodStaticLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findStatic(Empty.class, "clone", MethodType.methodType(Object.class));
            out += "clone-found";
        } catch (NoSuchMethodException missing) {
            out += "clone-nsme";
        } catch (IllegalAccessException denied) {
            out += "clone-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Empty.class, "finalize", MethodType.methodType(void.class));
            out += "|finalize-found";
        } catch (NoSuchMethodException missing) {
            out += "|finalize-nsme";
        } catch (IllegalAccessException denied) {
            out += "|finalize-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Empty.class, "wait0", MethodType.methodType(void.class, long.class));
            out += "|wait0-found";
        } catch (NoSuchMethodException missing) {
            out += "|wait0-nsme";
        } catch (IllegalAccessException denied) {
            out += "|wait0-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(Empty.class, "toString", MethodType.methodType(String.class));
            out += "|toString-found";
        } catch (NoSuchMethodException missing) {
            out += "|toString-nsme";
        } catch (IllegalAccessException denied) {
            out += "|toString-iae";
        }
        return out;
    }

    public static String privateLookupTargetLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.Lookup lookup =
                MethodHandles.privateLookupIn(HeldPkg.class, MethodHandles.lookup());
            lookup.findStatic(HeldPkg.class, "heldStatic", MethodType.methodType(Object.class));
            out += "static-ok";
            lookup.findVirtual(HeldPkg.class, "heldVirt", MethodType.methodType(Object.class));
            out += "|virtual-ok";
            lookup.findConstructor(HeldPkg.class, MethodType.methodType(void.class));
            out += "|ctor-ok";
        } catch (Throwable thrown) {
            out += "|error:" + thrown;
        }
        return out;
    }

    public static String privateLookupPackagePeerLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.Lookup lookup =
                MethodHandles.privateLookupIn(PackageAnchor.class, MethodHandles.lookup());
            lookup.findStatic(PackagePeer.class, "peerStatic", MethodType.methodType(Object.class));
            out += "static-ok";
            lookup.findVirtual(PackagePeer.class, "peerVirt", MethodType.methodType(Object.class));
            out += "|virtual-ok";
            lookup.findConstructor(PackagePeer.class, MethodType.methodType(void.class));
            out += "|ctor-ok";
        } catch (Throwable thrown) {
            out += "|error:" + thrown;
        }
        return out;
    }

    public static String exportedJdkClassVirtualMiss() throws Throwable {
        try {
            MethodHandles.publicLookup()
                .findVirtual(java.util.regex.Pattern.class, "missing", MethodType.methodType(void.class));
            return "found";
        } catch (NoSuchMethodException missing) {
            return "nsme";
        } catch (IllegalAccessException denied) {
            return "iae";
        }
    }

    public static String interfaceVirtualObjectProbes() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(Empty.class, "clone", MethodType.methodType(Object.class));
            out += "clone-found";
        } catch (NoSuchMethodException missing) {
            out += "clone-nsme";
        } catch (IllegalAccessException denied) {
            out += "clone-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Empty.class, "finalize", MethodType.methodType(void.class));
            out += "|finalize-found";
        } catch (NoSuchMethodException missing) {
            out += "|finalize-nsme";
        } catch (IllegalAccessException denied) {
            out += "|finalize-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(Empty.class, "wait0", MethodType.methodType(void.class, long.class));
            out += "|wait0-found";
        } catch (NoSuchMethodException missing) {
            out += "|wait0-nsme";
        } catch (IllegalAccessException denied) {
            out += "|wait0-iae";
        }
        return out;
    }

    public static String privateInterfaceMethodLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findVirtual(PrivateChild.class, "helper", MethodType.methodType(void.class));
            out += "v-found";
        } catch (NoSuchMethodException missing) {
            out += "v-nsme";
        } catch (IllegalAccessException denied) {
            out += "v-iae";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(PrivateChild.class, "helper", MethodType.methodType(void.class));
            out += "|s-found";
        } catch (NoSuchMethodException missing) {
            out += "|s-nsme";
        } catch (IllegalAccessException denied) {
            out += "|s-iae";
        }
        return out;
    }

    public static String primitiveAndArrayLookups() throws Throwable {
        String out = "";
        try {
            MethodHandles.publicLookup()
                .findConstructor(int.class, MethodType.methodType(void.class));
            out += "c-counted";
        } catch (NoSuchMethodException missing) {
            out += "c-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findConstructor(String[].class, MethodType.methodType(void.class));
            out += "|ac-counted";
        } catch (NoSuchMethodException missing) {
            out += "|ac-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(int.class, "missing", MethodType.methodType(void.class));
            out += "|s-counted";
        } catch (NoSuchMethodException missing) {
            out += "|s-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findVirtual(int.class, "missing", MethodType.methodType(void.class));
            out += "|v-counted";
        } catch (NoSuchMethodException missing) {
            out += "|v-no-such-method";
        }
        try {
            MethodHandles.publicLookup()
                .findStatic(String[].class, "valueOf", MethodType.methodType(String.class, String.class));
            out += "|as-counted";
        } catch (NoSuchMethodException missing) {
            out += "|as-no-such-method";
        }
        return out;
    }
}

class PackageAnchor {
    static Object anchorStatic() {
        return null;
    }

    Object anchorVirt() {
        return null;
    }
}

class PackagePeer {
    static Object peerStatic() {
        return null;
    }

    Object peerVirt() {
        return null;
    }
}
"##;

fn javac() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

struct Fixture {
    root: PathBuf,
    jar: NativeJar,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn build(test: &str) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = scratch::unique_path(&format!(
            "horizon-native-java-library-lookup-{test}-{}-{unique}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let mut fixture = Self {
            root,
            jar: NativeJar::default(),
        };
        let classes = fixture.root.join("classes");
        let file = fixture.root.join("src/demo/Probe.java");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, PROBE).unwrap();
        let status = Command::new(javac())
            .args(["--release", "21", "-d"])
            .arg(&classes)
            .arg(&file)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "javac failed for library-lookup fixture {test}"
        );

        let jar_path = fixture.root.join("library-lookup.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
        zip.start_file("fabric.mod.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            br#"{"id":"library-lookup-fixture","version":"1.0","entrypoints":{"main":"demo.Probe"}}"#,
        )
        .unwrap();
        for class in files_under(&classes.join("demo")) {
            // Only Probe.class and the nested Child interface go into the jar:
            // the Library and LibraryClass class files stay out, so the runtime
            // holds no method table for them.
            let name = class.file_name().unwrap().to_str().unwrap();
            if name.ends_with("$Library.class") || name.ends_with("$LibraryClass.class") {
                continue;
            }
            let entry = class
                .strip_prefix(&classes)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(&fs::read(class).unwrap()).unwrap();
        }
        zip.finish().unwrap();

        fixture.jar = NativeJar::from_path(&jar_path).unwrap();
        fixture
    }

    fn text_and_count(&self, method: &str) -> (String, usize) {
        let mut host = self.jar.seed_host(StdHost::new());
        let text = match self
            .jar
            .invoke_method_with_args(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            )
            .unwrap_or_else(|error| panic!("{method} failed: {error}"))
        {
            Value::Ref(Some(text)) => text,
            other => panic!("{method} did not return a string: {other:?}"),
        };
        (text, host.unknown_host_call_count())
    }
}

#[test]
fn unheld_library_lookups_are_counted_instead_of_no_such_method() {
    let fixture = Fixture::build("unheld");
    let (text, counted) = fixture.text_and_count("unheldLibraryLookups");
    assert_eq!(text, "v-counted|s-counted|c-counted");
    assert_eq!(counted, 3, "each unheld library lookup should be counted");
}

#[test]
fn reserved_lookup_names_match_java_messages_without_counting() {
    let fixture = Fixture::build("reserved");
    let (text, counted) = fixture.text_and_count("reservedLookupNames");
    assert_eq!(
        text,
        "illegal method name: <clinit>|illegal method name: <init>"
    );
    assert_eq!(counted, 0);
}

#[test]
fn a_miss_on_a_held_class_matches_java_message_without_counting() {
    let fixture = Fixture::build("held");
    let (text, counted) = fixture.text_and_count("heldClassMiss");
    assert_eq!(
        text,
        "no such method: demo.Probe.missing()void/invokeVirtual"
    );
    assert_eq!(counted, 0);
}

#[test]
fn non_void_constructor_lookup_is_counted() {
    let fixture = Fixture::build("non-void-ctor");
    let (text, counted) = fixture.text_and_count("nonVoidConstructorLookup");
    assert_eq!(text, "counted");
    assert_eq!(counted, 1);
}

#[test]
fn primitive_and_array_lookups_are_counted() {
    let fixture = Fixture::build("primitive-array");
    let (text, counted) = fixture.text_and_count("primitiveAndArrayLookups");
    assert_eq!(
        text,
        "c-counted|ac-no-such-method|s-counted|v-counted|as-counted"
    );
    assert_eq!(counted, 4);
}

#[test]
fn array_virtual_lookups_are_counted() {
    let fixture = Fixture::build("array-virtual");
    let (text, counted) = fixture.text_and_count("arrayVirtualLookups");
    assert_eq!(
        text,
        "iterator-counted|toString-counted|clone-counted|cloneArray-counted"
    );
    assert_eq!(counted, 4);
}

#[test]
fn null_method_types_throw_null_pointer_without_counting() {
    let fixture = Fixture::build("null-type");
    let (text, counted) = fixture.text_and_count("nullLookupTypes");
    assert_eq!(text, "s-npe|c-npe|v-npe");
    assert_eq!(counted, 0);
}

#[test]
fn array_access_lookups_are_counted() {
    let fixture = Fixture::build("array-access");
    let (text, counted) = fixture.text_and_count("arrayAccessLookups");
    assert_eq!(text, "finalize-counted|wait0-counted");
    assert_eq!(counted, 2);
}

#[test]
fn interface_static_lookups_use_public_object_methods_only() {
    let fixture = Fixture::build("interface-object");
    let (text, counted) = fixture.text_and_count("interfaceObjectMethodStaticLookups");
    assert_eq!(text, "clone-nsme|finalize-nsme|wait0-nsme|toString-iae");
    assert_eq!(counted, 0);
}

#[test]
fn private_lookup_target_allows_lookups_on_held_non_public_class() {
    let fixture = Fixture::build("private-target");
    let (text, counted) = fixture.text_and_count("privateLookupTargetLookups");
    assert_eq!(text, "static-ok|virtual-ok|ctor-ok");
    assert_eq!(counted, 0);
}

#[test]
fn recorded_private_lookup_package_access_allows_same_package_members() {
    let fixture = Fixture::build("private-target-package");
    let (text, counted) = fixture.text_and_count("privateLookupPackagePeerLookups");
    assert_eq!(text, "static-ok|virtual-ok|ctor-ok");
    assert_eq!(counted, 0);
}

#[test]
fn exported_jdk_class_virtual_miss_is_definite() {
    let fixture = Fixture::build("exported-jdk-class");
    let (text, counted) = fixture.text_and_count("exportedJdkClassVirtualMiss");
    assert_eq!(text, "nsme");
    assert_eq!(counted, 0);
}

#[test]
fn interface_virtual_probes_reject_non_public_object_methods() {
    let fixture = Fixture::build("interface-virtual");
    let (text, counted) = fixture.text_and_count("interfaceVirtualObjectProbes");
    assert_eq!(text, "clone-nsme|finalize-nsme|wait0-nsme");
    assert_eq!(counted, 0);
}

#[test]
fn private_interface_methods_are_not_inherited_candidates() {
    let fixture = Fixture::build("private-interface");
    let (text, counted) = fixture.text_and_count("privateInterfaceMethodLookups");
    assert_eq!(text, "v-nsme|s-nsme");
    assert_eq!(counted, 0);
}

#[test]
fn inherited_member_lookup_through_unheld_supertype_is_counted() {
    let fixture = Fixture::build("inherited");
    let (text, counted) = fixture.text_and_count("inheritedInterfaceLookup");
    assert_eq!(text, "counted");
    assert_eq!(counted, 1);
}

#[test]
fn static_miss_on_held_interface_counts_unheld_superinterfaces() {
    let fixture = Fixture::build("inherited-static");
    let (text, counted) = fixture.text_and_count("inheritedInterfaceStaticLookup");
    assert_eq!(text, "counted");
    assert_eq!(counted, 1);
}

#[test]
fn static_superinterface_lookups_are_counted_instead_of_rejected() {
    let fixture = Fixture::build("superinterface-static");
    let (text, counted) = fixture.text_and_count("superinterfaceStaticLookups");
    assert_eq!(text, "iterator-counted|missing-counted");
    assert_eq!(counted, 2);
}

#[test]
fn inaccessible_or_narrowed_lookups_with_null_name_are_counted_before_npe() {
    let fixture = Fixture::build("inaccessible-null-name");
    let (text, counted) = fixture.text_and_count("inaccessibleNullNameLookups");
    assert_eq!(text, "s-counted|v-counted|n-counted");
    assert_eq!(counted, 3);
}

#[test]
fn non_public_jdk_class_lookups_are_counted_before_type_and_name_checks() {
    let fixture = Fixture::build("non-public-jdk");
    let (text, counted) = fixture.text_and_count("nonPublicJdkClassLookups");
    assert_eq!(text, "s-counted|i-counted|cn-counted|c-counted");
    assert_eq!(counted, 4);
}

#[test]
fn kind_mismatch_and_object_methods_on_static_throw_illegal_access() {
    let fixture = Fixture::build("kind-mismatch");
    let (text, counted) = fixture.text_and_count("kindMismatchLookups");
    assert_eq!(
        text,
        "no such method: demo.Probe.statMethod()void/invokeVirtual|".to_owned()
            + "no such method: demo.Probe.virtMethod()void/invokeStatic|"
            + "no such method: demo.Probe$Audit.toString()String/invokeStatic|"
            + "no such method: demo.Probe$Audit.finalize()void/invokeStatic"
    );
    assert_eq!(counted, 0);
}

#[test]
fn opaque_lookup_operands_are_counted_instead_of_throwing_npe() {
    use horizon_native_java::{HostKind, HostRef};
    let fixture = Fixture::build("opaque");
    let mut host = fixture.jar.seed_host(StdHost::new());
    let opaque = Value::Host(HostRef::new(HostKind::Class, "demo/Probe"));
    let opaque_text = Value::Ref(Some("demo/Probe".into()));
    let class = Value::Host(HostRef::new(HostKind::Class, "demo/Probe"));
    let name = Value::Ref(Some("missing".into()));
    let method_type = Value::Host(HostRef::new(HostKind::MethodType, "()V"));
    let lookup = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            "publicLookupHandle",
            "()Ljava/lang/Object;",
            None,
            &[],
            &mut host,
        )
        .expect("publicLookupHandle");
    let member_descriptor = "(Ljava/lang/Class;Ljava/lang/String;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;";
    let constructor_descriptor =
        "(Ljava/lang/Class;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;";
    let cases = [
        // A String in the Class slot: not a Class handle (counted, not NPE).
        (
            "findStatic",
            member_descriptor,
            vec![opaque_text.clone(), name.clone(), method_type.clone()],
        ),
        // A Class handle in the String name slot.
        (
            "findVirtual",
            member_descriptor,
            vec![class.clone(), opaque.clone(), method_type.clone()],
        ),
        // A String in the MethodType slot.
        (
            "findStatic",
            member_descriptor,
            vec![class.clone(), name.clone(), opaque_text.clone()],
        ),
        (
            "findConstructor",
            constructor_descriptor,
            vec![opaque_text.clone(), method_type.clone()],
        ),
        (
            "findConstructor",
            constructor_descriptor,
            vec![class.clone(), opaque_text.clone()],
        ),
    ];
    for (method, descriptor, args) in cases {
        let before = host.unknown_host_call_count();
        let result = fixture
            .jar
            .invoke_method_with_args(
                "java/lang/invoke/MethodHandles$Lookup",
                method,
                descriptor,
                Some(lookup.clone()),
                &args,
                &mut host,
            )
            .unwrap_or_else(|error| panic!("{method} failed: {error}"));
        assert!(
            matches!(result, Value::Host(ref handle) if handle.kind() == HostKind::UnknownValue),
            "{method}: {result:?}"
        );
        assert_eq!(host.unknown_host_call_count(), before + 1, "{method}");
    }
}

#[test]
fn host_interface_virtual_miss_uses_invoke_interface() {
    let fixture = Fixture::build("host-interface");
    let (text, counted) = fixture.text_and_count("hostInterfaceMiss");
    assert_eq!(
        text,
        "no such method: java.lang.Runnable.missing()void/invokeInterface"
    );
    assert_eq!(counted, 0);
}

#[test]
fn constructor_miss_on_held_interface_is_definite() {
    let fixture = Fixture::build("constructor-interface");
    let (text, counted) = fixture.text_and_count("constructorMissOnHeldInterface");
    assert_eq!(
        text,
        "no such constructor: demo.Probe$Child.<init>()void/newInvokeSpecial"
    );
    assert_eq!(counted, 0);
}

#[test]
fn array_constructor_miss_precedes_null_method_type() {
    let fixture = Fixture::build("constructor-array");
    let (text, counted) = fixture.text_and_count("constructorMissOnArrayWithNullType");
    assert_eq!(text, "no constructor for array class: [Ljava.lang.String;");
    assert_eq!(counted, 0);
}

#[test]
fn inaccessible_or_narrowed_lookups_are_counted_before_type_and_name_checks() {
    let fixture = Fixture::build("inaccessible");
    let (text, counted) = fixture.text_and_count("inaccessibleLookupChecks");
    assert_eq!(
        text,
        "s-counted|v-counted|sn-counted|vn-counted|cn-counted|hn-counted|hc-counted|ns-counted|nv-counted|nc-counted"
    );
    assert_eq!(counted, 10);
}

#[test]
fn unheld_and_held_supertype_misses_are_counted() {
    let fixture = Fixture::build("supertype");
    let (text, counted) = fixture.text_and_count("supertypeLookups");
    assert_eq!(
        text,
        "toString-counted|finalize-counted|run-counted|current-counted|virt-counted|stat-counted"
    );
    assert_eq!(counted, 6);
}
