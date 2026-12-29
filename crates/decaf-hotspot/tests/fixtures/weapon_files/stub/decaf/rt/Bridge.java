package decaf.rt;

import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;

/**
 * The bridge's Java face without the native: routes are facts rows. The two weapon calls go to
 * {@code WeaponFiles} first, as Rust is to send them, and are counted when it has no answer. An
 * {@code Identifier} answers from the text given to it. Every other call is counted.
 */
public class Bridge {
    private static final String IDENTIFIER = " net/minecraft/resources/Identifier ";
    private static final String PACKS = " net/minecraft/server/packs/resources/";

    static List<String> rows;
    static final List<String> counted = new ArrayList<>();
    /** The namespace and path of each fixture {@code Identifier}. */
    static final Map<Object, String[]> texts = new IdentityHashMap<>();
    static int paths;

    static long firing;
    static Object[] ids;
    static byte[][] files;

    public static Object arg(Object o) { return o; }
    static int tryIsShim(String digest, String name) { return -1; }
    public static int unI(Object o) { return o instanceof Boolean b ? b ? 1 : 0 : o instanceof Integer i ? i : 0; }
    public static boolean unZ(Object o) { return unI(o) != 0; }
    public static Refused refuse(String what) { throw new IllegalStateException(what); }
    public static Object getStatic(int id) { return null; }

    public static Object call(int id, Object receiver, Object[] args) {
        String row = rows.get(id);
        Object answer = null;
        if (row.contains(IDENTIFIER + "getPath ()")) {
            paths++;
            answer = texts.get(receiver)[1];
        } else if (row.contains(IDENTIFIER + "compareTo (")) {
            // 26.3: the path, then the namespace.
            String[] left = texts.get(receiver), right = texts.get(args[0]);
            int order = left[1].compareTo(right[1]);
            answer = order != 0 ? order : left[0].compareTo(right[0]);
        } else if (row.contains(PACKS + "MultiPackResourceManager listResources (")) {
            try {
                answer = WeaponFiles.list(firing, ids, files, args[1]);
            } catch (Throwable thrown) {
                throw Bridge.<RuntimeException>sneaky(thrown);
            }
        } else if (row.contains(PACKS + "Resource open ()")) {
            answer = WeaponFiles.open(firing, receiver);
        }
        if (answer != null) return answer;
        counted.add(row);
        throw new IllegalStateException("counted " + row);
    }

    @SuppressWarnings("unchecked")
    private static <T extends Throwable> T sneaky(Throwable thrown) throws T { throw (T) thrown; }
}
