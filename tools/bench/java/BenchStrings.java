package bench;

/** Config/JSON-ish string construction, formatting, and parsing. */
public final class BenchStrings {
    public static volatile long SINK;

    public void onInitialize() {
        long total = 0;
        StringBuilder document = new StringBuilder(256);
        for (int i = 0; i < 10_000; i++) {
            document.setLength(0);
            document.append("mod.").append(i & 63).append('=').append(i).append('/').append((i * 0.125) + 0.5);
            String formatted = document.toString();
            document.setLength(0);
            document.append('{').append("\"key\":\"").append(formatted).append("\",\"n\":");
            document.append(i * 17).append('}');
            String payload = document.toString();
            int split = payload.indexOf(":");
            int equals = formatted.indexOf('=');
            int slash = formatted.indexOf('/');
            total += Integer.parseInt(payload.substring(split + 2 + equals + 1, split + 2 + slash));
            total += payload.length();
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchStrings().onInitialize();
    }
}
