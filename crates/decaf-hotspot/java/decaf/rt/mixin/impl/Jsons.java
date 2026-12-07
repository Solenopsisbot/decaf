package decaf.rt.mixin.impl;

import java.util.Collection;

/** The few JSON helpers the weavers' one-line summaries share (no Mixin types). */
final class Jsons {
    private Jsons() {}

    static String list(Collection<String> values) {
        var out = new StringBuilder("[");
        for (String value : values) {
            if (out.length() > 1) out.append(',');
            out.append('"').append(json(value)).append('"');
        }
        return out.append(']').toString();
    }

    static String json(String text) {
        var out = new StringBuilder();
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < 0x20) out.append(String.format("\\u%04x", (int) c));
            else out.append(c);
        }
        return out.toString();
    }
}
