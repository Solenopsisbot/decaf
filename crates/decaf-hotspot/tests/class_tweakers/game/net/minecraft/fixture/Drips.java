package net.minecraft.fixture;

public class Drips {
    public int level() { return 3; }

    private static class Hanging extends Drips {
        Hanging(int level) {}
        int hidden() { return 5; }
    }

    private static final class Fixed extends Drips {
        Fixed(int level) {}
    }
}
