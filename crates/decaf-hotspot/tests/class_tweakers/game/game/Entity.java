package game;

public class Entity {
    public int ticks;

    public Entity() {}

    protected void tick() { ticks++; }

    public final int age() { return 0; }
}
