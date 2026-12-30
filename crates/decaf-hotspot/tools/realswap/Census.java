package decaf.rt.real.swap;

import java.nio.file.Path;
import java.util.Map;
import java.util.TreeMap;

/**
 * Prints what the rule selects in a game jar: {@code Census versionFile gameJar cache}. With field
 * keys after that, says which methods made each one changeable. That is what a reviewer reads
 * before a field goes into the version file as {@code current}.
 */
public final class Census {
    public static void main(String[] a) throws Exception {
        if (a.length > 3) {
            WorldTable table = WorldTable.load(Path.of(a[0]), Path.of(a[1]), Path.of(a[2]));
            FieldUse use = new FieldUse(table.nested, key -> {
                int h = key.indexOf('#');
                WorldTable.Type t = table.declaring(key.substring(0, h), key.substring(h + 1));
                return t == null ? key : t.name + key.substring(h);
            });
            java.util.List<byte[]> all = WorldTable.classes(java.nio.file.Files.readAllBytes(Path.of(a[1])));
            for (byte[] b : all) {
                use.read(java.lang.classfile.ClassFile.of().parse(b));
            }
            for (int i = 3; i < a.length; i++) {
                System.out.println(a[i] + " " + use.kind(a[i]) + " " + new java.util.TreeSet<>(use.why.getOrDefault(a[i], java.util.Set.of())));
            }
            return;
        }
        long t0 = System.nanoTime();
        WorldTable t = WorldTable.load(Path.of(a[0]), Path.of(a[1]), Path.of(a[2]));
        System.out.println("version " + t.version + ", table in ms " + (System.nanoTime() - t0) / 1_000_000);
        Map<String, Integer> roots = new TreeMap<>();
        Map<String, Integer> fields = new TreeMap<>();
        int all = 0;
        int state = 0;
        int inherits = 0;
        int interfaces = 0;
        int records = 0;
        for (WorldTable.Type c : t.types()) {
            all++;
            if (c.isInterface) interfaces++;
            if (c.isRecord) records++;
            String group = c.world() ? "world" : c.isRecord ? "record" : WorldTable.stateful(c) ? "state"
                : c.markRoot() != null ? "below state" : c.isInterface ? "interface" : "unmarked";
            if (c.world()) roots.merge(t.rootOf(c), 1, Integer::sum);
            else if (WorldTable.stateful(c)) state++;
            else if (c.markRoot() != null) inherits++;
            c.fields().forEach((f, k) -> fields.merge(group + ", instance, " + k, 1, Integer::sum));
            c.statics().forEach((f, k) -> fields.merge("any, static, " + k, 1, Integer::sum));
        }
        System.out.println("game classes " + all + ", interfaces " + interfaces + ", records " + records);
        System.out.println("world by root " + roots + ", sum " + roots.values().stream().mapToInt(i -> i).sum());
        System.out.println("other classes with a field that can change " + state + ", their subclasses without one " + inherits);
        long marks = java.util.stream.StreamSupport.stream(t.types().spliterator(), false)
            .filter(c -> c.name.equals(c.markRoot())).count();
        System.out.println("classes that get the mark field " + marks);
        fields.forEach((k, v) -> System.out.println("fields: " + k + " " + v));
    }
}
