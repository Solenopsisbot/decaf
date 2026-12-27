package decaf.rt.sandbox;

/** Packages whose in-memory operations may run on the JDK, after Policy's capability gates. */
final class Audited {
    /** The tables a cold JVM must not build: javac turns each into a hash switch. */
    private static boolean memoryIo(String name) {
        return switch (name) {
            case "InputStream", "OutputStream", "Reader", "Writer", "ByteArrayInputStream",
                    "ByteArrayOutputStream", "StringReader", "StringWriter", "BufferedReader",
                    "BufferedWriter", "BufferedInputStream", "BufferedOutputStream",
                    "PushbackInputStream",
                    "InputStreamReader", "OutputStreamWriter", "DataInputStream", "DataOutputStream",
                    "PrintStream", "PrintWriter", "Closeable", "FilterInputStream", "FilterOutputStream",
                    "FilterReader", "FilterWriter", "DataInput", "DataOutput" -> true;
            default -> false;
        };
    }

    private static boolean heapBuffer(String name) {
        return switch (name) {
            case "Buffer", "ByteBuffer", "CharBuffer", "ShortBuffer", "IntBuffer", "LongBuffer",
                    "FloatBuffer", "DoubleBuffer", "ByteOrder" -> true;
            default -> false;
        };
    }

    private Audited() {}

    private static final ClassValue<Boolean> THROWABLE = new ClassValue<>() {
        @Override protected Boolean computeValue(Class<?> type) { return Throwable.class.isAssignableFrom(type); }
    };

    static boolean throwable(String owner) {
        if (!(owner.endsWith("Exception") || owner.endsWith("Error") || owner.endsWith("Throwable"))) return false;
        try {
            return THROWABLE.get(Class.forName(owner.replace('/', '.'), false, ClassLoader.getPlatformClassLoader()));
        } catch (ClassNotFoundException e) {
            return false;
        }
    }

    static boolean passes(String owner, String name, String desc) {
        if (owner.startsWith("java/io/")) {
            return memoryIo(owner.substring(8));
        }
        if (owner.startsWith("java/nio/")) {
            // Heap buffers only. Direct buffers and mapping APIs are outside this family.
            return heapBuffer(owner.substring(9)) && !name.equals("allocateDirect");
        }
        return purePackage(owner);
    }

    static boolean purePackage(String owner) {
        return owner.startsWith("java/util/") || owner.startsWith("java/lang/")
                || owner.startsWith("java/math/") || owner.startsWith("java/text/")
                || owner.startsWith("java/time/");
    }
}
