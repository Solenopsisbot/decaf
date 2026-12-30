package g;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Fields its constructor sets for good. What they refer to is another matter. */
public class Shelf {
    /** Nothing puts a key in after the constructor, but its lists grow. */
    private final Map<String, List<String>> rows = new HashMap<>();
    /** The type says nothing. */
    private final Object label;
    /** Only read, element by element. */
    private final String[] names = {"a", "b"};
    /** Made and only read here. */
    private final Map<String, Integer> sizes = new HashMap<>();
    private final Map<String, List<String>> given;

    public Shelf(Object label, Map<String, List<String>> given) {
        this.label = label;
        this.given = given;
        rows.put("a", new ArrayList<>());
        sizes.put("a", 1);
    }

    public void add(String s) {
        rows.get("a").add(s);
    }

    public int count() {
        return rows.size();
    }

    public Object label() {
        return label;
    }

    public String name(int i) {
        return names[i];
    }

    public int size(String s) {
        return sizes.get(s);
    }

    public List<String> given(String s) {
        return given.get(s);
    }
}
