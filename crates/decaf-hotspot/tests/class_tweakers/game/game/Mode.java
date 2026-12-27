package game;

public enum Mode {
    A {}, B { public static final int C = 12; };

    public static int values(int n) { return n; }
}
