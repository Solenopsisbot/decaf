package g;

/** Nothing changes it after its constructor: never checked. */
public class Stone {
    public final int hardness;
    public int looks;

    public Stone(int hardness) {
        this.hardness = hardness;
        this.looks = 7;
    }
}
