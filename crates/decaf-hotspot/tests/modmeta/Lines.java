import net.fabricmc.loader.api.ModContainer;
import net.fabricmc.loader.api.metadata.ModMetadata;
import net.fabricmc.loader.api.metadata.ModOrigin;

/**
 * The lines both sides print for one container (hotspot-modmeta). Only members Decaf's HotSpot
 * host answers exactly appear here (`fabric_exact.rs` in horizon-native-java); the counted ones
 * have their own checks. The oracle (`Oracle.java`, real Fabric Loader 0.20.1) and the mod-side
 * probe (`fabric_modmeta.rs` compiles this file into the probe mod) share it verbatim, so the two
 * outputs compare line for line.
 */
public final class Lines {
    /** Custom keys probed with containsCustomValue on every case. */
    static final String[] CUSTOM = {"modmenu", "a", "missing", ""};

    /**
     * One case's lines. `withVersion` adds `getVersion()`'s, which HotSpot answers only once the
     * version handle crosses as `SemanticVersionImpl` (hotspot-gamemodels-r2): until then the
     * call is counted and the probe leaves it out.
     */
    public static String render(String name, ModContainer container, boolean withVersion) {
        return render(name, container, withVersion, true);
    }

    /**
     * `withOrigin` false leaves out `getOrigin()`'s lines, for a container whose origin HotSpot
     * counts (the loader's own `fabricloader`: Decaf has no real loader jar path).
     */
    public static String render(String name, ModContainer container, boolean withVersion, boolean withOrigin) {
        StringBuilder out = new StringBuilder();
        ModMetadata meta = container.getMetadata();
        line(out, name, "container.class", container.getClass().getName());
        line(out, name, "container.toString", container.toString());
        line(out, name, "meta.class", meta.getClass().getName());
        line(out, name, "meta.same", String.valueOf(meta == container.getMetadata()));
        line(out, name, "meta.toString", normalize(meta.toString()));
        line(out, name, "meta.equalsSelf", String.valueOf(meta.equals(meta)));
        line(out, name, "meta.id", meta.getId());
        line(out, name, "meta.idSame", String.valueOf(meta.getId() == meta.getId()));
        line(out, name, "meta.name", meta.getName());
        line(out, name, "meta.description", meta.getDescription());
        line(out, name, "meta.type", meta.getType());
        line(out, name, "meta.environment", String.valueOf(meta.getEnvironment()));
        for (String key : CUSTOM) {
            line(out, name, "meta.containsCustomValue(" + key + ")", String.valueOf(meta.containsCustomValue(key)));
        }
        // Present and absent custom values: exact `CustomValueImpl$*` shim objects.
        for (String key : CUSTOM) {
            net.fabricmc.loader.api.metadata.CustomValue cv = meta.getCustomValue(key);
            line(out, name, "meta.getCustomValue(" + key + ")", renderCustomValue(cv));
        }
        // realpack-r6 NB6: the map wraps a `HashMap`, which takes a null key and holds none.
        line(out, name, "meta.containsCustomValue(null)", String.valueOf(meta.containsCustomValue(null)));
        line(out, name, "meta.getCustomValue(null)", String.valueOf(meta.getCustomValue(null)));
        // realpack-r6: `provides`, wrapped once into a final field.
        java.util.Collection<String> provides = meta.getProvides();
        line(out, name, "meta.provides.class", provides.getClass().getName());
        line(out, name, "meta.provides", provides.toString());
        line(out, name, "meta.provides.same", String.valueOf(provides == meta.getProvides()));
        java.util.Map<String, net.fabricmc.loader.api.metadata.CustomValue> values = meta.getCustomValues();
        line(out, name, "customValues.class", values.getClass().getName());
        line(out, name, "customValues.same", String.valueOf(values == meta.getCustomValues()));
        line(out, name, "customValues.size", String.valueOf(values.size()));
        line(out, name, "customValues.isEmpty", String.valueOf(values.isEmpty()));
        line(out, name, "customValues.keys", new java.util.ArrayList<>(values.keySet()).toString());
        for (String key : CUSTOM) {
            boolean present = values.containsKey(key);
            line(out, name, "customValues.containsKey(" + key + ")", String.valueOf(present));
            net.fabricmc.loader.api.metadata.CustomValue v = values.get(key);
            line(out, name, "customValues.get(" + key + ").same", String.valueOf(v == meta.getCustomValue(key)));
        }
        line(out, name, "customValues.containsKey(null)", String.valueOf(values.containsKey(null)));
        if (withOrigin) {
            ModOrigin origin = container.getOrigin();
            line(out, name, "origin.class", origin.getClass().getName());
            line(out, name, "origin.same", String.valueOf(origin == container.getOrigin()));
            line(out, name, "origin.kind", String.valueOf(origin.getKind()));
            line(out, name, "origin.toString", origin.toString());
            if (origin.getKind() == ModOrigin.Kind.PATH) {
                java.util.List<java.nio.file.Path> paths = origin.getPaths();
                java.nio.file.Path path = paths.get(0);
                line(out, name, "origin.paths.class", paths.getClass().getName());
                line(out, name, "origin.paths.same", String.valueOf(paths == origin.getPaths()));
                line(out, name, "origin.paths.size", String.valueOf(paths.size()));
                line(out, name, "origin.paths.path.class", ((Object) path).getClass().getName());
                line(out, name, "origin.paths.path.same", String.valueOf(path == origin.getPaths().get(0)));
                line(out, name, "origin.paths.path", path.toString());
                line(out, name, "origin.paths.file", path.toFile().getPath());
                // Mutable, and the origin's own field: put back before anything else reads it.
                // A built-in may hold another list class, which its class line shows.
                if (paths instanceof java.util.ArrayList) {
                    paths.add(path);
                    line(out, name, "origin.paths.added", String.valueOf(origin.getPaths().size()));
                    paths.remove(1);
                    line(out, name, "origin.paths.removed", String.valueOf(origin.getPaths().size()));
                }
            }
            if (origin.getKind() == ModOrigin.Kind.NESTED) {
                line(out, name, "origin.parentModId", origin.getParentModId());
                line(out, name, "origin.parentSubLocation", origin.getParentSubLocation());
            }
        }
        if (withVersion) {
            line(out, name, "version.class", meta.getVersion().getClass().getName());
            line(out, name, "version.toString", meta.getVersion().toString());
            line(out, name, "version.friendly", meta.getVersion().getFriendlyString());
        }
        return out.toString();
    }

