package decaf.rt.sandbox;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.instruction.InvokeInstruction;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.jar.JarFile;

/** Count symbolic JDK invoke sites gated by Policy.direct in the top-level classes of each jar. */
public final class Sweep {
    public static void main(String[] args) throws Exception {
        var sites = new TreeMap<String, Integer>();
        var jars = new HashMap<String, Set<String>>();
        ClassFile classFile = ClassFile.of();
        for (String input : args) {
            String filename = Path.of(input).getFileName().toString();
            try (var jar = new JarFile(input)) {
                var classes = jar.stream().filter(entry -> entry.getName().endsWith(".class")
                        && !entry.getName().startsWith("META-INF/")).toList();
                for (var entry : classes) {
                    try (var stream = jar.getInputStream(entry)) {
                        count(classFile.parse(stream.readAllBytes()), filename, sites, jars);
                    }
                }
            }
        }
        sites.forEach((member, count) ->
                System.out.printf("%s\t%d\t%d%n", member, count, jars.get(member).size()));
    }

    private static void count(ClassModel model, String jar,
            Map<String, Integer> sites, Map<String, Set<String>> jars) {
        for (var method : model.methods()) {
            var code = method.code();
            if (code.isEmpty()) continue;
            for (var element : code.get()) {
                if (!(element instanceof InvokeInstruction call)) continue;
                String owner = call.owner().asInternalName();
                if (!Policy.jdk(owner)) continue;
                String name = call.name().stringValue();
                String type = call.type().stringValue();
                var action = Policy.direct(owner, name, type);
                if (action == Policy.Action.PASS) continue;
                String member = action + " " + owner + "#" + name + (name.equals("<init>") ? type : "");
                sites.merge(member, 1, Integer::sum);
                jars.computeIfAbsent(member, ignored -> new HashSet<>()).add(jar);
            }
        }
    }
}
