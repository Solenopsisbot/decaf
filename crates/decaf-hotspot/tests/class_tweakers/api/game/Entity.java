package game;

public class Entity {
    public int score = 31;
    public int ticks;

    public Entity() {}
    public Entity(int score) { this.score = score; }

    public void tick() { ticks++; }

    public int age() { return 0; }
}
