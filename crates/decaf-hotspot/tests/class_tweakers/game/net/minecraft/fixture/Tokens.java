package net.minecraft.fixture;

public class Tokens {
    private static final Key FIRST = new Key();
    private static class Key {}
    private static class Held { private int uses; }
    private static void take(Key key) {}
}
