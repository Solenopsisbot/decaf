package probe;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.function.Function;

public class PropertyCompatibility {
    static final String FLAG = "log4j2.formatMsgNoLookups";
    static final String KEY = "probe.mutable";
    static Properties retained;

    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    static class Before { static final boolean flag = Boolean.getBoolean(FLAG); }
    static class After { static final boolean flag = Boolean.getBoolean(FLAG); }

    public static void reset() {
        Properties original = System.getProperties();
        String dir = System.getProperty("user.dir");
        check(Before.flag, "launch");
        System.setProperties(null);
        check(original != System.getProperties() && Before.flag && "true".equals(original.getProperty(FLAG)), "retained");
        check(!After.flag && System.getProperty(FLAG) == null && !System.getProperties().containsKey(FLAG)
                && "fallback".equals(System.getProperty(FLAG, "fallback")), "launcher replayed");
        check(dir.equals(System.getProperty("user.dir")) && "UTF-8".equals(System.getProperty("file.encoding")), "VM reset");
    }

    static class Lazy {
        static final String text;
        static { System.setProperty("probe.initialized", "yes"); text = "original"; }
    }

    static class Entry extends AbstractMap.SimpleEntry<String, String> {
        int reads;
        Entry(String key) { super(key, "original"); }
        @Override public String getValue() {
            reads++;
            if (getKey() != null) System.setProperty(getKey(), "changed");
            return Lazy.text;
        }
    }

    public static void absent() {
        Entry e = new Entry(KEY);
        check(!System.getProperties().entrySet().contains(e) && e.reads == 0
                && System.getProperty("probe.initialized") == null, "absent key evaluated value");
    }

    public static void present() {
        System.setProperty(KEY, "original");
        Entry e = new Entry(KEY);
        check(System.getProperties().entrySet().contains(e) && e.reads == 1
                && "changed".equals(System.getProperty(KEY)), "mapping captured after callback");
    }

    public static void nullKey() {
        Entry e = new Entry(null);
        var entries = System.getProperties().entrySet();
        check(!entries.remove(e) && !entries.contains(e) && e.reads == 0, "null key evaluated value");
    }

    public static void identity() {
        Properties p = System.getProperties();
        Function<Object, String> format = Objects::toIdentityString;
        String expected = "java.util.Properties@" + Integer.toHexString(System.identityHashCode(p));
        Object plain = new Object();
        check(plain.toString().equals(format.apply(plain)), "plain");
        check(expected.equals(Objects.toIdentityString(p)) && expected.equals(format.apply(p)), "identity");
    }

    public static void types() {
        Properties p = System.getProperties();
        check(p.keySet() != p.keySet() && p.values() != p.values() && p.entrySet() != p.entrySet(), "cached view");
        for (Object view : List.of(p.keySet(), p.values(), p.entrySet())) {
            check(view instanceof Serializable && !(view instanceof AbstractCollection<?>), "view type");
        }
    }

    public static void callbacks() {
        Properties p = System.getProperties();
        Map<Object, Object> alias = p;
        check("one".equals(alias.computeIfAbsent(KEY, k -> Thread.holdsLock(p) ? "one" : "free")), "absent");
        check("two".equals(alias.computeIfPresent(KEY, (k,v) -> Thread.holdsLock(p) ? "two" : "free")), "present");
        check("three".equals(p.compute(KEY, (k,v) -> Thread.holdsLock(p) ? "three" : "free")), "compute");
        check("four".equals(alias.merge(KEY, "four", (v,n) -> Thread.holdsLock(p) ? n : "free"))
                && "four".equals(System.getProperty(KEY)), "merge");
    }

    static class Source extends AbstractMap<Object, Object> implements Map.Entry<Object, Object> {
        int sizes, keys, values;
        boolean locked = true;
        public int size() {
            sizes++;
            locked &= Thread.holdsLock(System.getProperties());
            return 1;
        }
        public Set<Map.Entry<Object,Object>> entrySet() {
            check(sizes == 1, "source size callback must precede iteration");
            return Collections.singleton(this);
        }
        public Object getKey() { keys++; locked &= Thread.holdsLock(System.getProperties()); return KEY; }
        public Object getValue() { values++; locked &= Thread.holdsLock(System.getProperties()); return "copied"; }
        public Object setValue(Object v) { throw new AssertionError(); }
    }

    public static void bulk() {
        Source source = new Source();
        System.getProperties().putAll(source);
        check(source.sizes == 1 && source.keys == 1 && source.values == 1 && source.locked
                && "copied".equals(System.getProperty(KEY)), "putAll reads " + source.keys + "/" + source.values);
    }

    public static void publication() {
        System.clearProperty(KEY);
        Map<String,String> ordered = new AbstractMap<>() {
            public Set<Map.Entry<String,String>> entrySet() {
                Set<Map.Entry<String,String>> entries = new LinkedHashSet<>();
                entries.add(Map.entry(KEY, "first"));
                entries.add(new SimpleEntry<String,String>("probe.next", "second") {
                    @Override public String getValue() {
                        check("first".equals(System.getProperty(KEY)), "prior mapping was not published");
                        return super.getValue();
                    }
                });
                return entries;
            }
        };
        System.getProperties().putAll(ordered);
        check("second".equals(System.getProperty("probe.next")), "second");
    }

    public static void generator() {
        Properties table = System.getProperties();
        for (Collection<?> view : List.of(table.keySet(), table.values(), table.entrySet())) {
            try {
                view.toArray(n -> {
                    check(Thread.holdsLock(table), "array generator outside table monitor");
                    throw new IllegalStateException();
                });
                throw new AssertionError("generator skipped");
            } catch (IllegalStateException expected) {}
        }
    }

