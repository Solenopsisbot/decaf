package decaf.rt;

import java.util.Arrays;

/** Exercise the unmodified audit with one incorrect key at a time on the shipped classes. */
public final class CustomValueAudit {
    public static void negatives(String[] rows) {
        for (String suffix : new String[]{"ObjectImpl", "ArrayImpl"}) {
            String owner = "net/fabricmc/loader/impl/metadata/CustomValueImpl$" + suffix;
            if (!Carriers.isShimClass(owner)) continue; // Other releases and partial fixtures.
            String[] keys = Arrays.stream(rows).filter(r -> r.startsWith(owner + "|")).toArray(String[]::new);
            if (keys.length != 2) throw new AssertionError(Arrays.toString(keys));
            for (int i = 0; i < keys.length; i++) {
                String key = keys[i];
                String name = key.substring(key.indexOf('#') + 1, key.indexOf('('));
                String expected = "Allowlist identity shim leaked default: " + owner
                        + " -> java.lang.Iterable#" + name;
                for (String wrong : new String[]{
                        key.replace(owner, owner + "Other"),
                        key.replace("java/lang/Iterable", "java/util/Collection"),
                        key.replace("#" + name, "#other"),
                        key.replace("(", "(I")}) {
                    String[] mutated = keys.clone();
                    mutated[i] = wrong;
                    try {
                        B4B5Scanner.auditAllowlist(new String[0], new String[]{owner}, mutated);
                    } catch (AssertionError error) {
                        if (!expected.equals(error.getMessage())) throw error;
                        System.out.println("[B4B5Scanner] rejected " + wrong);
                        continue;
                    }
                    throw new AssertionError("accepted " + wrong);
                }
            }
        }
    }
}
