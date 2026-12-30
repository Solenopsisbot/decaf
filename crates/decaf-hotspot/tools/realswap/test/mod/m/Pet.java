package m;

import g.Living;

/** A mod's own world class. Its field instructions name this class as the owner of inherited fields. */
public class Pet extends Living {
    public int fur;
    private final String owner;

    public Pet(int id, String owner) {
        super(id);
        this.owner = owner;
        this.fur = 3;
    }

    @Override public void tick() {
        super.tick();
        fur++;
    }

    public int agePlusFur() {
        return age + fur;
    }

    public int guard() {
        return guarded;
    }

    public String owner() {
        return owner;
    }

    public class Inner {
        final int seen;

        public Inner() {
            seen = age;
        }

        public int seen() {
            return seen;
        }
    }
}
