package g;

/** A world class below the root. */
public class Living extends Thing {
    public int health = 20;

    public Living(int id) {
        super(id);
    }

    @Override public void tick() {
        super.tick();
        health--;
    }
}