    public static void protectedFirst() { mixed(true); }
    public static void numberFirst() { mixed(false); }
    private static void mixed(boolean protectedFirst) {
        System.setProperty(KEY, "old");
        Map<String,Object> batch = new LinkedHashMap<>();
        String flag = "fabric.event.dumpInvokers";
        if (protectedFirst) batch.put(flag, "true");
        batch.put("probe.number", 7);
        if (!protectedFirst) batch.put(flag, "true");
        System.getProperties().putAll(batch);
    }

    public static void nulls() {
        Properties p = System.getProperties();
        for (Collection<?> c : List.of(p.keySet(), p.values())) {
            check(!c.containsAll(Collections.singleton(null)), "containsAll");
            try { c.contains(null); throw new AssertionError(); } catch (NullPointerException expected) {}
        }
    }

    public static void unsupported() {
        Properties p = System.getProperties();
        for (Collection<?> c : List.of(p.keySet(), p.values(), p.entrySet())) {
            try { c.addAll(Collections.emptyList()); throw new AssertionError("addAll"); }
            catch (UnsupportedOperationException expected) {}
        }
    }

    static ByteArrayInputStream xml() {
        return new ByteArrayInputStream(("<!DOCTYPE properties SYSTEM \"http://java.sun.com/dtd/properties.dtd\">"
                + "<properties><entry key=\"" + KEY + "\">new</entry></properties>").getBytes(StandardCharsets.UTF_8));
    }
    public static void load() throws Exception {
        retained = System.getProperties();
        retained.setProperty(KEY, "old");
        retained.loadFromXML(xml());
    }
    public static void reflective() throws Exception {
        retained = System.getProperties();
        retained.setProperty(KEY, "old");
        Properties.class.getMethod("loadFromXML", InputStream.class).invoke(retained, xml());
    }
    public static void reflectivePlain() throws Exception {
        System.setProperty(KEY, "old");
        Properties.class.getMethod("loadFromXML", InputStream.class).invoke(new Properties(), xml());
        check("old".equals(System.getProperty(KEY)), "unrelated reflective load");
    }
    public static void reflectiveDetached() throws Exception {
        retained = System.getProperties();
        System.setProperties(null);
        System.setProperty(KEY, "current");
        Properties.class.getMethod("loadFromXML", InputStream.class).invoke(retained, xml());
        check("current".equals(System.getProperty(KEY)), "detached reflective load");
    }
    public static void unrelated() throws Exception {
        System.setProperty(KEY, "old");
        new Properties().loadFromXML(xml());
        check("old".equals(System.getProperty(KEY)), "plain Properties tainted launch");
    }
    public static void detached() {
        retained = System.getProperties();
        retained.setProperty(KEY, "old");
        System.setProperties(null);
        retained.clear();
        check(System.getProperty(KEY) == null, "detached taint affected current table");
    }
    public static void removeAll() {
        Properties p = System.getProperties();
        p.put(KEY, "duplicate");
        p.put("probe.second", "duplicate");
        p.values().removeAll(List.of("duplicate", "duplicate"));
    }
    public static void protectedWrite() {
        retained = System.getProperties();
        retained.setProperty("fabric.event.dumpInvokers", "true");
    }
    public static void protectedSystem() {
        retained = System.getProperties();
        System.setProperty("fabric.event.dumpInvokers", "true");
    }

    public static class Reader {
        public static void direct() { System.getProperty(KEY); }
        public static void table() { retained.getProperty(KEY); }
        public static void protectedRead() { retained.getProperty("fabric.event.dumpInvokers"); }
    }
    public static void viewIdentity() {
        Function<Object, String> format = Objects::toIdentityString;
        format.apply(System.getProperties().values());
    }

    static class Holder { static final String first = System.getProperty(KEY); }
    public static class Writer {
        static final String value = new String("distinct");
        public static void publish() throws Exception {
            Class.forName(Holder.class.getName(), false, Writer.class.getClassLoader());
            System.setProperty(KEY, value);
            check(Holder.first == value, "early initialization");
        }
    }
    public static class Throwing {
        static {
            System.setProperty(KEY, Writer.value);
            if (Writer.value != null) throw new IllegalStateException("after write");
        }
        public static void run() {}
    }
    public static class Later {
        public static void verify() {
            String first = Writer.value;
            Properties p = System.getProperties();
            check(p.get(KEY) == first && System.getProperty(KEY) == first && Holder.first == first, "first");
            String next = new String(first);
            check(next != first && System.setProperty(KEY, next) == first && p.getProperty(KEY) == next
                    && System.clearProperty(KEY) == next && Holder.first == first && p.get(KEY) == null, "replacement");
        }
    }

    // Unrewritten JDK control. Simulate Fabric's write after VM initialization.
    public static void main(String[] args) throws Exception {
        System.setProperty(FLAG, "true");
        reset(); absent(); nullKey(); present(); System.clearProperty(KEY); identity(); types(); callbacks(); bulk(); publication(); generator(); nulls(); unsupported();
        load();
        check("new".equals(System.getProperty(KEY)), "XML");
        reflective();
        check("new".equals(System.getProperty(KEY)), "reflective XML");
        reflectivePlain();
        reflectiveDetached();
        check("new".equals(retained.getProperty(KEY)), "detached reflective XML");
        detached();
        check(retained.getProperty(KEY) == null, "detached");
        Properties p = new Properties();
        p.put("one", "duplicate"); p.put("two", "duplicate");
        check(p.values().removeAll(Collections.singleton("duplicate")) && p.isEmpty(), "all matches");
        Writer.publish(); Later.verify();
        try { Throwing.run(); throw new AssertionError(); } catch (ExceptionInInitializerError expected) {}
        Later.verify();
    }
}
