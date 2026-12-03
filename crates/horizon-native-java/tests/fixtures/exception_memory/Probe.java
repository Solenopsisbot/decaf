package demo;

public final class Probe {
    private static NumberFormatException saved;
    private static int errors;

    private static void parse() {
        try {
            Integer.parseInt("bad-config");
        } catch (NumberFormatException error) {
            if (saved == null) saved = error;
            errors++;
        }
    }

    public static String run() {
        for (int i = 0; i < 10000; i++) parse();
        return errors + "/" + saved.getMessage();
    }

    public static String observe() {
        try {
            throw new IllegalStateException("outer", saved);
        } catch (IllegalStateException error) {
            return error + "/" + (error.getCause() == saved) + "/" + saved
                + "/" + (saved.getCause() == null) + "/" + error.getStackTrace()[0].getMethodName();
        }
    }

    public static void main(String[] args) {
        System.out.println(run());
        System.out.println(observe());
    }
}
