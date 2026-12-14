package game;

public class Entity {
    public int ticks;

    public Entity() {}

    public void tick() { ticks++; }

    public int age() { return 0; }
}
