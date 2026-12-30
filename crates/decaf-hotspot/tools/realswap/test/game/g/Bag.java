package g;

import java.util.List;

/** A record with a container somebody changes. */
public record Bag(int size, List<String> items) {
    public void put(String s) {
        items.add(s);
    }
}