    static String renderCustomValue(net.fabricmc.loader.api.metadata.CustomValue cv) {
        if (cv == null) return "null";
        StringBuilder sb = new StringBuilder();
        sb.append(cv.getClass().getName()).append('|').append(cv.getType()).append('|')
                .append(normalize(cv.toString())).append('=');
        var type = cv.getType();
        if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.OBJECT) {
            var obj = cv.getAsObject();
            sb.append('{').append(obj.size()).append(':');
            var it = obj.iterator();
            sb.append(it.getClass().getName()).append(':');
            boolean first = true;
            while (it.hasNext()) {
                var e = it.next();
                if (!first) sb.append(',');
                first = false;
                sb.append(e.getKey()).append("->").append(renderCustomValue(e.getValue()))
                        .append("[same=").append(e.getValue() == obj.get(e.getKey())).append(']');
            }
            sb.append(";nullKey=").append(obj.containsKey(null)).append('/').append(obj.get(null));
            sb.append('}');
        } else if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.ARRAY) {
            var arr = cv.getAsArray();
            sb.append('[').append(arr.size()).append(':');
            var it = arr.iterator();
            sb.append(it.getClass().getName()).append(':');
            int idx = 0;
            while (it.hasNext()) {
                var elem = it.next();
                if (idx > 0) sb.append(',');
                sb.append(renderCustomValue(elem))
                        .append("[same=").append(elem == arr.get(idx)).append(']');
                idx++;
            }
            try {
                arr.get(arr.size());
                sb.append(";oob=NONE");
            } catch (IndexOutOfBoundsException e) {
                sb.append(";oob=").append(e.getMessage());
            }
            sb.append(']');
        } else if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.STRING) {
            String s = cv.getAsString();
            sb.append('"').append(s).append("\"[same=").append(s == cv.getAsString()).append(']');
        } else if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.NUMBER) {
            Number n = cv.getAsNumber();
            sb.append(n.getClass().getName()).append('(').append(n)
                    .append(")[same=").append(n == cv.getAsNumber()).append(']');
        } else if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.BOOLEAN) {
            sb.append(cv.getAsBoolean());
        } else if (type == net.fabricmc.loader.api.metadata.CustomValue.CvType.NULL) {
            sb.append("NULL");
        }
        // Also check one wrong conversion's exact ClassCastException message.
        try {
            if (cv.getType() == net.fabricmc.loader.api.metadata.CustomValue.CvType.STRING) {
                cv.getAsBoolean();
            } else {
                cv.getAsString();
            }
            sb.append("|cast=NONE");
        } catch (ClassCastException e) {
            sb.append("|cast=").append(e.getMessage());
        }
        return sb.toString();
    }

    static void line(StringBuilder out, String name, String key, String value) {
        out.append(name).append(' ').append(key).append(" = ").append(value).append('\n');
    }

    /** Masks the identity hash in `Object.toString`: any value is the JVM's own answer. */
    static String normalize(String text) {
        return text.replaceAll("@[0-9a-f]+$", "@HASH");
    }
}
