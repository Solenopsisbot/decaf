package decaf.rt.sandbox;

import java.util.Set;

/** JDK operations that can use the JVM directly. Model sources and exceptions are listed in sandbox.md. */
final class Audited {
    private Audited() {}

    private static final Set<String> VALUE_TYPES = Set.of(
            "java/lang/String", "java/lang/StringBuilder", "java/lang/StringBuffer",
            "java/lang/Boolean", "java/lang/Byte", "java/lang/Character", "java/lang/Short",
            "java/lang/Integer", "java/lang/Long", "java/lang/Float", "java/lang/Double",
            "java/lang/Enum", "java/lang/Record", "java/lang/Number",
            "java/math/BigInteger", "java/math/BigDecimal",
            "java/util/Objects", "java/util/Optional", "java/util/OptionalInt", "java/util/OptionalLong",
            "java/util/OptionalDouble", "java/util/Map$Entry", "java/util/AbstractMap$SimpleEntry",
            "java/util/AbstractMap$SimpleImmutableEntry", "java/util/StringJoiner",
            "java/util/regex/Pattern", "java/util/regex/Matcher",
            "java/util/Base64", "java/util/Base64$Encoder", "java/util/Base64$Decoder",
            "java/time/Duration", "java/time/Period",
            "java/lang/invoke/MethodType");

    private static final Set<String> COLLECTIONS = Set.of(
            "Iterable", "Collection", "List", "Set", "Map", "SortedSet", "SortedMap", "NavigableSet",
            "NavigableMap", "SequencedCollection", "SequencedSet", "SequencedMap", "Queue", "Deque",
            "Iterator", "ListIterator", "Enumeration", "Spliterator", "AbstractCollection",
            "AbstractList", "AbstractSequentialList", "AbstractSet", "AbstractMap", "AbstractQueue",
            "ArrayList", "LinkedList", "HashMap", "LinkedHashMap", "TreeMap", "EnumMap", "IdentityHashMap",
            "HashSet", "LinkedHashSet", "TreeSet", "EnumSet", "ArrayDeque", "PriorityQueue",
            "Vector", "Stack", "Hashtable", "Collections", "Arrays");

    private static final Set<String> STREAM = Set.of(
            "filter", "map", "mapToInt", "mapToLong", "mapToDouble", "mapToObj", "flatMap", "flatMapToInt",
            "flatMapToLong", "flatMapToDouble", "distinct", "sorted", "peek", "limit", "skip",
            "takeWhile", "dropWhile", "iterator", "spliterator", "close", "onClose", "sequential", "isParallel",
            "forEach", "forEachOrdered", "toArray", "reduce", "collect", "toList", "min", "max",
            "count", "sum", "average", "summaryStatistics", "anyMatch", "allMatch", "noneMatch",
            "findFirst", "findAny", "of", "ofNullable", "empty", "builder", "concat", "iterate",
            "generate", "range", "rangeClosed", "boxed", "asLongStream", "asDoubleStream", "build",
            "accept", "add");

    private static final Set<String> MEMORY_IO = Set.of(
            "InputStream", "OutputStream", "Reader", "Writer", "ByteArrayInputStream",
            "ByteArrayOutputStream", "StringReader", "StringWriter", "BufferedReader", "BufferedWriter",
            "BufferedInputStream", "BufferedOutputStream", "InputStreamReader", "OutputStreamWriter",
            "DataInputStream", "DataOutputStream", "PrintStream", "PrintWriter", "Closeable",
            "FilterInputStream", "FilterOutputStream", "FilterReader", "FilterWriter");

