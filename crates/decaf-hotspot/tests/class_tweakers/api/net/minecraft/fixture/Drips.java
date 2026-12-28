package net.minecraft.fixture;

public class Drips {
    public int level() { return 3; }

    public static class Hanging extends Drips {
        public Hanging(int level) {}
        public int hidden() { return 5; }
    }

    public static class Fixed extends Drips {
        public Fixed(int level) {}
    }
}
