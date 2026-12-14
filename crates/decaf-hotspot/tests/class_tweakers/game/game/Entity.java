package game;

public class Entity {
    protected int score = 31;
    public int ticks;

    public Entity() {}
    private Entity(int score) { this.score = score; }

    protected void tick() { ticks++; }

    public final int age() { return 0; }
}
