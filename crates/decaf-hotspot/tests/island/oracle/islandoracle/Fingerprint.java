package islandoracle;

import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;

/**
 * Structural fingerprint of the island classes, appended after the value oracle only when
 * -Doracle.fingerprint=<file of class names> is set (so the main oracle text is unchanged otherwise).
 *
 * Why: Mixin's debug export writes only classes a Mixin touched, so a class changed only by an
 * access widener / class tweaker (ARGB, IndexMerger) is invisible to the woven-bytes diff. This
 * prints, through reflection in whatever loader defined the oracle (Knot on the reference side,
 * the island loader on the candidate side), every class's modifiers, supertypes and declared
 * members with their modifiers. Generated Mixin names are normalised exactly as tools/Woven does.
 * Classes are looked up with initialize=false, after the oracle ran, so nothing here can change
 * the value results above it.
 */
final class Fingerprint {
    static String norm(String s) {
        return s.replaceAll("\\$md\\$[0-9a-f]{6}\\$", "\\$md\\$S\\$")
                .replaceAll("\\b([a-zA-Z]+)\\$[a-z]{3}[0-9a-f]{3}\\$", "$1\\$UID\\$");
    }

    static void run(StringBuilder out) {
        String f = System.getProperty("oracle.fingerprint");
        if (f == null || f.isEmpty()) return;
        List<String> names;
        try { names = Files.readAllLines(Path.of(f)); } catch (Exception e) { out.append("FP-ERROR ").append(e).append('\n'); return; }
        ClassLoader l = Fingerprint.class.getClassLoader();
        out.append("== fingerprint\n");
        for (String n : names) {
            n = n.strip();
            if (n.isEmpty() || n.startsWith("#")) continue;
            try {
                Class<?> c = Class.forName(n, false, l);
                out.append("FP ").append(n).append(" mods=").append(c.getModifiers())
                        .append(" super=").append(c.getSuperclass() == null ? "-" : c.getSuperclass().getName())
                        .append(" ifaces=").append(Arrays.stream(c.getInterfaces()).map(Class::getName).sorted().toList()).append('\n');
                TreeSet<String> m = new TreeSet<>();
                for (Field x : c.getDeclaredFields()) m.add("F " + x.getModifiers() + " " + x.getType().getName() + " " + x.getName());
                for (Method x : c.getDeclaredMethods()) m.add("M " + x.getModifiers() + " " + x.getReturnType().getName() + " " + x.getName() + Arrays.toString(x.getParameterTypes()));
                for (Constructor<?> x : c.getDeclaredConstructors()) m.add("C " + x.getModifiers() + " " + Arrays.toString(x.getParameterTypes()));
                for (String s : m) out.append("  ").append(norm(s)).append('\n');
            } catch (Throwable t) {
                out.append("FP ").append(n).append(" => THROW ").append(t.getClass().getName()).append(' ').append(t.getMessage()).append('\n');
            }
        }
    }
}