    static boolean passes(String owner, String name, String desc) {
        if (VALUE_TYPES.contains(owner)) {
            // Serialization decorators return streams that can outlive the modeled carrier.
            return !(owner.startsWith("java/util/Base64$") && name.equals("wrap"));
        }
        if (owner.startsWith("java/util/") && COLLECTIONS.contains(owner.substring(10))) {
            return !name.startsWith("parallel") && !name.equals("shuffle");
        }
        if (owner.startsWith("java/util/stream/")) {
            return switch (owner.substring(17)) {
                case "Stream", "IntStream", "LongStream", "DoubleStream", "BaseStream", "Stream$Builder",
                        "IntStream$Builder", "LongStream$Builder", "DoubleStream$Builder" -> STREAM.contains(name);
                case "Collectors" -> Set.of("toList", "toSet", "toMap", "joining", "groupingBy",
                        "partitioningBy", "mapping", "counting", "summingInt", "summingLong",
                        "toCollection", "collectingAndThen").contains(name);
                default -> false;
            };
        }
        if (owner.startsWith("java/io/") && MEMORY_IO.contains(owner.substring(8))) return true;
        if (owner.startsWith("java/util/function/")) return true;
        return switch (owner) {
            case "java/lang/Runnable" -> name.equals("run");
            case "java/util/concurrent/Callable" -> name.equals("call");
            case "java/lang/Comparable" -> name.equals("compareTo");
            case "java/util/Comparator" -> !name.equals("reversed") || desc.equals("()Ljava/util/Comparator;");
            case "java/lang/Throwable", "java/lang/Exception", "java/lang/RuntimeException",
                    "java/lang/Error", "java/lang/AssertionError", "java/io/IOException",
                    "java/lang/IllegalArgumentException", "java/lang/IllegalStateException",
                    "java/lang/UnsupportedOperationException", "java/lang/NullPointerException",
                    "java/lang/ReflectiveOperationException", "java/lang/ClassNotFoundException",
                    "java/lang/NoSuchMethodException", "java/lang/ClassCastException",
                    "java/util/NoSuchElementException", "java/lang/InterruptedException",
                    "java/util/concurrent/ExecutionException", "java/util/concurrent/CompletionException" ->
                    Set.of("<init>", "getMessage", "getLocalizedMessage", "getCause", "initCause",
                            "toString", "addSuppressed", "getSuppressed", "getStackTrace", "setStackTrace").contains(name);
            case "java/lang/StackTraceElement" -> Set.of("getLineNumber", "getClassName", "getFileName",
                    "getMethodName", "isNativeMethod", "toString", "equals", "hashCode").contains(name);
            case "java/lang/AutoCloseable" -> name.equals("close");
            case "java/util/concurrent/BlockingQueue", "java/util/concurrent/BlockingDeque" ->
                    Set.of("size", "isEmpty", "iterator", "peek", "poll").contains(name) && desc.startsWith("()");
            case "java/util/concurrent/Future", "java/util/concurrent/ScheduledFuture",
                    "java/util/concurrent/Delayed" -> Set.of("get", "isDone", "isCancelled", "cancel",
                    "resultNow", "exceptionNow", "state", "getDelay", "compareTo").contains(name);
            case "java/util/concurrent/atomic/AtomicBoolean", "java/util/concurrent/atomic/AtomicInteger",
                 "java/util/concurrent/atomic/AtomicLong", "java/util/concurrent/atomic/AtomicReference" ->
                    Set.of("<init>", "get", "set", "getAndSet", "compareAndSet", "getAndAdd", "addAndGet",
                            "getAndIncrement", "incrementAndGet", "getAndDecrement", "decrementAndGet",
                            "intValue", "longValue", "toString").contains(name);
            case "java/util/concurrent/ConcurrentHashMap", "java/util/concurrent/ConcurrentHashMap$KeySetView",
                    "java/util/concurrent/ConcurrentLinkedQueue", "java/util/concurrent/LinkedBlockingQueue",
                    "java/util/concurrent/LinkedBlockingDeque", "java/util/concurrent/CopyOnWriteArrayList" ->
                    Set.of("<init>", "size", "isEmpty", "clear", "put", "putAll", "putIfAbsent",
                            "remove", "get", "getOrDefault", "contains", "containsKey", "containsValue",
                            "keySet", "newKeySet", "entrySet", "values", "add", "addAll", "offer", "poll",
                            "peek", "iterator", "toArray", "stream", "replace", "compute", "computeIfAbsent",
                            "computeIfPresent", "merge", "forEach").contains(name) && !desc.startsWith("(J");
            case "java/util/Properties" -> Set.of("<init>", "getProperty", "setProperty", "stringPropertyNames",
                    "propertyNames", "entrySet", "keySet", "values", "get", "put", "putAll", "size",
                    "remove", "clear", "containsKey", "isEmpty").contains(name);
            case "java/text/NumberFormat" -> name.equals("format") &&
                    (desc.equals("(J)Ljava/lang/String;") || desc.equals("(I)Ljava/lang/String;"));
            case "java/util/UUID" -> Set.of("<init>", "fromString", "nameUUIDFromBytes", "toString",
                    "getMostSignificantBits", "getLeastSignificantBits", "equals", "hashCode", "compareTo",
                    "version", "variant").contains(name);
            case "java/util/Locale" -> Set.of("<init>", "of", "forLanguageTag", "getLanguage", "getCountry",
                    "getVariant", "toLanguageTag", "toString", "equals", "hashCode").contains(name);
            case "java/nio/charset/Charset" -> Set.of("name", "aliases", "equals", "hashCode",
                    "toString", "compareTo", "canEncode").contains(name);
            case "java/nio/ByteBuffer", "java/nio/Buffer" -> Set.of("allocate", "wrap", "get", "put",
                    "getInt", "putInt", "getLong", "putLong", "getShort", "putShort", "array", "arrayOffset",
                    "hasArray", "remaining", "hasRemaining", "limit", "capacity", "position", "flip",
                    "clear", "rewind", "order", "slice", "duplicate", "asReadOnlyBuffer").contains(name);
            case "java/util/ServiceLoader" -> Set.of("load", "iterator", "stream", "findFirst").contains(name);
            case "java/lang/reflect/Proxy" -> Set.of("newProxyInstance", "isProxyClass").contains(name);
            case "java/lang/reflect/Array" -> Set.of("newInstance", "get", "set", "getLength").contains(name);
            case "java/lang/invoke/MethodHandle" -> Set.of("invoke", "invokeExact", "invokeWithArguments",
                    "asType", "type", "bindTo", "asCollector", "asSpreader", "asFixedArity", "asVarargsCollector").contains(name);
            case "java/awt/image/BufferedImage" -> name.equals("<init>") && desc.equals("(III)V");
            default -> false;
        };
    }
}
