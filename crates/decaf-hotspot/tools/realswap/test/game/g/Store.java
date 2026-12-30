package g;

/** Not a world class, but play changes one of its fields. */
public class Store {
    public int count;
    public final int limit;

    public Store(int limit) {
        this.limit = limit;
    }

    public void grow() {
        count++;
    }
}
