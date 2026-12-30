package decaf.rt;

import static java.lang.constant.ConstantDescs.*;

import decaf.rt.sandbox.ClassInputs;
import decaf.rt.placeholder.PoiMapWrites;
import decaf.rt.sandbox.InitializerCaller;
import decaf.rt.sandbox.Tweaks;
import decaf.rt.sandbox.TweakSites;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.ModThreads;
import decaf.rt.sandbox.Rewrite;
import decaf.rt.sandbox.RewriteCache;

import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassElement;
import java.lang.classfile.ClassFileVersion;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.attribute.StackMapFrameInfo;
import java.lang.classfile.constantpool.FieldRefEntry;
import java.lang.classfile.constantpool.MemberRefEntry;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.ServiceLoader;

/**
 * Loads one mod set's classes (the jar and its nested jars, extracted by Rust) on the real
 * JDK, with load-time rewrites for sandboxed calls, shim fields and lambda identity:
 *
 * <ul>
 *   <li>{@code getstatic/putstatic/getfield/putfield} on a shim class become
 *       {@code invokestatic} of the shim's accessor ({@code $g$name} and friends), so the
 *       host answers every field the game owns. Both instructions are three bytes, so no
 *       offset moves.</li>
 *   <li>{@code invokedynamic} through {@code LambdaMetafactory} gets {@link Lambdas} as its
 *       bootstrap, with the source method and site appended, so the lambda's key matches
 *       Decaf's.</li>
 * </ul>
 *
 * Everything else is HotSpot's own: verification, linking, the JDK, invokedynamic string
 * concatenation, records, switch-on-strings.
 */
public class ModClassLoader extends net.fabricmc.loader.impl.mrj.AbstractSecureClassLoader {
    /**
     * The mods' jars. A field, not the superclass: Knot is neither a {@code URLClassLoader} nor
     * {@code Closeable}, and any type test a mod makes asks the JVM.
     */
    private final Jars urlLoader;
    /** The jar files {@link #getResourceAsStream} opened, as {@code URLClassLoader} keeps them. */
    private final Map<java.io.Closeable, Boolean> opened = new java.util.WeakHashMap<>();

    private static final class Jars extends URLClassLoader {
        Jars(URL[] urls) {
            super(urls, null);
        }

        @Override protected void addURL(URL url) {
            super.addURL(url);
        }
    }

    // No reference back to the loader or the overlay. A prepared launch closes its
    // bridge before returning, while this loader and its initialized classes can live on.
    public final decaf.rt.sandbox.SystemProperties.PropertyHistory propertyHistory =
            new decaf.rt.sandbox.SystemProperties.PropertyHistory();

    /** Shim classes: internal name to {interface?}. */
    private final Map<String, Boolean> shims;
    /** Shim enum constants: {@code owner.name}; real fields, never rewritten. */
    private final Set<String> enumConstants = new HashSet<>();
    private final ShimFields fullFields;
    protected static final String FABRIC_26_3 =
            "c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd";
    private final boolean ruleSurface;
    // Keep the launch's immutable owner index with its loader. A later plan can reuse a
    // binary name or even the same jar path under different surviving roots.
    private final Map<String, Set<String>> jarOwners = ModThreads.jarOwnerSnapshot();

    public final Set<String> ownersOfJar(String normalizedPath) {
        return jarOwners.getOrDefault(normalizedPath, Set.of());
    }

    private final ClassInputs inputs = new ClassInputs(this::getResource, this::openResource);
    private final Rewrite sandbox = new Rewrite(inputs);
    /**
     * Realpack-r22: sites the pack's class tweakers make run on Fabric but that would throw on
     * the vanilla-flagged shim surface (docs/hotspot/fabric.md, "Class tweakers").
     */
    private final TweakSites tweaks;
    private final RewriteCache rewriteCache;
    /** Classes whose defined bytes are not their jar's: Mixin changed them. */
    private final Set<String> wovenClasses = java.util.concurrent.ConcurrentHashMap.newKeySet();
    /** Same resource snapshot for a subclass rewrite decision and its cache key. */
    protected final boolean cacheResourceVisible;
    private final ClassFile plainClassFile = ClassFile.of();
    private final java.util.concurrent.ConcurrentHashMap<ClassDesc, ClassHierarchyResolver.ClassHierarchyInfo> hierarchyCache =
            new java.util.concurrent.ConcurrentHashMap<>();
    private final ClassHierarchyResolver hierarchyBase = ClassHierarchyResolver
            .ofResourceParsing(this::openHierarchyResource)
            .orElse(ClassHierarchyResolver.defaultResolver())
            .orElse(desc -> ClassHierarchyResolver.ClassHierarchyInfo.ofClass(CD_Object));
    private final ClassFile rewriteClassFile = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(type -> {
        if (type.isClassOrInterface()) {
            String descriptor = type.descriptorString();
            String owner = descriptor.substring(1, descriptor.length() - 1);
            inputs.depend(owner);
            // Do not let defaultResolver rediscover a side-exclusive shim through the parent.
            if (absentOnSide(owner)) return ClassHierarchyResolver.ClassHierarchyInfo.ofClass(CD_Object);
        }
        ClassHierarchyResolver.ClassHierarchyInfo info = hierarchyCache.get(type);
        if (info == null) {
            info = hierarchyBase.getClassInfo(type);
            if (info != null) hierarchyCache.putIfAbsent(type, info);
        }
        return info;
    }));
    private final ClassLoader serviceResources = new ClassLoader(null) {
        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return ModClassLoader.this.loadClass(name, resolve);
        }

        @Override
        public Enumeration<URL> getResources(String name) throws IOException {
            return ModClassLoader.this.findResources(name);
        }
    };
    /** Scale-2: package to jars, so a lookup asks only the jars that can answer (null: off). */
    private final JarIndex index;
    /**
     * realpack-r16 ({@link decaf.rt.sandbox.AsyncFiles}): for each class it watches that this
     * loader defined from a jar resource, the SHA-256 of the resource's bytes, or
     * {@link #WOVEN} and the SHA-256 of the woven bytes when Mixin changed them.
     */
    private final java.util.concurrent.ConcurrentHashMap<String, String> sourceDigests =
            new java.util.concurrent.ConcurrentHashMap<>();
    private static final String WOVEN = "woven ";

    // Separate from the AsyncFiles watch list. A generated or Mixin-altered
    // class can never prove the original enum methods inspected by the host.
    private final java.util.concurrent.ConcurrentHashMap<Class<?>, String> enumSources =
            new java.util.concurrent.ConcurrentHashMap<>();

    final IntegerBounds integerBounds = new IntegerBounds();

    final boolean hasEnumSource(Class<?> type, String digest) {
        return digest != null && digest.equals(enumSources.get(type));
    }

    public volatile int cacheHits;
    public volatile int transformed;
    public volatile long transformNanos;
    private static final java.util.concurrent.atomic.AtomicIntegerFieldUpdater<ModClassLoader> CACHE_HITS =
            java.util.concurrent.atomic.AtomicIntegerFieldUpdater.newUpdater(ModClassLoader.class, "cacheHits");
    private static final java.util.concurrent.atomic.AtomicIntegerFieldUpdater<ModClassLoader> TRANSFORMED =
            java.util.concurrent.atomic.AtomicIntegerFieldUpdater.newUpdater(ModClassLoader.class, "transformed");
    private static final java.util.concurrent.atomic.AtomicLongFieldUpdater<ModClassLoader> TRANSFORM_NANOS =
            java.util.concurrent.atomic.AtomicLongFieldUpdater.newUpdater(ModClassLoader.class, "transformNanos");

    void recordCacheHit() {
        CACHE_HITS.incrementAndGet(this);
    }

    void recordTransformed() {
        TRANSFORMED.incrementAndGet(this);
    }

    void recordTransformNanos(long nanos) {
        TRANSFORM_NANOS.addAndGet(this, nanos);
    }

    static {
        registerAsParallelCapable();
    }

    public ModClassLoader(String[] jars, String facts, ClassLoader parent) throws IOException {
        this(jars, facts, parent, "", Tweaks.Table.EMPTY);
    }

    /**
     * @param cacheContext H7: the weave context ({@code decaf.rt.mixin.Weaving#context}), which
     *     names the rewrite cache file alongside the jars and facts; empty without a weave
     */
    protected ModClassLoader(String[] jars, String facts, ClassLoader parent, String cacheContext,
            Tweaks.Table table) throws IOException {
        this(null, jars, facts, parent, cacheContext, table, null);
    }

    /** @param name what {@code getName()} answers, and the JVM's messages say */
    protected ModClassLoader(String name, String[] jars, String facts, ClassLoader parent, String cacheContext,
            Tweaks.Table table, String cacheResource) throws IOException {
        super(name, parent);
        urlLoader = new Jars(urls(jars));
        tweaks = new TweakSites(inputs, owner -> !absentOnSide(owner) && isShim(owner), table);
        // H9 (docs/hotspot/scale.md): the constructor's own time, rewrite-cache jar scans and the
        // facts parse, is the LOADER phase.
        Scale.begin();
        // The body keeps its indentation so this hook stays a small diff for H5a/H6/H7.
        try {
        // Before anything below looks a class up through this loader.
        index = JarIndex.of(urlLoader.getURLs());
        inputs.childFirst(this::childFirst);
        inputs.modClasses(owner -> !isShim(owner) && definesItself(owner));
        // H7 adversarial round 2: a library name this loader defines from a mod jar, or a shim
        // of the game's, is not the parent's library (docs/hotspot/sandbox.md, "Game libraries").
        Rewrite.localClasses(this::definesItself);
        Boundary.initializeLogging();
        Map<Path, RewriteCache.PreScan> preScanned = Map.of();
        if (index != null) {
            var raw = index.takeScanned();
            if (!raw.isEmpty()) {
                var map = new HashMap<Path, RewriteCache.PreScan>(raw.size() * 2);
                raw.forEach((p, s) -> map.put(p, new RewriteCache.PreScan(s.fingerprint(), s.rawClassPath())));
                preScanned = map;
            }
        }
        cacheResourceVisible = cacheResource != null && getResource(cacheResource) != null;
        if (cacheResource != null) cacheContext += "\nresource:" + cacheResource + "=" + cacheResourceVisible;
        rewriteCache = new RewriteCache(inputs, Path.of(facts), urlLoader.getURLs(), getClass(), cacheContext, preScanned);
        // Facts are scanned in place: a cold JVM must not load BufferedReader or the regex engine
        // (String.split compiles a Pattern) on the way to the first mod.
        // H3's full-surface facts file (~23 MiB) starts with `# decaf-shims 1 <digest>` on line 1
        // and serves its class index from the shim jar (`ShimFields.index`), so reading only the
        // first line avoids a 23 MiB Old-Gen byte[] spike and skips parsing 186k unused rows.
        Path factsPath = Path.of(facts);
        String shimDigest = readFullSurfaceDigest(factsPath);
        // Preserve ordinary calls (including the existing counted tweaker
        // plan) on all other surfaces. The header alone never authorizes a
        // call. Rust verifies the full table, Java checks the actual shims.
        ruleSurface = FABRIC_26_3.equals(shimDigest);
        if (shimDigest != null) {
            var shimIndex = ShimFields.index(parent, shimDigest);
            shims = null;
            fullFields = new ShimFields(this, parent, inputs, shimIndex);
            return;
        }
        byte[] raw = Files.readAllBytes(factsPath);
        Map<String, Boolean> parsed = null;
        for (int at = 0; at < raw.length; ) {
            int end = at;
            while (end < raw.length && raw[end] != '\n') end++;
            int stop = end > at && raw[end - 1] == '\r' ? end - 1 : end;
            if (stop > at && raw[at] == '#') {
                String line = new String(raw, at, stop - at, StandardCharsets.UTF_8);
                if (line.startsWith("# decaf-shims 1 ")) {
                    shimDigest = line.substring("# decaf-shims 1 ".length());
                    break;
                }
            }
            if (parsed == null) parsed = new HashMap<>();
            // C <flags> <owner> <super> ... and E <owner> <name>, the two rows the loader reads.
            int kind = raw[at];
            int first = -1;
            int second = -1;
            int third = -1;
            for (int i = at; i < stop; i++) {
                if (raw[i] == ' ') {
                    if (first < 0) first = i;
                    else if (second < 0) second = i;
                    else { third = i; break; }
                }
            }
            if (second >= 0) {
                int ownerEnd = third > 0 ? third : stop;
                if (kind == 'C') {
                    parsed.put(new String(raw, second + 1, ownerEnd - second - 1, StandardCharsets.UTF_8),
                            (Integer.decode(new String(raw, first + 1, second - first - 1,
                                    StandardCharsets.UTF_8)) & ClassFile.ACC_INTERFACE) != 0);
                } else if (kind == 'E') {
                    enumConstants.add(new String(raw, first + 1, second - first - 1,
                            StandardCharsets.UTF_8) + "." + new String(raw, second + 1, ownerEnd - second - 1,
                            StandardCharsets.UTF_8));
                }
            }
            at = end + 1;
        }
        if (shimDigest != null) {
            enumConstants.clear();
            var shimIndex = ShimFields.index(parent, shimDigest);
            shims = null;
            fullFields = new ShimFields(this, parent, inputs, shimIndex);
            return;
        }
        // Realpack-r13: spike mode only on request. Without the header this loader rewrites
        // every static field of a shim class to a `$g$` getter, listed or not, and the spike
        // shim jar has no getter for unlisted fields: a launch over a release shim jar, or
        // over a facts file that is not the one its shim jar was generated from, then stops
        // on NoSuchMethodError far from the cause (fabric_runes, realpack-r11 and r12).
        if (!spikeFactsOptedIn()) {
            throw new IOException(factsPath + " has no '# decaf-shims 1 <digest>' header, so it would load in"
                    + " spike mode (every shim field rewritten to a $g$ getter). Use a pinned shim release's"
                    + " facts.txt, or set " + SPIKE_FACTS_ENV + "=1 (or -D" + SPIKE_FACTS_PROPERTY + "=1) for the spike's"
                    + " own facts and fixtures.");
        }
        fullFields = null;
        shims = parsed == null ? new HashMap<>() : parsed;
        } finally {
            Scale.end(Scale.LOADER);
        }
    }

    /**
     * The opt-in for spike mode (realpack-r13): a facts file without the
     * {@code # decaf-shims 1 <digest>} header loads only when this environment variable is
     * {@code 1}, or, for a caller that embeds the JVM in its own process and cannot change
     * its environment safely (the in-process unit tests), the system property
     * {@link #SPIKE_FACTS_PROPERTY} is. The spike's own facts ({@code facts/fabric.txt},
     * {@code facts/neoforge.txt}, the shim jars {@code scripts/build.sh} generates from them)
     * and the tests' synthetic facts set it; nothing else should.
     */
    static final String SPIKE_FACTS_ENV = "DECAF_SPIKE_FACTS";

    /** The same opt-in as {@link #SPIKE_FACTS_ENV}, as a system property. */
    static final String SPIKE_FACTS_PROPERTY = "decaf.spike.facts";

    private static boolean spikeFactsOptedIn() {
        return "1".equals(System.getenv(SPIKE_FACTS_ENV)) || "1".equals(System.getProperty(SPIKE_FACTS_PROPERTY));
    }

    private static String readFullSurfaceDigest(Path path) throws IOException {
        byte[] head = new byte[256];
        int len = 0;
        try (InputStream in = Files.newInputStream(path)) {
            while (len < head.length) {
                int n = in.read(head, len, head.length - len);
                if (n < 0) break;
                for (int i = len; i < len + n; i++) {
                    if (head[i] == '\n') {
                        int stop = i > 0 && head[i - 1] == '\r' ? i - 1 : i;
                        String first = new String(head, 0, stop, StandardCharsets.UTF_8);
                        return first.startsWith("# decaf-shims 1 ")
                                ? first.substring("# decaf-shims 1 ".length())
                                : null;
                    }
                }
                len += n;
            }
        }
        int stop = len > 0 && head[len - 1] == '\r' ? len - 1 : len;
        String first = new String(head, 0, stop, StandardCharsets.UTF_8);
        return first.startsWith("# decaf-shims 1 ")
                ? first.substring("# decaf-shims 1 ".length())
                : null;
    }

    private FabricSources fabricSources;

    public final void installFabricSources(String[] pairs) throws IOException {
        if (fabricSources != null) throw new IllegalStateException("Fabric sources already installed");
        fabricSources = new FabricSources(pairs);
    }

    /** With the declared game folder and the launch's own files in it ({@link FabricInstall}). */
    public final void installFabricSources(String[] pairs, String[] launch, byte[] install) throws IOException {
        if (fabricSources != null) throw new IllegalStateException("Fabric sources already installed");
        fabricSources = new FabricSources(pairs, launch, install);
    }

    /** The jars every lookup searches, fixed when this loader opened; null if a lookup can open another. */
    final URL[] searchOrder() { return index == null ? null : index.order(); }

    public final FabricSources fabricSources() { return fabricSources; }

    /**
     * Which reference launch's class path Decaf keeps the names of ({@code launch_classpath.rs}):
     * the pinned Fabric surface's server or client, with its jars, or neither.
     */
    public enum ReferenceSide { SERVER, CLIENT, UNKNOWN }

    public ReferenceSide referenceSide() { return ReferenceSide.UNKNOWN; }

    static URL[] urls(String[] jars) throws IOException {
        URL[] out = new URL[jars.length];
        for (int i = 0; i < jars.length; i++) out[i] = Path.of(jars[i]).toUri().toURL();
        return out;
    }

    /**
     * Whether {@link #loadClass} and {@link #getResource} find {@code name} in this loader's
     * own jars before asking the parent. This loader is parent-first, as {@code URLClassLoader}
     * is; a loader that delegates to its own jars first overrides this. The rewrite cache
     * fingerprints a dependency from whichever copy this order selects.
     */
    protected boolean childFirst(String name) {
        return false;
    }

    /** A binary or internal name proven absent on this side, even if the parent has a combined shim. */
    protected boolean absentOnSide(String name) {
        return false;
    }

    /** Public view of {@link #absentOnSide} for sandbox lookup guards (P2-3). */
    public final boolean isAbsentOnSide(String name) {
        return absentOnSide(name);
    }

    protected final boolean hasSurface(String digest) {
        return fullFields != null && fullFields.hasSurface(digest);
    }

    /** Binary names this loader was asked for and no path supplies, in lookup order. */
    private final List<String> missing = new ArrayList<>();

    private static final class ThreadMiss {
        long count;
        String last;
    }

    /** Per-thread count and last internal name recorded by {@link #loadClass} on a miss. */
    private final ThreadLocal<ThreadMiss> threadMiss = ThreadLocal.withInitial(ThreadMiss::new);

    public long threadMissingLoads() {
        return threadMiss.get().count;
    }

    public boolean recordedMissingLoad(long before, String internal) {
        ThreadMiss miss = threadMiss.get();
        return miss.count != before && internal.equals(miss.last);
    }

    private void recordThreadMiss(String binaryName) {
        ThreadMiss miss = threadMiss.get();
        miss.count++;
        miss.last = binaryName.replace('.', '/');
    }

    /**
     * Every lookup this loader fails: a mod class, the JVM resolving a reference or
     * reflective code asking, for a name this loader's URLs or its parent would supply.
     * The JVM turns the failure into a {@code NoClassDefFoundError} that mod code may
     * catch, so the absence would otherwise leave no trace: the class is missing from
     * Decaf's class path, and a dependency the real pack supplies would answer.
     */
    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        // H9: a parent's class, a local one found through the parent-first order, or none.
        int phase = Scale.MISSING;
        Scale.begin();
        try {
            if (absentOnSide(name)) throw new ClassNotFoundException(name);
            Class<?> type = super.loadClass(name, resolve);
            phase = type.getClassLoader() == this ? Scale.LOOKUP : Scale.PARENT;
            return type;
        } catch (ClassNotFoundException e) {
            // P1-2: if a plugin window fails to load a game class or absent Fabric Loader internal
            // class (direct bytecode ldc/reference or dynamic loadClass), count file-inertly inside
            // the window immediately so Decisions.window taints the plugin before Counted.decided.
            if (!absentOnSide(name) && decaf.rt.sandbox.PluginCalls.inWindow()
                    && decaf.rt.sandbox.Boundary.countMissingPluginLoad(name)) {
                recordThreadMiss(name);
                throw e;
            }
            boolean recorded = false;
            synchronized (missing) {
                if (missing.size() < 65_536) {
                    missing.add(name);
                    recorded = true;
                }
            }
            if (recorded) recordThreadMiss(name);
            throw e;
        } finally {
            Scale.end(phase);
        }
    }

    /** {@link #missing}, for the launcher to count one load per entry. */
    public String[] missingLoads() {
        synchronized (missing) {
            return missing.toArray(String[]::new);
        }
    }

    @Override
    protected Class<?> findClass(String name) throws ClassNotFoundException {
        // H2 review: the runtime's packages are its own. A mod class there could pose as a
        // placeholder (decaf.rt.placeholder, implementing decaf.rt.Placeholder) or reach
        // package-private runtime members.
        if (name.startsWith("decaf.rt.")) throw new ClassNotFoundException(name + ": runtime package");
        // H9: findClass's own time is READ; the weave, the rewrite and the define are timed apart.
        Scale.begin();
        try {
            return find(name);
        } finally {
            Scale.end(Scale.READ);
        }
    }

    /**
     * realpack-r16: the SHA-256 of the jar bytes this loader defined {@code binaryName} from,
     * when {@link decaf.rt.sandbox.AsyncFiles} watches it and Mixin left it unchanged; else null
     * (not watched, not defined here, generated, or woven).
     */
    public String sourceDigest(String binaryName) {
        String digest = sourceDigests.get(binaryName);
        return digest == null || digest.startsWith(WOVEN) ? null : digest;
    }

    /** The SHA-256 of what Mixin made of the watched class {@code binaryName}, or null when it changed nothing. */
    public String wovenDigest(String binaryName) {
        String digest = sourceDigests.get(binaryName);
        return digest == null || !digest.startsWith(WOVEN) ? null : digest.substring(WOVEN.length());
    }

    /** Open a jar resource through this loader's own {@link JarIndex} pool, falling back to {@link ClassInputs#open}. */
    public InputStream openResource(URL url) throws IOException {
        JarIndex idx = this.index;
        if (idx != null) {
            InputStream in = idx.open(url);
            if (in != null) return in;
        }
        return ClassInputs.open(url);
    }

    /**
     * Internal hierarchy stream provider for {@link #rewriteClass}: uses {@link #openResource}
     * rather than {@link #getResourceAsStream} so Decaf's own bytecode rewriter does not pin
     * {@code URLJarFile} entries in the JDK's global {@code JarFileFactory} cache. Mods never
     * observe this stream.
     */
    private InputStream openHierarchyResource(ClassDesc desc) {
        if (!desc.isClassOrInterface()) return null;
        String descriptor = desc.descriptorString();
        URL url = getResource(descriptor.substring(1, descriptor.length() - 1) + ".class");
        if (url == null) return null;
        try {
            return openResource(url);
        } catch (IOException e) {
            return null;
        }
    }

    /**
     * The bytes this loader defined {@code name} from, for reading a frame's bytecode index, or
     * null when they are not at hand: Mixin changed the class, or its selection is open.
     */
    public byte[] definedBytes(String name) {
        URL url = findResource(name.replace('.', '/') + ".class");
        if (url == null || wovenClasses.contains(name)) return null;
        try (InputStream in = openResource(url)) {
            byte[] bytes = in.readAllBytes();
            // While a cached rewrite would not be this class's own, neither is one made now.
            if (!inputs.cacheable()) return null;
            String key = RewriteCache.key(url, null);
            var cache = rewriteCache.forClass(key);
            byte[] kept = cache == null ? null : cache.lookup(key, bytes);
            return kept != null ? kept : rewriteClass(bytes);
        } catch (IOException e) {
            return null;
        }
    }

    private Class<?> find(String name) throws ClassNotFoundException {
        String path = name.replace('.', '/') + ".class";
        URL url = findResource(path);
        if (url == null) {
            // H7 (docs/hotspot/mixin.md): a class Mixin generates has no resource.
            byte[] rawGen = generateClass(name);
            if (rawGen == null) throw new ClassNotFoundException(name);
            byte[] generated = timedTransform(rawGen);
            refuseUntweakedDefinition(generated);
            return timedDefine(name, generated, generated != rawGen, null);
        }
        byte[] bytes;
        try (InputStream in = openResource(url)) {
            bytes = in.readAllBytes();
        } catch (IOException e) {
            throw new ClassNotFoundException(name, e);
        }
        long t0 = System.nanoTime();
        // H7: weave first, then H6's rewrite of the woven bytes. A woven class's cache entry
        // is keyed by the woven bytes too: they reflect every config, mixin, plugin answer
        // and the Mixin build, none of which the jar's own fingerprint covers.
        String key = RewriteCache.key(url, null);
        byte[] woven;
        Scale.begin();
        try {
            woven = weave(name, bytes);
        } finally {
            Scale.end(Scale.WEAVE);
        }
        boolean unchanged = woven == bytes;
        // The Sunrise roof callbacks are reviewed on the original class bodies.
        // Like listener proofs, they need a match on both cold and warm loads,
        // and must decline if Mixin supplied different bytes.
        if (decaf.rt.sandbox.AsyncFiles.watched(name) || switch (name) {
            case "net.kikoz.mcwroofs.objects.roofs.RoofBlock",
                 "net.kikoz.mcwroofs.objects.roofs.BaseRoof",
                 "net.kikoz.mcwroofs.objects.roofs.Lower",
                 "net.kikoz.mcwroofs.objects.roofs.Steep",
                 "net.kikoz.mcwroofs.objects.roofs.SteepRoof" -> true;
            default -> false;
        }) {
            sourceDigests.put(name, (unchanged ? "" : WOVEN) + decaf.rt.sandbox.AsyncFiles.digest(woven));
        }
        // Re-review 2 B3: mod bytecode (woven included: a mixin's code lands in its target) that
        // names a class of Decaf's runtime would resolve it parent-first. Refused by name.
        String runtime = decaf.rt.sandbox.DecafNames.runtimeReference(woven);
        if (runtime != null) throw Bridge.refuse(name.replace('.', '/') + " references Decaf's runtime class " + runtime);
        Map<String, String> merged = null;
        if (woven != bytes) {
            // Preserve merged frame ownership for stack fallback, even on rewrite cache hits.
            merged = new HashMap<>();
            for (MethodModel method : plainClassFile.parse(woven).methods()) {
                String mixin = mixinMergedOwner(method);
                if (mixin != null) merged.put(methodKey(method), mixin);
            }
            String internal = name.replace('.', '/');
            wovenClasses.add(name);
            key += "\nmixin " + ClassInputs.digest(woven);
            // H7: H6's hierarchy queries read the woven class, mixin-added supertypes included.
            inputs.woven(internal, woven);
            tweaks.woven(internal);
            sandbox.woven(internal);
            if (fullFields != null) fullFields.woven(internal);
            hierarchyCache.remove(ClassDesc.ofInternalName(internal));
        }
        Scale.begin();
        try {
            bytes = transform(woven, key);
        } finally {
            Scale.end(Scale.REWRITE);
        }
        recordTransformNanos(System.nanoTime() - t0);
        refuseUntweakedDefinition(bytes);
        Class<?> defined = timedDefine(name, bytes, bytes != woven, url);
        rememberCodecName(defined, bytes);
        integerBounds.record(defined, woven, bytes);
        if (unchanged && defined.isEnum()) {
            enumSources.put(defined, decaf.rt.sandbox.AsyncFiles.digest(woven));
        }
        // Stage 1 (M13'): attribution uses the private resource key, independent of CodeSource.
        ModThreads.recordClassOwner(defined, url.toString());
        if (merged != null && !merged.isEmpty()) ModThreads.recordMergedOwners(defined, merged);
        return defined;
    }

    /**
     * Define {@code bytes}, a method of the mod class {@code source} in a class of its own named
     * {@code name}, under the policy of every mod class ({@link #find}), and attributed to
     * {@code source}'s jar.
     */
    protected final Class<?> defineFrom(String source, String name, byte[] bytes) throws ClassNotFoundException {
        URL url = findResource(source.replace('.', '/') + ".class");
        if (url == null) throw new ClassNotFoundException(source);
        String runtime = decaf.rt.sandbox.DecafNames.runtimeReference(bytes);
        if (runtime != null) throw Bridge.refuse(source.replace('.', '/') + " references Decaf's runtime class " + runtime);
        byte[] rewritten = timedTransform(bytes);
        refuseUntweakedDefinition(rewritten);
        Class<?> defined = timedDefine(name, rewritten, rewritten != bytes, null);
        ModThreads.recordClassOwner(defined, url.toString());
        return defined;
    }

    /**
     * Realpack-r22: a mod class Java would refuse to define here (it extends a final game class,
     * say) but Fabric defines, because a class tweaker opens the game class. Refused by name
     * instead of an uncounted IncompatibleClassChangeError.
     */
    private void refuseUntweakedDefinition(byte[] bytes) {
        String why = tweaks.refusedDefinition(bytes);
        if (why != null) throw Bridge.refuse(why);
    }

    /** H9: {@link #transform(byte[])} as the REWRITE phase. */
    private byte[] timedTransform(byte[] bytes) {
        Scale.begin();
        try {
            return transform(bytes);
        } finally {
            Scale.end(Scale.REWRITE);
        }
    }

    /**
     * H9: {@code defineClass} as the DEFINE phase; superclasses it loads are charged to their own
     * phases. HotSpot verifies bytecode at link time rather than at define time, so the real
     * pre-Java-7 verification guard is {@code cf.verify(out)} in {@link #transform}; catching
     * {@code ClassFormatError} / {@code VerifyError} here turns define-time format/verification
     * failures on rewritten bytecode (for example a v51 non-static {@code <clinit>}) into a
     * recorded refusal.
     */
    private Class<?> timedDefine(String name, byte[] bytes, boolean rewritten, URL resource) {
        Scale.begin();
        try {
            // Like KnotClassLoader.defineClassFwd, use SecureClassLoader's domain
            // cache. Only presented URLs can enter a mod's protection domain.
            var source = fabricSources == null ? null : fabricSources.codeSource(resource);
            Class<?> defined = source == null ? defineClass(name, bytes, 0, bytes.length)
                    : defineClass(name, bytes, 0, bytes.length, source);
            if (ModThreads.inPluginHierarchy(defined)) {
                ModThreads.recordConstructorCalls(defined, new ConstructorCalls(bytes));
            }
            return defined;
        } catch (VerifyError | ClassFormatError e) {
            if (rewritten) throw Bridge.refuse(name.replace('.', '/') + ": " + e);
            throw e;
        } finally {
            Scale.end(Scale.DEFINE);
        }
    }

    /**
     * H7: Mixin starts selecting. Until {@link #weaveTargets}, H6 treats every local class as
     * a possible mixin target and the rewrite cache is bypassed.
     */
    protected void weaveSelecting() {
        inputs.selecting();
    }

    /**
     * H7: Mixin has selected. {@code targets} holds the classes the mixins it will apply
     * target (binary names), each with a digest of those mixins. The rewrite cache records
     * them by that value, never as implied by the jar, and H6 fails closed on a call it
     * cannot resolve through one (see Rewrite).
     */
    protected void weaveTargets(java.util.Map<String, String> targets) {
        weaveTargets(targets, null);
    }

    protected void weaveTargets(java.util.Map<String, String> targets, String[] gameFileHooks) {
        var internal = new java.util.HashMap<String, String>();
        targets.forEach((name, mixins) -> internal.put(name.replace('.', '/'), mixins));
        inputs.kept(internal, gameFileHooks);
    }

    /** Called only via JNI, after {@code LaunchAccess.extendEnum} and before any entrypoint. */
    protected void gameExtended(String surface) {
        inputs.extended(surface);
    }

    /**
     * H7: Mixin selected a config a mod added late. {@code targets} replaces the kept
     * targets, and the rewrite cache is bypassed for the rest of the launch: its entries,
     * and those this launch stored, were made for the first selection.
     */
    protected void weaveReselected(java.util.Map<String, String> targets) {
        weaveTargets(targets);
        inputs.bypassCache();
    }

    /**
     * H7: the class Mixin makes of {@code bytes}, or {@code bytes} itself when nothing
     * targets it. This loader applies no mixins; {@code FabricClassLoader} does.
     */
    protected byte[] weave(String name, byte[] bytes) {
        return bytes;
    }

    /** H7: the bytes of a class Mixin generates (no resource supplies it), or null. */
    protected byte[] generateClass(String name) {
        return null;
    }

    /** P2-1: whether the launch's active Mixin weaver left any listed mixins out of the weave. */
    public boolean hasExcludedMixins() {
        return false;
    }

    /**
     * P1-1: called after {@code Mixins.addConfiguration}/{@code addConfigurations} runs in mod
     * code, so any late config marks the launch's selection uncertain immediately.
     */
    public void noteLateMixinConfig() {}

    byte[] transform(byte[] bytes) {
        return transform(bytes, RewriteCache.key(null, bytes));
    }

    /** A class read from {@code resource}, a {@code jar:} URL, as the loader's own lookup does. */
    byte[] transform(byte[] bytes, URL resource) {
        return transform(bytes, RewriteCache.key(resource, bytes));
    }

    private byte[] transform(byte[] bytes, String key) {
        var cache = rewriteCache.forClass(key);
        // H7: while Mixin selects, which classes it weaves is not known (ClassInputs.selecting),
        // and after a late config the cache's entries name another selection.
        if (cache == null || !inputs.cacheable()) return rewriteClass(bytes);
        byte[] cached = cache.lookup(key, bytes);
        if (cached != null) {
            recordCacheHit();
            return cached;
        }
        Set<String> previous = inputs.begin();
        Set<String> dependencies;
        byte[] rewritten;
        try {
            rewritten = rewriteClass(bytes);
        } finally {
            dependencies = inputs.end(previous);
        }
        // Cache even a pass-through decision. Otherwise warm startup must classify
        // all of the ordinary classes again.
        if (tweaks.canStore(dependencies)) cache.store(key, dependencies, bytes, rewritten);
        return rewritten;
    }

    /**
     * Flush and release transient startup/rewrite caches and idle per-jar ZIP handles after mod
     * initialization. Every cleared structure reloads or recomputes transparently on demand if a
     * class or resource loads later.
     */
    public void releaseStartupCaches() {
        rewriteCache.releaseMemory();
        sandbox.clearTransientCaches();
        tweaks.clearTransientCaches();
        inputs.clearTransientCaches();
        if (fullFields != null) fullFields.clearTransientCaches();
        hierarchyCache.clear();
        if (index != null) index.releaseIdleLoaders();
    }

    /**
     * Re-verify every on-disk rewrite cache file consulted during this launch.
     *
     * @return {@code null} when every consulted cache file is intact, or a description of the
     *     first mid-launch mutation so the launcher can poison the session
     */
    public String verifyRewriteCache() {
        return rewriteCache.verify();
    }

    public void close() throws IOException {
        IOException first = null;
        rewriteCache.flush();
        if (index != null) {
            try {
                index.close();
            } catch (IOException e) {
                first = e;
            }
        }
        List<java.io.Closeable> all;
        synchronized (opened) {
            all = new ArrayList<>(opened.keySet());
            opened.clear();
        }
        all.addFirst(urlLoader);
        for (var closing : all) {
            try {
                closing.close();
            } catch (IOException e) {
                if (first == null) first = e;
                else first.addSuppressed(e);
            }
        }
        if (first != null) throw first;
    }

    /**
     * Scale-2: {@code URLClassLoader.findResource} asks every jar in class path order until one
     * has the entry. {@link JarIndex} asks only the jars holding the name's package, and its
     * URL comes from the JDK for the same jar (see there), so the answer is the same.
     */
    @Override
    public URL findResource(String name) {
        JarIndex index = this.index;
        if (index == null) return urlLoader.findResource(name);
        if (JarIndex.checking()) return index.check(name, urlLoader.findResource(name));
        URL url = index.find(name);
        return url == JarIndex.UNKNOWN ? urlLoader.findResource(name) : url;
    }

    /**
     * Route {@code findResources} through {@link JarIndex} too so {@code urlLoader} opens nothing.
     *
     * <p>{@link #getResourceAsStream} opens as {@link URLClassLoader}'s does
     * (default {@code useCaches = true}), matching both Fabric Knot's {@code DynamicURLClassLoader}
     * and NeoForge FML's {@code ModuleClassLoader} ({@code ClassLoader.getResourceAsStream} on
     * {@code jar:file:...!/entry} URLs). Decaf's own internal class reads ({@link ShimFields},
     * {@link ClassInputs}, {@link #openHierarchyResource}) use {@link #openResource}.
     */
    @Override
    public Enumeration<URL> findResources(String name) throws IOException {
        JarIndex idx = this.index;
        if (idx == null || JarIndex.checking()) return urlLoader.findResources(name);
        Enumeration<URL> found = idx.findAll(name);
        return found == null ? urlLoader.findResources(name) : found;
    }

    /** {@code URLClassLoader}'s own: the jar it opens is closed with this loader. */
    @Override
    public InputStream getResourceAsStream(String name) {
        URL url = getResource(name);
        if (url == null) return null;
        try {
            var connection = url.openConnection();
            InputStream in = connection.getInputStream();
            java.io.Closeable closing = connection instanceof java.net.JarURLConnection jar ? jar.getJarFile()
                    : url.getProtocol().equals("file") ? in : null;
            if (closing != null) {
                synchronized (opened) {
                    opened.putIfAbsent(closing, Boolean.TRUE);
                }
            }
            return in;
        } catch (IOException unreadable) {
            return null;
        }
    }

    /** Whether mods see this loader as Fabric's Knot. */
    public boolean knot() {
        return false;
    }

    /** This loader's own package {@code name}, defined as {@code KnotClassDelegate} defines one. */
    public Package plainPackage(String name) {
        Package known = getDefinedPackage(name);
        if (known != null) return known;
        try {
            return definePackage(name, null, null, null, null, null, null, null);
        } catch (IllegalArgumentException raced) {
            return getDefinedPackage(name);
        }
    }

    /** The jars, in class path order. */
    public URL[] getURLs() {
        return urlLoader.getURLs();
    }

    /** Number of JarFile handles currently cached in {@link #index}'s LRU (0 when none/released). */
    int openJarCount() {
        JarIndex idx = this.index;
        return idx == null ? 0 : idx.openJarCount();
    }

    /**
     * Scale-2: the index was built for the URLs the constructor was given. A URL added later
     * would change {@code URLClassPath}'s order, so the index steps aside for good. (Nothing
     * adds one today; this keeps the answer exact if something does.)
     */
    protected void addURL(URL url) {
        if (index != null) {
            try {
                index.close();
            } catch (IOException ignored) {
                // Its single-jar loaders failed to close; lookups already bypass it.
            }
        }
        urlLoader.addURL(url);
    }

    /**
     * Scale-2: {@link JarIndex}'s answers given, answers compared ({@code check} mode),
     * mismatches, jars and packages; null without an index.
     */
    public long[] indexStats() {
        return index == null ? null : index.stats();
    }

    private byte[] rewriteClass(byte[] bytes) {
        ClassModel cm = plainClassFile.parse(bytes);
        sandbox.validate(cm, bytes);
        Set<String> methods = rewrittenMethods(cm);
        if (methods.isEmpty()) return bytes;
        recordTransformed();
        String cls = cm.thisClass().asInternalName();
        // Stack maps are regenerated; the hierarchy comes from this loader's cached resolver
        // (the mod, the shims, the JDK), recording every queried type as a rewrite dependency.
        // Pre-Java-7 classes (e.g. typetools-0.6.3, major version 50) cannot carry invokedynamic
        // (constant pool tags 15/18) unless upgraded to version 51 with StackMapTables on all
        // code-bearing methods.
        boolean bumpVersion = cm.majorVersion() < ClassFile.JAVA_7_VERSION;
        if (bumpVersion) {
            for (MethodModel mm : cm.methods()) {
                var opt = mm.code();
                if (opt.isEmpty()) continue;
                for (CodeElement ce : opt.get()) {
                    if (ce instanceof DiscontinuedInstruction) {
                        throw Bridge.refuse(cls + ": pre-Java-7 classfile contains jsr/ret instruction");
                    }
                }
            }
        }
        ClassFile cf = bumpVersion
                ? rewriteClassFile.withOptions(ClassFile.StackMapsOption.GENERATE_STACK_MAPS)
                : rewriteClassFile;
        var libraries = localLibraryPlans(cm, methods, bytes);
        boolean poiMap = libraries.isEmpty() && !localImplementation(cls) && namesPoiMap(cm);
        Rewrite.Pass sandboxPass = sandbox.forClass(cm);
        byte[] out;
        try {
            out = cf.transformClass(cm, new ClassTransform() {
                @Override
                public void accept(ClassBuilder clb, ClassElement ce) {
                    if (bumpVersion && ce instanceof ClassFileVersion) {
                        clb.withVersion(ClassFile.JAVA_7_VERSION, 0);
                    } else if (ce instanceof MethodModel mm && methods.contains(methodKey(mm))) {
                        String mName = mm.methodName().stringValue();
                        String source = cls + "#" + mName;
                        String merged = mixinMergedOwner(mm);
                        var floats = merged != null || localImplementation(cls) || !libraries.isEmpty()
                                ? Set.<Integer>of() : floatFields(cls, mm);
                        Rewrite.setMethodOriginClass(merged != null ? merged : cls);
                        boolean wrapCallback = pluginCallback(mm);
                        var pair = pairRegistration(cm, mm);
                        int tagMapping = tagMappingSite(cls, mm);
                        var poiPuts = poiMap ? poiPuts(cls, mm) : Set.<Integer>of();
                        boolean callerScan = InitializerCaller.matches(cm, mm, e ->
                                needsCustomRewrite(e) || tweakPlan(cls, e) != null
                                || e instanceof InvokeInstruction i && fullFields != null
                                        && fullFields.routedOwner(i) != null);
                        var replacements = libraries.isEmpty() ? null : libraries.get(methodKey(mm));
                        var compared = ComparedNumbers.sites(mm);
                        int[] offset = {0};
                        clb.transformMethod(mm, (mb, me) -> {
                            if (me instanceof CodeModel code) {
                                if (wrapCallback) {
                                    wrapPluginCallback(mb, code, mName, source, offset, sandboxPass);
                                } else {
                                    var transform = adjacentCalls(cm, code, cls, offset, (cob, coe) -> {
                                        int siteOffset = offset[0];
                                        if (coe instanceof Instruction ins) {
                                            offset[0] = advanceOffset(siteOffset, ins);
                                            if (replacements != null) {
                                                var replacement = replacements.get(siteOffset);
                                                if (replacement != null) {
                                                    replacement.accept(cob);
                                                    return;
                                                }
                                            }
                                        }
                                        if (coe instanceof InvokeInstruction && compared.contains(siteOffset)) {
                                            cob.invokestatic(ClassDesc.of("decaf.rt.sandbox.Boundary"), "comparedRandom",
                                                    MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_double));
                                            return;
                                        }
                                        if (callerScan && siteOffset == 3 && coe instanceof InvokeInstruction) {
                                            InitializerCaller.guard(cob);
                                        }
                                        if (coe instanceof FieldInstruction && poiPuts.contains(siteOffset)) {
                                            cob.invokestatic(TWEAKS, "poiMapReceiver", MethodTypeDesc.of(CD_Map));
                                            return;
                                        }
                                        if (siteOffset == tagMapping && coe instanceof InvokeInstruction call) {
                                            emitCodecMapping(cob, call, null, "tagMapping");
                                            return;
                                        }
                                        if (coe instanceof InvokeInstruction call && !floats.isEmpty()
                                                && floats.contains(siteOffset)) {
                                            emitFloatOptional(cob, call);
                                            return;
                                        }
                                        if (pair != null && siteOffset == pair.mapping
                                                && pair.left >= 0 && pair.right >= 0 && coe instanceof InvokeInstruction call) {
                                            emitCodecMapping(cob, call, pair, "pairListMapping");
                                            return;
                                        }
                                        rewrite(cob, coe, source, siteOffset, sandboxPass);
                                        if (pair != null && coe instanceof FieldInstruction) pair.capture(cob, siteOffset);
                                    });
                                    mb.transformCode(code, localImplementation(cls)
                                            ? implementationGuard(cm, mm, transform) : transform);
                                }
                            } else {
                                mb.with(me);
                            }
                        });
                        Rewrite.setMethodOriginClass(cls);
                    } else if (bumpVersion && ce instanceof MethodModel mm && mm.code().isPresent()) {
                        clb.transformMethod(mm, (mb, me) -> {
                            if (me instanceof CodeModel code) {
                                mb.transformCode(code, CodeBuilder::with);
                            } else {
                                mb.with(me);
                            }
                        });
                    } else {
                        clb.with(ce);
                    }
                }

                @Override
                public void atEnd(ClassBuilder clb) {
                    sandboxPass.finish(clb);
                }
            });
            if (bumpVersion) {
                List<VerifyError> errors = cf.verify(out);
                if (!errors.isEmpty()) {
                    throw Bridge.refuse(cls + ": VerifyError after pre-Java-7 upgrade: "
                            + errors.get(0).getMessage());
                }
            }
            return out;
        } catch (Refused e) {
            throw e;
        } catch (RuntimeException e) {
            throw Bridge.refuse(cls + ": bytecode rewrite failed ("
                    + e.getClass().getSimpleName() + ": " + e.getMessage() + ")");
        } finally {
            Rewrite.clearSuperclass();
        }
    }

    protected static String methodKey(MethodModel method) {
        return method.methodName().stringValue() + method.methodType().stringValue();
    }

    /** Only a Fabric launch installs the matching loader singleton. */
    protected boolean hasFabricLoader() {
        return false;
    }

    private static final String LOADER_IMPL = "net/fabricmc/loader/impl/FabricLoaderImpl";
    private static final String LOADER_API = "net/fabricmc/loader/api/FabricLoader";
    private static final String BLOCK_STATE = "net/minecraft/world/level/block/state/BlockState";
    private static final String UUID_UTIL = "net/minecraft/core/UUIDUtil";
    private static final String COMPOUND_TAG = "net/minecraft/nbt/CompoundTag";
    private static final String CUSTOM_DATA = "net/minecraft/world/item/component/CustomData";
    private static final String CONTAINER_CONTENTS = "net/minecraft/world/item/component/ItemContainerContents";
    private static final String DATA_BUILDER = "net/minecraft/core/component/DataComponentType$Builder";
    /** The pinned Fabric 26.3 loader opts in, on either side. */
    protected boolean versionSurface() {
        return false;
    }

    private static final String DETECTED_VERSION = "net/minecraft/DetectedVersion";
    private static final String DATA_VERSION = "net/minecraft/world/level/storage/DataVersion";
    private static final String WORLD_VERSION = "net/minecraft/WorldVersion";
    private static final String PACK_TYPE = "net/minecraft/server/packs/PackType";
    private static final String PACK_FORMAT = "net/minecraft/server/packs/metadata/pack/PackFormat";
    private static final String PACK_VERSION_DESC = "(L" + PACK_TYPE + ";)L" + PACK_FORMAT + ";";

    /**
     * The SDK establishes the two integer components but not whether the game's PackFormat
     * references are shared. Keep the producer and its sole consumer together only when
     * adjacent, including no intervening label. The original calls go through the normal
     * rewrite on the fallback branch, preserving virtual dispatch and original site offsets.
     */
    private static void packComponent(CodeBuilder code, InvokeInstruction producer,
            InvokeInstruction consumer, CodeTransform next) {
        var original = code.newLabel();
        var miss = code.newLabel();
        var done = code.newLabel();
        var carriers = ClassDesc.of("decaf.rt.Carriers");
        // Keep both owners' load checks in the mod loader before counting the two calls.
        // A throwing mod override or a null receiver must not resolve the consumer early.
        code.dup2().ldc(producer.owner().asSymbol())
                .invokestatic(carriers, "isPackVersionReceiver",
                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object, CD_Class))
                .ifeq(original)
                .dup2().ldc(consumer.owner().asSymbol());
        if (consumer.name().equalsString("minor")) code.iconst_1();
        else code.iconst_0();
        code.invokestatic(carriers, "packFormatComponent",
                        MethodTypeDesc.of(CD_int, CD_Object, CD_Object, CD_Class, CD_boolean))
                .dup().iflt(miss)
                .dup_x2().pop().pop2().goto_(done)
                .labelBinding(miss).pop()
                .labelBinding(original);
        next.accept(code, producer);
        next.accept(code, consumer);
        code.labelBinding(done);
    }

    private static final DirectMethodHandleDesc RULE_LITERAL_SITE = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, ClassDesc.of("decaf.rt.Carriers"), "literalRuleSite",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType));

    // A line number may start at the call rather than its first argument.
    // Metadata between the two is harmless only when no control-flow edge
    // could enter at that position. Keep all labels and exception metadata.
    private static boolean straightLine(CodeModel body) {
        if (!(body instanceof CodeAttribute code) || !code.exceptionHandlers().isEmpty()) return false;
        for (var element : body) {
            if (element instanceof java.lang.classfile.instruction.BranchInstruction
                    || element instanceof TableSwitchInstruction || element instanceof LookupSwitchInstruction
                    || element instanceof DiscontinuedInstruction) return false;
        }
        return true;
    }

    // A counted primitive answer may have the same bits as a constant.
    // Prove adjacency on the original code, breaking at potential joins. A
    // nonliteral call still takes the ordinary counted path. In particular
    // a private method is eligible only at an already widened call site.
    private boolean literalRuleSite(String caller, InvokeInstruction call, int integers, boolean bool) {
        if (!ruleSurface || integers == 0 || call.opcode() != Opcode.INVOKESTATIC || call.isInterface()
                || needsCustomRewrite(call) || sandbox.needsInvoke(call)) return false;
        String owner = call.owner().asInternalName();
        if (bool && owner.equals(Carriers.RULE_BUILDER) && call.name().equalsString("forBoolean")
                && call.type().equalsString(Carriers.FOR_BOOLEAN)) {
            return isShim(owner) && isShim(Carriers.BOOLEAN_BUILDER) && tweakPlan(caller, call) == null;
        }
        if (integers < 3 || !owner.equals(Carriers.RULE + "s") || !call.name().equalsString("registerInteger")
                || !call.type().equalsString(Carriers.REGISTER_INTEGER) || !isShim(owner)) return false;
        var plan = tweakPlan(caller, call);
        return plan != null && plan.kind() == TweakSites.Kind.COUNT
                && plan.key().equals("class tweaker method " + owner + "#registerInteger" + Carriers.REGISTER_INTEGER);
    }

    /**
     * Fabric Loader 0.20.1's API getInstance() reads FabricLoaderImpl.INSTANCE. Without
     * the exact loader surface the host's carrier implements the API but cannot inhabit that
     * final implementation class. Use the API only when the very next element consumes the singleton in an environment
     * query. Likewise the host can store UUIDUtil.CODEC, CompoundTag.CODEC, BlockState.CODEC,
     * ItemContainerContents.CODEC and both CustomData codecs directly on its own component builder, with no
     * intermediate Java object.
     * Even a label between instructions could introduce a different operand.
     */
    private CodeTransform adjacentCalls(ClassModel cm, CodeModel body, String caller, int[] offset, CodeTransform next) {
        // invokestatic with an InterfaceMethodref requires class file version 52.
        boolean loaderQueries = fullFields != null && hasFabricLoader() && cm.majorVersion() >= ClassFile.JAVA_8_VERSION;
        return new CodeTransform() {
            InvokeInstruction pendingRun;
            InvokeInstruction detected;
            FieldInstruction pending;
            // javac can start a fluent call's line after its last argument.
            // Preserve that metadata in the ordinary branch. A jump or a
            // handler anywhere in the method still breaks the proof.
            List<CodeElement> between;
            private void emitField(CodeBuilder code, FieldInstruction field) {
                next.accept(code, field);
                if (between != null) {
                    for (var element : between) next.accept(code, element);
                    between = null;
                }
            }
            InvokeInstruction version;
            int integers;
            boolean bool;
            boolean metadata;
            Boolean linear;

            private boolean uninterrupted() {
                if (!metadata) return true;
                if (linear == null) linear = straightLine(body);
                return linear;
            }

            @Override
            public void accept(CodeBuilder code, CodeElement element) {
                if (version != null && version.name().equalsString("dataVersion")) {
                    var producer = version;
                    version = null;
                    if (element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEVIRTUAL
                            && !call.isInterface() && call.owner().asInternalName().equals(DATA_VERSION)
                            && call.name().equalsString("version") && call.type().equalsString("()I")
                            && !sandbox.needs(call) && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                        // A version supplied by the mod, a null or an unproved host version
                        // retains the two original calls and their normal exception order.
                        var original = code.newLabel();
                        var miss = code.newLabel();
                        var done = code.newLabel();
                        var carriers = ClassDesc.of("decaf.rt.Carriers");
                        code.dup().ldc(producer.owner().asSymbol())
                                .invokestatic(carriers, "isWorldVersionReceiver",
                                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Class))
                                .ifeq(original)
                                .dup().ldc(call.owner().asSymbol())
                                .invokestatic(carriers, "worldDataVersion",
                                        MethodTypeDesc.of(CD_int, CD_Object, CD_Class))
                                .dup().iflt(miss).swap().pop().goto_(done)
                                .labelBinding(miss).pop().labelBinding(original);
                        next.accept(code, producer);
                        next.accept(code, call);
                        code.labelBinding(done);
                        return;
                    }
                    next.accept(code, producer);
                }
                if (version != null) {
                    var producer = version;
                    version = null;
                    if (element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEVIRTUAL
                            && !call.isInterface() && call.owner().asInternalName().equals(PACK_FORMAT)
                            && (call.name().equalsString("major") || call.name().equalsString("minor"))
                            && call.type().equalsString("()I") && !sandbox.needs(call)
                            && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                        packComponent(code, producer, call, next);
                        return;
                    }
                    next.accept(code, producer);
                }
                if (detected != null) {
                    var producer = detected;
                    detected = null;
                    if (element instanceof InvokeInstruction call && sandbox.selectsWorldVersionName(call)
                            && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                        var done = code.newLabel();
                        code.ldc(producer.owner().asSymbol()).ldc(call.owner().asSymbol())
                                .invokestatic(ClassDesc.of("decaf.rt.Carriers"), "detectedVersionName",
                                        MethodTypeDesc.of(CD_String, CD_Class, CD_Class))
                                .dup().ifnonnull(done).pop();
                        next.accept(code, producer);
                        next.accept(code, call);
                        code.labelBinding(done);
                        return;
                    }
                    next.accept(code, producer);
                }
                if (pendingRun != null) {
                    var run = pendingRun;
                    pendingRun = null;
                    // Only a directly adjacent POP is safe. A label could admit another value.
                    if (element instanceof Instruction pop && pop.opcode() == Opcode.POP
                            && sandbox.discardRun(code, run)) {
                        offset[0] += run.sizeInBytes() + pop.sizeInBytes();
                        return;
                    }
                    next.accept(code, run);
                }
                if (pending != null) {
                    if (!pending.owner().asInternalName().equals(LOADER_IMPL)
                            && !pending.owner().asInternalName().equals(DETECTED_VERSION)
                            && (element instanceof java.lang.classfile.instruction.LabelTarget
                                || element instanceof java.lang.classfile.instruction.LineNumber)) {
                        if (linear == null) linear = straightLine(body);
                        if (linear) {
                            if (between == null) between = new ArrayList<>();
                            between.add(element);
                            return;
                        }
                    }
                    var field = pending;
                    pending = null;
                    if (field.owner().asInternalName().equals(DETECTED_VERSION)
                            && element instanceof InvokeInstruction call && sandbox.selectsWorldVersionName(call)
                            && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                        var done = code.newLabel();
                        code.ldc(field.owner().asSymbol()).ldc(call.owner().asSymbol())
                                .invokestatic(ClassDesc.of("decaf.rt.Carriers"), "builtInVersionName",
                                        MethodTypeDesc.of(CD_String, CD_Class, CD_Class))
                                .dup().ifnonnull(done).pop();
                        emitField(code, field);
                        next.accept(code, call);
                        code.labelBinding(done);
                        return;
                    }
                    boolean network = field.name().equalsString("STREAM_CODEC");
                    if ((field.owner().asInternalName().equals(CUSTOM_DATA) || field.owner().asInternalName().equals(UUID_UTIL)
                            || field.owner().asInternalName().equals(COMPOUND_TAG)
                            || field.owner().asInternalName().equals(BLOCK_STATE)
                            || field.owner().asInternalName().equals(CONTAINER_CONTENTS))
                            && element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEVIRTUAL
                            && !call.isInterface() && call.owner().asInternalName().equals(DATA_BUILDER)
                            && call.name().equalsString(network ? "networkSynchronized" : "persistent")
                            && call.type().equalsString("(" + field.type().stringValue() + ")L" + DATA_BUILDER + ";")
                            && tweakPlan(caller, call) == null && !needsCustomRewrite(call)) {
                        // Both paths leave the fluent result. Emit the ordinary path even when
                        // eligible so an override, unpinned surface or null receiver keeps its
                        // own field and method dispatch. It advances the original offsets once.
                        var done = code.newLabel();
                        code.dup().ldc(field.owner().asSymbol()).ldc(network ? 1 : 0)
                                .invokestatic(ClassDesc.of("decaf.rt.Bridge"), "tryComponentCodec",
                                        MethodTypeDesc.of(CD_boolean, CD_Object, CD_Class, CD_boolean))
                                .ifne(done);
                        emitField(code, field);
                        next.accept(code, call);
                        code.labelBinding(done);
                        return;
                    }
                    if (field.owner().asInternalName().equals(LOADER_IMPL)
                            && element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEVIRTUAL
                            && !call.isInterface() && call.owner().asInternalName().equals(LOADER_IMPL)
                            && (call.name().equalsString("isDevelopmentEnvironment") && call.type().equalsString("()Z")
                                || call.name().equalsString("getEnvironmentType")
                                    && call.type().equalsString("()Lnet/fabricmc/api/EnvType;"))
                            && tweakPlan(caller, call) == null) {
                        var api = ClassDesc.ofInternalName(LOADER_API);
                        code.invokestatic(api, "getInstance", MethodTypeDesc.of(api), true)
                                .invokeinterface(api, call.name().stringValue(), call.typeSymbol());
                        // Subsequent lambda keys use the original bytecode offsets.
                        offset[0] += field.sizeInBytes() + call.sizeInBytes();
                        return;
                    }
                    emitField(code, field);
                }
                if (loaderQueries && element instanceof InvokeInstruction call && literalRuleSite(caller, call, integers, bool)
                        && uninterrupted()) {
                    code.invokedynamic(DynamicCallSiteDesc.of(RULE_LITERAL_SITE, call.name().stringValue(), call.typeSymbol()));
                    offset[0] += call.sizeInBytes();
                    integers = 0;
                    bool = false;
                    return;
                }
                if (loaderQueries && element instanceof java.lang.classfile.instruction.ConstantInstruction c
                        && c.constantValue() instanceof Integer n && !needsCustomRewrite(element)) {
                    if (integers == 0) metadata = false;
                    integers++;
                    bool = n == 0 || n == 1;
                } else if (!(element instanceof Instruction)) {
                    metadata = true;
                } else {
                    integers = 0;
                    bool = false;
                }
                if (element instanceof InvokeInstruction i && i.opcode() == Opcode.INVOKESTATIC
                        && i.name().equalsString("runAsync") && !needsCustomRewrite(i)
                        && tweakPlan(caller, i) == null) {
                    pendingRun = i;
                } else if (loaderQueries && element instanceof InvokeInstruction call
                        && call.opcode() == Opcode.INVOKESTATIC && !call.isInterface()
                        && call.owner().asInternalName().equals(DETECTED_VERSION)
                        && call.name().equalsString("tryDetectVersion")
                        && call.type().equalsString("()L" + WORLD_VERSION + ";")
                        && isShim(DETECTED_VERSION) && isShim(WORLD_VERSION) && !sandbox.needs(call)
                        && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                    detected = call;
                } else if (loaderQueries && versionSurface() && element instanceof InvokeInstruction call
                        && call.opcode() == Opcode.INVOKEINTERFACE && call.isInterface()
                        && call.owner().asInternalName().equals(WORLD_VERSION)
                        && call.name().equalsString("dataVersion") && call.type().equalsString("()L" + DATA_VERSION + ";")
                        && isShim(WORLD_VERSION) && isShim(DATA_VERSION) && !sandbox.needs(call)
                        && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                    version = call;
                } else if (loaderQueries && element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEINTERFACE
                        && call.isInterface() && call.name().equalsString("packVersion")
                        && call.owner().asInternalName().equals(WORLD_VERSION)
                        && call.type().equalsString(PACK_VERSION_DESC)
                        && isShim(WORLD_VERSION) && isShim(PACK_TYPE) && isShim(PACK_FORMAT)
                        && !sandbox.needs(call) && !needsCustomRewrite(call) && tweakPlan(caller, call) == null) {
                    version = call;
                } else if (element instanceof FieldInstruction f && f.opcode() == Opcode.GETSTATIC
                        && ((loaderQueries && f.name().equalsString("INSTANCE") && f.owner().asInternalName().equals(LOADER_IMPL)
                                && f.type().equalsString("L" + LOADER_IMPL + ";")
                                && isShim(LOADER_IMPL) && isShim(LOADER_API))
                            || (loaderQueries && versionSurface() && f.name().equalsString("BUILT_IN")
                                && f.owner().asInternalName().equals(DETECTED_VERSION)
                                && f.type().equalsString("L" + WORLD_VERSION + ";")
                                && isShim(DETECTED_VERSION) && isShim(WORLD_VERSION) && !needsCustomRewrite(f))
                            || (f.name().equalsString("CODEC")
                                && (f.owner().asInternalName().equals(UUID_UTIL)
                                    || f.owner().asInternalName().equals(COMPOUND_TAG)
                                    || f.owner().asInternalName().equals(BLOCK_STATE)
                                    || f.owner().asInternalName().equals(CONTAINER_CONTENTS)
                                    || f.owner().asInternalName().equals(CUSTOM_DATA))
                                && f.type().equalsString("Lcom/mojang/serialization/Codec;")
                                && isShim(f.owner().asInternalName()) && isShim(DATA_BUILDER) && !needsCustomRewrite(f))
                            || (f.name().equalsString("STREAM_CODEC") && f.owner().asInternalName().equals(CUSTOM_DATA)
                                && f.type().equalsString("Lnet/minecraft/network/codec/StreamCodec;")
                                && isShim(CUSTOM_DATA) && isShim(DATA_BUILDER) && !needsCustomRewrite(f)))
                        && rewritesField(f) && tweakPlan(caller, f) == null) {
                    pending = f;
                } else {
                    next.accept(code, element);
                }
            }

            @Override
            public void atEnd(CodeBuilder code) {
                if (pendingRun != null) next.accept(code, pendingRun);
                if (detected != null) next.accept(code, detected);
                if (pending != null) emitField(code, pending);
                if (version != null) next.accept(code, version);
            }
        };
    }

    /** Whole-method proofs on the woven class, indexed by original bytecode offset. */
    protected Map<String, Map<Integer, java.util.function.Consumer<CodeBuilder>>> localLibraryPlans(
            ClassModel model, Set<String> rewritten, byte[] bytes) {
        return Map.of();
    }

    /** Record even negative lookups as dependencies before replacing a library operation. */
    protected final boolean unprovided(String owner) {
        inputs.depend(owner);
        return !inputs.keptTarget(owner) && !isShim(owner)
                && findLoadedClass(owner.replace('/', '.')) == null && getResource(owner + ".class") == null;
    }

    /** Subclass hook for loader-specific instructions rewritten in {@link #rewrite}. */
    protected boolean needsCustomRewrite(CodeElement element) {
        return false;
    }

    private static final ClassDesc MOD_THREADS_CD = ClassDesc.of("decaf.rt.sandbox.ModThreads");
    private static final MethodTypeDesc PUSH_PLUGIN_ORIGIN =
            MethodTypeDesc.of(CD_boolean, CD_Class, CD_String);
    private static final MethodTypeDesc POP_PLUGIN_ORIGIN = MethodTypeDesc.of(CD_void, CD_boolean);

    /** Stage 1 (m17): read {@code @MixinMerged(mixin = ...)} internal class name if present. */
    private static String mixinMergedOwner(MethodModel mm) {
        var opt = mm.findAttribute(Attributes.runtimeVisibleAnnotations());
        if (opt.isEmpty()) return null;
        for (var ann : opt.get().annotations()) {
            if (!ann.className().equalsString("Lorg/spongepowered/asm/mixin/transformer/meta/MixinMerged;")) {
                continue;
            }
            for (var evp : ann.elements()) {
                if (evp.name().equalsString("mixin")
                        && evp.value() instanceof AnnotationValue.OfString s) {
                    return s.stringValue().replace('.', '/');
                }
            }
        }
        return null;
    }

    // A plain base can supply the implementation before any plugin subclass is loaded.
    // Only the concrete receiver can tell whether this is a registered plugin.
    private static boolean pluginCallback(MethodModel method) {
        return (method.flags().flagsMask() & (ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC))
                == ClassFile.ACC_PUBLIC && Rewrite.isMixinPluginCallback(
                        method.methodName().stringValue(), method.methodType().stringValue());
    }

    /** Stage 1 (M12', m20): wrap a Mixin plugin callback with pushPluginOrigin(this.getClass(), name) / finally pop. */
    private void wrapPluginCallback(
            java.lang.classfile.MethodBuilder mb, CodeModel code, String callbackName,
            String source, int[] offset, Rewrite.Pass sandboxPass) {
        mb.transformCode(code, new java.lang.classfile.CodeTransform() {
            Label tryStart;
            Label tryEnd;
            Label catchHandler;
            int pushed;

            @Override
            public void atStart(CodeBuilder cob) {
                tryStart = cob.newLabel();
                tryEnd = cob.newLabel();
                catchHandler = cob.newLabel();
                pushed = cob.allocateLocal(java.lang.classfile.TypeKind.INT);
                cob.aload(0)
                   .invokevirtual(CD_Object, "getClass", MethodTypeDesc.of(CD_Class))
                   .ldc(callbackName)
                   .invokestatic(MOD_THREADS_CD, "pushPluginOrigin", PUSH_PLUGIN_ORIGIN)
                   .istore(pushed)
                   .labelBinding(tryStart);
            }

            @Override
            public void accept(CodeBuilder cob, CodeElement coe) {
                int siteOffset = offset[0];
                if (coe instanceof Instruction ins) {
                    offset[0] = advanceOffset(siteOffset, ins);
                }
                if (coe instanceof ReturnInstruction) {
                    cob.iload(pushed).invokestatic(MOD_THREADS_CD, "popPluginOrigin", POP_PLUGIN_ORIGIN);
                    cob.with(coe);
                    return;
                }
                rewrite(cob, coe, source, siteOffset, sandboxPass);
            }

            @Override
            public void atEnd(CodeBuilder cob) {
                cob.labelBinding(tryEnd)
                   .exceptionCatchAll(tryStart, tryEnd, catchHandler)
                   .labelBinding(catchHandler)
                   .iload(pushed).invokestatic(MOD_THREADS_CD, "popPluginOrigin", POP_PLUGIN_ORIGIN)
                   .athrow();
            }
        });
    }

    /**
     * Determine whether a suspended constructor call delegates to this/super or initializes
     * a separate allocation. StackWalker reports BCIs in the final, possibly cached rewrite.
     * Retain those bytes only for plugin hierarchies and classify ambiguous sites on demand.
     */
    public final class ConstructorCalls {
        private record Site(String descriptor, int bci) {}
        private final byte[] bytes;
        private final java.util.concurrent.ConcurrentHashMap<Site, Boolean> delegation =
                new java.util.concurrent.ConcurrentHashMap<>();

        private ConstructorCalls(byte[] bytes) {
            this.bytes = bytes;
        }

        public boolean delegates(StackWalker.StackFrame caller) {
            Site site = new Site(caller.getDescriptor(), caller.getByteCodeIndex());
            try {
                return delegation.computeIfAbsent(site, this::classify);
            } catch (RuntimeException | VerifyError e) {
                throw Bridge.refuse("cannot identify plugin constructor receiver at " + caller + ": " + e);
            }
        }

        private boolean classify(Site site) {
            // Ask the JDK stack-map generator for the verifier types immediately before
            // this invocation. Only a disposable copy gets the branch and its unique
            // two-byte target. No execution path ever reads an uninitialized receiver.
            class Probe implements CodeTransform {
                int offset;
                boolean found;
                Label target;
                int arguments;

                @Override
                public void accept(CodeBuilder code, CodeElement element) {
                    if (element instanceof Instruction ins) {
                        if (offset == site.bci) {
                            found = true;
                            if (ins instanceof InvokeInstruction call
                                    && call.opcode() == Opcode.INVOKESPECIAL
                                    && call.name().equalsString("<init>")) {
                                target = code.newLabel();
                                arguments = call.typeSymbol().parameterCount();
                                code.iconst_0().ifne(target);
                            }
                        }
                        offset = advanceOffset(offset, ins);
                    }
                    code.with(element);
                }

                @Override
                public void atEnd(CodeBuilder code) {
                    if (target != null) code.labelBinding(target).aconst_null().athrow();
                }
            }
            Probe probe = new Probe();
            var cf = rewriteClassFile.withOptions(ClassFile.StackMapsOption.GENERATE_STACK_MAPS);
            java.util.function.Predicate<MethodModel> ctor = method ->
                    method.methodName().equalsString("<init>") && method.methodType().equalsString(site.descriptor);
            byte[] copy = cf.transformClass(cf.parse(bytes), ClassTransform.transformingMethodBodies(ctor, probe));
            if (!probe.found) throw new IllegalStateException("missing constructor BCI");
            if (probe.target == null) return false; // e.g. a reflective construction
            var method = cf.parse(copy).methods().stream().filter(ctor).findFirst().orElseThrow();
            CodeAttribute code = (CodeAttribute) method.code().orElseThrow();
            var frames = code.findAttribute(Attributes.stackMapTable()).orElseThrow().entries();
            var target = frames.getLast();
            if (code.labelToBci(target.target()) != code.codeLength() - 2) {
                throw new IllegalStateException("missing constructor probe frame");
            }
            var stack = target.stack();
            // Long and double arguments occupy one verification_type_info each.
            var receiver = stack.get(stack.size() - probe.arguments - 1);
            if (receiver == StackMapFrameInfo.SimpleVerificationTypeInfo.UNINITIALIZED_THIS) return true;
            if (receiver instanceof StackMapFrameInfo.UninitializedVerificationTypeInfo) return false;
            throw new IllegalStateException("unexpected constructor receiver " + receiver);
        }
    }

    /** A loader-local implementation of a type otherwise present in the shim index. */
    protected boolean localImplementation(String internal) { return false; }

    /** Additional operand checks at the original method entry, outside its handlers. */
    protected CodeTransform implementationGuard(ClassModel owner, MethodModel method, CodeTransform next) {
        return next;
    }

    protected Set<String> rewrittenMethods(ClassModel cm) {
        Set<String> methods = null;
        String caller = cm.thisClass().asInternalName();
        boolean local = localImplementation(caller);
        for (MethodModel mm : cm.methods()) {
            var opt = mm.code();
            if (opt.isEmpty()) continue;
            boolean found = local || pluginCallback(mm);
            if (!found) {
                for (CodeElement e : opt.get()) {
                    if (sandbox.fastNeeds(e)
                            || sandbox.watches(e)
                            || needsCustomRewrite(e)
                            || e instanceof InvokeDynamicInstruction idi && (isLambda(idi) || sandbox.needsInvokeDynamic(idi))
                            || e instanceof InvokeInstruction call
                                && (fullFields != null && fullFields.routedOwner(call) != null || sandbox.needsInvoke(call))
                            || ruleSurface && fullFields != null && hasFabricLoader() && e instanceof InvokeInstruction factory
                                && factory.opcode() == Opcode.INVOKESTATIC && factory.name().equalsString("forBoolean")
                                && factory.owner().asInternalName().equals(Carriers.RULE_BUILDER)
                                && factory.type().equalsString(Carriers.FOR_BOOLEAN)
                            || e instanceof FieldInstruction fi && rewritesField(fi)
                            || writesVec3(e)
                            || tweakPlan(caller, e) != null) {
                        found = true;
                        break;
                    }
                }
            }
            if (found) {
                if (methods == null) methods = new HashSet<>();
                methods.add(methodKey(mm));
            }
        }
        return methods == null ? Set.of() : methods;
    }

    private final java.util.concurrent.ConcurrentHashMap<String, Boolean> definesItself =
            new java.util.concurrent.ConcurrentHashMap<>();

    /**
     * H7 adversarial round 2: whether {@code internalName} is not a class of the parent's
     * libraries: a shim, or a class {@link #loadClass} would define from a mod jar (a bundled
     * copy of a library the parent does not serve first).
     */
    private boolean definesItself(String internalName) {
        return definesItself.computeIfAbsent(internalName, name -> {
            if (isShim(name)) return true;
            String path = name + ".class";
            if (childFirst(name)) return findResource(path) != null;
            return getParent().getResource(path) == null && findResource(path) != null;
        });
    }

    /**
     * Whether internal name {@code name} is a class of the shim surface. Re-review 2 B2: unlike
     * the runtime identity checks ({@code DecafNames.element}), an array name is never a shim. An
     * array class has only the JVM's own members ({@code clone}, {@code length}), never answers
     * the host gives.
     */
    public boolean isShim(String name) {
        return fullFields != null ? fullFields.isShim(name) : shims.containsKey(name);
    }

    /** {@link decaf.rt.mixin.Weaving#lateApplicationCode}, where Mixin runs. */
    public boolean lateApplicationCode() {
        return false;
    }

    /** Whether this loader is known to serve a client's launch. */
    public boolean client() {
        return false;
    }

    /** A Class query learns its target at execution time. Use the calling mod's own index. */
    public final String missingInjection(String iface) {
        return tweaks.missingInjection(iface);
    }

    public <T> ServiceLoader<T> localServices(Class<T> service) {
        return ServiceLoader.load(service, serviceResources);
    }

    boolean rewritesField(FieldInstruction fi) {
        if (fullFields != null) return fullFields.resolve(fi) != null;
        String owner = fi.owner().asInternalName();
        if (fi.opcode() == Opcode.GETFIELD && MutableContainerShim.applies(owner)
                && fi.name().stringValue().equals("items") && fi.typeSymbol().equals(MutableContainerShim.LIST)) {
            return false;
        }
        return shims.containsKey(owner) && !enumConstants.contains(owner + "." + fi.name().stringValue());
    }

    /**
     * Realpack-r22: {@link decaf.rt.sandbox.TweakSites#plan}. A field access the shim routes
     * through its generated accessor ({@link ShimFields#resolve}) is planned the same way: the
     * accessor has the field's own access flags, so it fails where the field would.
     */
    protected final decaf.rt.sandbox.TweakSites.Plan tweakPlan(String caller, CodeElement e) {
        return tweaks.mayPlan(e) ? tweaks.plan(caller, e) : null;
    }

    /**
     * wave-1220 P2: the implementation handle a {@code LambdaMetafactory} site at {@code idi}
     * links to in place of its own, or null to keep its own. Asked only for a site the sandbox
     * pass left alone. {@code FabricClassLoader} links a method reference to an entrypoint
     * container's methods ({@code EntrypointContainer::getEntrypoint}) to the runtime methods it
     * rewrites the same call to.
     */
    protected DirectMethodHandleDesc lambdaImplementation(InvokeDynamicInstruction idi) {
        return null;
    }

    static boolean isLambda(InvokeDynamicInstruction idi) {
        DirectMethodHandleDesc bsm = idi.bootstrapMethod();
        return bsm.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                && (bsm.methodName().equals("metafactory") || bsm.methodName().equals("altMetafactory"));
    }

    /** Next bytecode offset after {@code ins} at {@code pos}, matching Decaf's interpreter. */
    static int advanceOffset(int pos, Instruction ins) {
        if (ins instanceof TableSwitchInstruction ts) {
            int pad = (4 - ((pos + 1) % 4)) % 4;
            return pos + 1 + pad + 12 + 4 * (ts.highValue() - ts.lowValue() + 1);
        }
        if (ins instanceof LookupSwitchInstruction ls) {
            int pad = (4 - ((pos + 1) % 4)) % 4;
            return pos + 1 + pad + 8 + 8 * ls.cases().size();
        }
        return pos + ins.sizeInBytes();
    }

    static final DirectMethodHandleDesc LAMBDAS = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, ClassDesc.ofInternalName("decaf/rt/Lambdas"), "metafactory",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_Object.arrayType()));
    private static final DirectMethodHandleDesc SYMBOLIC_BOOTSTRAP = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, ClassDesc.of("decaf.rt.SymbolicCall"), "bootstrap",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_MethodHandle, CD_String));

    protected void rewrite(CodeBuilder cob, CodeElement coe, String source, int siteOffset,
            Rewrite.Pass sandboxPass) {
        // A refused constructor can make a local slot unreachable. Keep line numbers.
        if (coe instanceof java.lang.classfile.instruction.LocalVariable ||
                coe instanceof java.lang.classfile.instruction.LocalVariableType) return;
        // Realpack-r22: a site a class tweaker makes run on Fabric is counted or refused here,
        // before any other rewrite of it.
        var tweak = tweakPlan(source.substring(0, source.lastIndexOf('#')), coe);
        if (tweak != null && coe instanceof InvokeDynamicInstruction && tweak.kind() == TweakSites.Kind.GUARD_ENUM) {
            rewriteOrdinary(cob, coe, source, siteOffset, sandboxPass, tweak.targets());
        } else if (tweak != null) {
            decaf.rt.sandbox.TweakSites.emit(cob, coe, tweak,
                    () -> rewriteOrdinary(cob, coe, source, siteOffset, sandboxPass, null));
        } else {
            if (writesVec3(coe)) cob.invokestatic(ShimFields.BRIDGE, "vec3Written", MethodTypeDesc.of(CD_void));
            rewriteOrdinary(cob, coe, source, siteOffset, sandboxPass, null);
        }
    }

    private static final String VEC3 = "net/minecraft/world/phys/Vec3";

    /**
     * An instruction that changes a {@code Vec3} on real Fabric and only makes the JVM throw here,
     * so nothing else would tell the bridge ({@code bridge/vec3_values.rs}): a store to one of its
     * {@code final} fields, or a use of the {@code fromVector3d} that Cicada's Mixin adds and the
     * shim has not. A cast to the interface that Mixin adds refuses, and a store a class tweaker
     * allows is counted, before this is asked.
     */
    private static boolean writesVec3(CodeElement element) {
        if (element instanceof FieldInstruction field) {
            return field.opcode() == Opcode.PUTFIELD && field.owner().asInternalName().equals(VEC3);
        }
        if (element instanceof InvokeInstruction call) {
            return call.name().equalsString("fromVector3d") && call.owner().asInternalName().equals(VEC3);
        }
        if (element instanceof InvokeDynamicInstruction site) {
            for (var argument : site.bootstrapArgs()) {
                if (argument instanceof DirectMethodHandleDesc target && target.methodName().equals("fromVector3d")
                        && target.owner().descriptorString().equals("L" + VEC3 + ";")) return true;
            }
        }
        return false;
    }

    private static final String TAG_ENTRY = "net/minecraft/tags/TagEntry";
    private static final String TAG_CODEC = "Lcom/mojang/serialization/Codec;";
    private final Set<Class<?>> plainCodecNames = java.util.concurrent.ConcurrentHashMap.newKeySet();

    final boolean hasPlainCodecName(Object value) {
        return value != null && plainCodecNames.contains(value.getClass());
    }

    /**
     * The only allowed sink for this opaque mapping is an existing counted
     * mutable-field write. Never infer mutability from the mod or field name.
     * The original get, either, lambda factories and put all run unchanged.
     */
    private int tagMappingSite(String caller, MethodModel method) {
        if (fullFields == null || !hasFabricLoader() || !method.methodType().equalsString("()V")
                || method.flags().flagsMask() != (ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC)
                || !(method.code().orElse(null) instanceof CodeAttribute code)
                || code.codeLength() < 28 || !straightLine(code)) return -1;
        var ins = new ArrayList<Instruction>();
        for (var element : code) if (element instanceof Instruction i) ins.add(i);
        if (ins.size() < 8) return -1;
        var tail = ins.subList(ins.size() - 7, ins.size());
        if (!(tail.get(0) instanceof FieldInstruction read) || read.opcode() != Opcode.GETSTATIC
                || !(tail.get(5) instanceof FieldInstruction put) || put.opcode() != Opcode.PUTSTATIC
                || tail.get(6).opcode() != Opcode.RETURN) return -1;
        for (var f : List.of(read, put)) {
            if (!f.owner().asInternalName().equals(TAG_ENTRY) || !f.name().equalsString("CODEC")
                    || !f.type().equalsString(TAG_CODEC) || needsCustomRewrite(f) || sandbox.fastNeeds(f)) return -1;
        }
        var write = tweakPlan(caller, put);
        if (!isShim(TAG_ENTRY) || !rewritesField(read) || tweakPlan(caller, read) != null
                || write == null || write.kind() != TweakSites.Kind.COUNT
                || !write.key().equals("class tweaker field " + TAG_ENTRY + "#CODEC:" + TAG_CODEC)) return -1;
        if (!(tail.get(1) instanceof InvokeInstruction either) || either.opcode() != Opcode.INVOKESTATIC
                || !either.name().equalsString("either") || !either.type().equalsString("(" + TAG_CODEC + TAG_CODEC + ")" + TAG_CODEC)
                || !(tail.get(4) instanceof InvokeInstruction map) || map.opcode() != Opcode.INVOKEINTERFACE
                || !map.name().equalsString("xmap") || !map.type().equalsString(Placeholders.MAP_SIG)) return -1;
        for (var call : List.of(either, map)) {
            if (!call.isInterface() || !call.owner().asInternalName().equals("com/mojang/serialization/Codec")
                    || needsCustomRewrite(call) || sandbox.fastNeeds(call) || sandbox.needsInvoke(call)
                    || fullFields.routedOwner(call) != null || definesItself(call.owner().asInternalName())
                    || tweakPlan(caller, call) != null) return -1;
        }
        for (int i = 2; i < 4; i++) {
            if (!(tail.get(i) instanceof InvokeDynamicInstruction fn) || !isLambda(fn)
                    || !fn.typeSymbol().descriptorString().equals("()Ljava/util/function/Function;")) return -1;
        }
        return code.codeLength() - map.sizeInBytes() - put.sizeInBytes() - 1;
    }

    private static final ClassDesc TWEAKS = ClassDesc.of("decaf.rt.sandbox.Tweaks");

    private static boolean poiMap(MemberRefEntry ref) {
        return PoiMapWrites.field(ref.owner().asInternalName(), ref.name().stringValue(), ":" + ref.type().stringValue());
    }

    private static boolean namesPoiMap(ClassModel model) {
        for (var entry : model.constantPool()) {
            if (entry instanceof FieldRefEntry ref && poiMap(ref)) return true;
        }
        return false;
    }

    /**
     * The reads of {@code PoiTypes.TYPE_BY_STATE}, opened by a class tweaker, whose value only a
     * {@code Map.put} with a dropped result receives ({@link PutReceivers}). No other code can look at
     * that value, so {@link decaf.rt.sandbox.Tweaks#poiMapReceiver} need not count it here. Every
     * other read keeps its counted site. The put itself has to reach the JVM as the mod wrote it.
     */
    private Set<Integer> poiPuts(String caller, MethodModel method) {
        return PutReceivers.reads(method, read -> {
            if (!poiMap(read.field())) return false;
            var plan = tweakPlan(caller, read);
            return plan != null && plan.kind() == TweakSites.Kind.COUNT && plan.key().equals("class tweaker field "
                    + read.owner().asInternalName() + "#" + read.name().stringValue() + ":" + read.type().stringValue());
        }, put -> !sandbox.needs(put) && !needsCustomRewrite(put) && tweakPlan(caller, put) == null
                && (fullFields == null || fullFields.routedOwner(put) == null));
    }

    private static final String FLOAT_PROVIDERS = "net/minecraft/util/valueproviders/FloatProviders";
    private static final String CONSTANT_FLOAT = "net/minecraft/util/valueproviders/ConstantFloat";

    private static boolean floatLiteral(Instruction ins, float expected) {
        return ins instanceof java.lang.classfile.instruction.ConstantInstruction c
                && Float.valueOf(expected).equals(c.constantValue());
    }

    // Only these literal tuples have a non-null receiver witness on the
    // pinned surface. A computed float could itself be a counted result.
    private Set<Integer> floatFields(String caller, MethodModel method) {
        if (fullFields == null || !hasFabricLoader()
                || !method.methodType().equalsString("(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)"
                        + "Lcom/mojang/datafixers/kinds/App;")
                || method.flags().flagsMask() != (ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC | ClassFile.ACC_SYNTHETIC)
                || !(method.code().orElse(null) instanceof CodeAttribute code) || !straightLine(code)
                || !isShim(FLOAT_PROVIDERS) || !isShim(CONSTANT_FLOAT)
                || definesItself(DFU_CODEC) || definesItself(DFU_MAP_CODEC)) return Set.of();
        var ins = new ArrayList<Instruction>();
        var sites = new HashSet<Integer>();
        int offset = 0;
        for (var element : code) {
            if (!(element instanceof Instruction i)) continue;
            int bci = offset;
            offset = advanceOffset(offset, i);
            ins.add(i);
            int n = ins.size() - 9;
            if (n < 0 || !codecCall(i, Opcode.INVOKEVIRTUAL, false, DFU_MAP_CODEC, "forGetter",
                    "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;")) continue;
            var tail = ins.subList(n, n + 9);
            if (!floatLiteral(tail.get(0), 0f)
                    || !(floatLiteral(tail.get(1), 2f)
                            && (floatLiteral(tail.get(4), 1f) || floatLiteral(tail.get(4), 0.05f))
                            || floatLiteral(tail.get(1), 30f) && floatLiteral(tail.get(4), 1f))
                    || !codecCall(tail.get(2), Opcode.INVOKESTATIC, false, FLOAT_PROVIDERS, "codec", "(FF)" + TAG_CODEC)
                    || !(tail.get(3) instanceof java.lang.classfile.instruction.ConstantInstruction name)
                    || !(name.constantValue() instanceof String)
                    || !codecCall(tail.get(5), Opcode.INVOKESTATIC, false, CONSTANT_FLOAT, "of", "(F)L" + CONSTANT_FLOAT + ";")
                    || !codecCall(tail.get(6), Opcode.INVOKEINTERFACE, true, DFU_CODEC, "optionalFieldOf",
                            Placeholders.OPTIONAL_DEFAULT)
                    || !(tail.get(7) instanceof InvokeDynamicInstruction getter) || !isLambda(getter)
                    || !getter.bootstrapMethod().methodName().equals("metafactory")
                    || !getter.name().equalsString("apply")
                    || !getter.typeSymbol().descriptorString().equals("()Ljava/util/function/Function;")
                    || getter.bootstrapArgs().size() != 3
                    || !(getter.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc target)
                    || target.kind() != DirectMethodHandleDesc.Kind.STATIC
                    || !target.owner().descriptorString().equals("L" + caller + ";")
                    || !target.lookupDescriptor().equals("(L" + caller + ";)Lnet/minecraft/util/valueproviders/FloatProvider;"))
                continue;
            for (var op : tail) {
                if (needsCustomRewrite(op) || tweakPlan(caller, op) != null) return Set.of();
                if (op instanceof InvokeInstruction call && (sandbox.needsInvoke(call) || sandbox.fastNeeds(call)
                        || fullFields.routedOwner(call) != null)) {
                    return Set.of();
                }
            }
            sites.add(bci - getter.sizeInBytes() - tail.get(6).sizeInBytes());
        }
        return sites;
    }

    private static void emitFloatOptional(CodeBuilder code, InvokeInstruction call) {
        int fallback = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        int name = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        int receiver = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        var ordinary = code.newLabel();
        var end = code.newLabel();
        code.astore(fallback).astore(name).astore(receiver).aload(receiver).aload(name).aload(fallback)
                .invokestatic(ClassDesc.of("decaf.rt.Placeholders"), "floatOptional",
                        MethodTypeDesc.of(CD_Object, CD_Object, CD_String, CD_Object))
                .dup().ifnull(ordinary).checkcast(call.typeSymbol().returnType()).goto_(end)
                .labelBinding(ordinary).pop().aload(receiver).aload(name).aload(fallback).with(call);
        code.labelBinding(end);
    }

    private static final String DFU_CODEC = "com/mojang/serialization/Codec";
    private static final String DFU_MAP_CODEC = "com/mojang/serialization/MapCodec";
    private static final String DFU_FIELD = "(Ljava/lang/String;)L" + DFU_MAP_CODEC + ";";
    private final java.util.concurrent.ConcurrentHashMap<Class<?>, java.lang.reflect.Field> codecNames =
            new java.util.concurrent.ConcurrentHashMap<>();

    /**
     * Authenticate the exact class defined by this loader, including on a rewrite cache hit.
     * Check one of two shapes, either a plain inherited name with two function
     * captures or a guarded string around a single final Codec capture. Read neither
     * arbitrary class resources nor methods of the wrapper. Its own code is untouched.
     */
    private void rememberCodecName(Class<?> type, byte[] bytes) {
        if (fullFields == null || !hasFabricLoader() || type.getSuperclass() != Object.class) return;
        Class<?>[] interfaces = type.getInterfaces();
        if (interfaces.length != 1 || interfaces[0].getClassLoader() != ModClassLoader.class.getClassLoader()
                || !interfaces[0].getName().equals("com.mojang.serialization.Codec")) return;
        try {
            ClassModel model = plainClassFile.parse(bytes);
            if (model.fields().size() == 2) {
                // The first branch of a counted tag Either inherits Object's
                // name and hash. No mod method may run to produce its name.
                for (var field : model.fields()) {
                    if (field.flags().flagsMask() != (ClassFile.ACC_SYNTHETIC | ClassFile.ACC_FINAL)
                            || !field.fieldType().equalsString("Ljava/util/function/Function;")) return;
                }
                for (var m : model.methods()) {
                    if (m.methodName().equalsString("hashCode") || m.methodName().equalsString("toString")) return;
                }
                plainCodecNames.add(type);
                return;
            }
            if (model.fields().size() != 1) return;
            var f = model.fields().getFirst();
            if (f.flags().flagsMask() != (ClassFile.ACC_SYNTHETIC | ClassFile.ACC_FINAL)
                    || !f.fieldType().equalsString("L" + DFU_CODEC + ";")) return;
            String name = f.fieldName().stringValue();
            MethodModel text = null;
            for (var method : model.methods()) {
                switch (method.methodName().stringValue()) {
                    case "<init>", "decode", "encode" -> { }
                    case "toString" -> {
                        if (text != null) return;
                        text = method;
                    }
                    default -> { return; }
                }
            }
            if (text == null || text.flags().flagsMask() != ClassFile.ACC_PUBLIC
                    || !text.methodType().equalsString("()Ljava/lang/String;")
                    || !(text.code().orElse(null) instanceof CodeAttribute code)
                    || !code.exceptionHandlers().isEmpty()) return;
            var ins = new ArrayList<Instruction>();
            for (var e : code) if (e instanceof Instruction i) ins.add(i);
            if (ins.size() != 9 || ins.get(0).opcode() != Opcode.ALOAD_0
                    || !(ins.get(1) instanceof FieldInstruction get) || get.opcode() != Opcode.GETFIELD
                    || !get.owner().asInternalName().equals(model.thisClass().asInternalName())
                    || !get.name().equalsString(name) || !get.type().equalsString("L" + DFU_CODEC + ";")
                    || ins.get(2).opcode() != Opcode.DUP
                    || !(ins.get(3) instanceof java.lang.classfile.instruction.ConstantInstruction literal)
                    || !"java/lang/String#valueOf(Ljava/lang/Object;)Ljava/lang/String;".equals(literal.constantValue())
                    || !codecCall(ins.get(4), Opcode.INVOKESTATIC, false, "decaf/rt/Placeholders",
                            "check", "(Ljava/lang/Object;Ljava/lang/String;)V")
                    || !codecCall(ins.get(5), Opcode.INVOKESTATIC, false, "java/lang/String",
                            "valueOf", "(Ljava/lang/Object;)Ljava/lang/String;")
                    || !codecCall(ins.get(6), Opcode.INVOKESTATIC, false, "decaf/rt/sandbox/ModThreads",
                            "checkString", "(Ljava/lang/String;)Ljava/lang/String;")
                    || !(ins.get(7) instanceof InvokeDynamicInstruction concat)
                    || !guardedCodecConcat(concat) || ins.get(8).opcode() != Opcode.ARETURN) return;
            var field = type.getDeclaredField(name);
            if (field.getType() == interfaces[0] && field.trySetAccessible()) codecNames.put(type, field);
        } catch (ReflectiveOperationException | LinkageError | RuntimeException unsupported) {
            // Optional proof unavailable. Leave the original dispatch in place.
        }
    }

    private static boolean guardedCodecConcat(InvokeDynamicInstruction concat) {
        DirectMethodHandleDesc bootstrap = concat.bootstrapMethod();
        return bootstrap.kind() == DirectMethodHandleDesc.Kind.STATIC
                && bootstrap.owner().equals(ClassDesc.of("decaf.rt.Placeholders"))
                && bootstrap.methodName().equals("makeConcatWithConstants")
                && bootstrap.lookupDescriptor().equals("(Ljava/lang/invoke/MethodHandles$Lookup;"
                        + "Ljava/lang/String;Ljava/lang/invoke/MethodType;Ljava/lang/String;"
                        + "[Ljava/lang/Object;)Ljava/lang/invoke/CallSite;")
                && concat.name().equalsString("makeConcatWithConstants")
                && concat.typeSymbol().equals(MethodTypeDesc.of(CD_String, CD_String))
                && concat.bootstrapArgs().size() == 1 && concat.bootstrapArgs().getFirst() instanceof String recipe
                && recipe.indexOf(1) >= 0 && recipe.indexOf(1) == recipe.lastIndexOf(1)
                && recipe.indexOf(2) < 0 && !recipe.contains("Thread[");
    }

    final Object pairCodecLeaf(Object left, Object right) {
        if (left == null || left != right) return null;
        var field = codecNames.get(left.getClass());
        if (field == null) return null;
        try {
            return field.get(left);
        } catch (IllegalAccessException unsupported) {
            return null;
        }
    }

    private static boolean codecCall(Instruction ins, Opcode op, boolean iface,
            String owner, String method, String descriptor) {
        return ins instanceof InvokeInstruction i && i.opcode() == op && i.isInterface() == iface
                && i.owner().asInternalName().equals(owner)
                && i.name().equalsString(method) && i.type().equalsString(descriptor);
    }

    /**
     * Prove both MapCodec suppliers came directly from the two fieldOf calls.
     * The first 17 instructions must be the straight-line pair registration.
     * The two fields are read normally. Retain the actual values to authenticate
     * the supplier receivers, including identity, just before the mapping.
     */
    private PairSite pairRegistration(ClassModel owner, MethodModel method) {
        if (fullFields == null || !hasFabricLoader()
                || !method.methodType().equalsString("(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)"
                        + "Lcom/mojang/datafixers/kinds/App;")
                || method.flags().flagsMask() != (ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC | ClassFile.ACC_SYNTHETIC)
                || !(method.code().orElse(null) instanceof CodeAttribute code) || !straightLine(code)) return null;
        var ins = new ArrayList<Instruction>();
        String self = owner.thisClass().asInternalName();
        int[] pos = new int[17];
        int offset = 0;
        for (var element : code) {
            if (!(element instanceof Instruction i)) continue;
            if (ins.size() == pos.length) break;
            pos[ins.size()] = offset;
            offset = advanceOffset(offset, i);
            ins.add(i);
        }
        if (ins.size() != pos.length || ins.get(0).opcode() != Opcode.ALOAD_0
                || !(ins.get(1) instanceof FieldInstruction first)
                || !(ins.get(4) instanceof FieldInstruction second)
                || !first.name().equalsString(second.name().stringValue())) return null;
        for (var f : List.of(first, second)) {
            if (f.opcode() != Opcode.GETSTATIC || !f.owner().asInternalName().equals(self)
                    || !f.type().equalsString("L" + DFU_CODEC + ";")
                    || rewritesField(f) || needsCustomRewrite(f) || tweakPlan(self, f) != null) return null;
        }
        if (owner.fields().stream().noneMatch(f -> f.fieldName().equalsString(first.name().stringValue())
                && f.fieldType().equalsString("L" + DFU_CODEC + ";")
                && f.flags().flagsMask() == (ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC | ClassFile.ACC_FINAL))) {
            return null;
        }
        for (int n : new int[] {2, 5, 13}) {
            if (!(ins.get(n) instanceof java.lang.classfile.instruction.ConstantInstruction c)
                    || !(c.constantValue() instanceof String)
                    || !codecCall(ins.get(n + 1), Opcode.INVOKEINTERFACE, true,
                            DFU_CODEC, "fieldOf", DFU_FIELD)) return null;
        }
        for (int n : new int[] {10, 11, 15}) {
            if (!(ins.get(n) instanceof InvokeDynamicInstruction fn) || !isLambda(fn)
                    || !fn.typeSymbol().descriptorString().equals("()Ljava/util/function/Function;")) return null;
        }
        if (!codecCall(ins.get(7), Opcode.INVOKESTATIC, true, DFU_CODEC, "mapPair",
                    "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/MapCodec;)"
                            + "Lcom/mojang/serialization/MapCodec;")
                || !codecCall(ins.get(8), Opcode.INVOKEVIRTUAL, false, DFU_MAP_CODEC,
                        "codec", "()Lcom/mojang/serialization/Codec;")
                || !codecCall(ins.get(9), Opcode.INVOKEINTERFACE, true, DFU_CODEC,
                        "listOf", "()Lcom/mojang/serialization/Codec;")
                || !codecCall(ins.get(12), Opcode.INVOKEINTERFACE, true, DFU_CODEC,
                        "xmap", Placeholders.MAP_SIG)
                || !codecCall(ins.get(16), Opcode.INVOKEVIRTUAL, false, DFU_MAP_CODEC,
                        "forGetter", "(Ljava/util/function/Function;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;")) {
            return null;
        }
        for (var i : ins) {
            if (i instanceof InvokeInstruction call && (needsCustomRewrite(call) || sandbox.needsInvoke(call)
                    || sandbox.fastNeeds(call) || fullFields.routedOwner(call) != null
                    || definesItself(call.owner().asInternalName()) || tweakPlan(self, call) != null)) return null;
        }
        return new PairSite(pos[1], pos[4], pos[12]);
    }

    private static final class PairSite {
        final int first;
        final int second;
        final int mapping;
        int left = -1;
        int right = -1;

        PairSite(int first, int second, int mapping) {
            this.first = first;
            this.second = second;
            this.mapping = mapping;
        }

        void capture(CodeBuilder code, int offset) {
            if (offset != first && offset != second) return;
            int local = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
            code.dup().astore(local);
            if (offset == first) left = local;
            else right = local;
        }
    }

    // Only direct initializer registrations whose original interface call
    // passed the sandbox and has no shim route. Preserve original dispatch
    // for every receiver except the verified parent ListCodec case.
    private boolean listRegistration(CodeBuilder code, InvokeInstruction call, String source) {
        if (call.opcode() != Opcode.INVOKEINTERFACE || !call.isInterface()
                || !call.name().equalsString("xmap") || !source.endsWith("#<clinit>")
                || !call.owner().asInternalName().equals("com/mojang/serialization/Codec")
                || !call.type().equalsString(Placeholders.MAP_SIG) || !hasFabricLoader()
                || needsCustomRewrite(call) || definesItself(call.owner().asInternalName())
                || tweakPlan(source.substring(0, source.lastIndexOf('#')), call) != null) return false;
        emitCodecMapping(code, call, null, "listMapping");
        return true;
    }

    private static void emitCodecMapping(CodeBuilder code, InvokeInstruction call, PairSite pair, String target) {
        int from = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        int to = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        int receiver = code.allocateLocal(java.lang.classfile.TypeKind.REFERENCE);
        Label ordinary = code.newLabel();
        Label end = code.newLabel();
        code.astore(from).astore(to).astore(receiver).aload(receiver).aload(to).aload(from);
        var helper = ClassDesc.of("decaf.rt.Placeholders");
        if (pair == null) {
            code.invokestatic(helper, target, MethodTypeDesc.of(CD_Object, CD_Object, CD_Object, CD_Object));
        } else {
            code.aload(pair.left).aload(pair.right).invokestatic(helper, target,
                    MethodTypeDesc.of(CD_Object, CD_Object, CD_Object, CD_Object, CD_Object, CD_Object));
        }
        code.dup().ifnull(ordinary).checkcast(call.owner().asSymbol()).goto_(end)
                .labelBinding(ordinary).pop().aload(receiver).aload(to).aload(from).with(call);
        code.labelBinding(end);
    }

    private void rewriteOrdinary(CodeBuilder cob, CodeElement coe, String source, int siteOffset,
            Rewrite.Pass sandboxPass, String enumTargets) {
        if (sandbox.rewrite(cob, coe, sandboxPass)) return;
        if (coe instanceof InvokeInstruction call && fullFields != null) {
            String symbolic = fullFields.routedOwner(call);
            if (symbolic == null) {
                if (!listRegistration(cob, call, source)) cob.with(coe);
                return;
            }
            var kind = switch (call.opcode()) {
                case INVOKEVIRTUAL -> DirectMethodHandleDesc.Kind.VIRTUAL;
                case INVOKEINTERFACE -> DirectMethodHandleDesc.Kind.INTERFACE_VIRTUAL;
                case INVOKESTATIC -> call.isInterface() ? DirectMethodHandleDesc.Kind.INTERFACE_STATIC : DirectMethodHandleDesc.Kind.STATIC;
                case INVOKESPECIAL -> call.isInterface() ? DirectMethodHandleDesc.Kind.INTERFACE_SPECIAL : DirectMethodHandleDesc.Kind.SPECIAL;
                default -> throw new AssertionError(call.opcode());
            };
            var owner = call.owner().asSymbol();
            var type = call.typeSymbol();
            var target = MethodHandleDesc.ofMethod(kind, owner, call.name().stringValue(), type);
            if (call.opcode() != Opcode.INVOKESTATIC)
                type = type.insertParameterTypes(0, call.opcode() == Opcode.INVOKESPECIAL
                        ? ClassDesc.ofInternalName(source.substring(0, source.lastIndexOf('#'))) : owner);
            cob.invokedynamic(DynamicCallSiteDesc.of(SYMBOLIC_BOOTSTRAP, call.name().stringValue(), type,
                    target, symbolic));
            return;
        }
        if (coe instanceof FieldInstruction fi && fullFields != null) {
            var access = fullFields.resolve(fi);
            if (access == null) cob.with(coe);
            else access.emit(cob);
            return;
        }
        if (coe instanceof FieldInstruction fi && rewritesField(fi)) {
            ClassDesc owner = fi.owner().asSymbol();
            boolean iface = shims.get(fi.owner().asInternalName());
            ClassDesc type = fi.typeSymbol();
            String n = fi.name().stringValue();
            switch (fi.opcode()) {
                case GETSTATIC -> cob.invokestatic(owner, "$g$" + n, MethodTypeDesc.of(type), iface);
                case PUTSTATIC -> cob.invokestatic(owner, "$p$" + n, MethodTypeDesc.of(CD_void, type), iface);
                case GETFIELD -> cob.invokestatic(owner, "$gf$" + n, MethodTypeDesc.of(type, owner), iface);
                case PUTFIELD -> cob.invokestatic(owner, "$pf$" + n, MethodTypeDesc.of(CD_void, owner, type), iface);
                default -> cob.with(coe);
            }
            return;
        }
        if (coe instanceof InvokeDynamicInstruction idi) {
            if (!isLambda(idi)) {
                cob.with(coe);
                return;
            }
            List<ConstantDesc> args = new ArrayList<>(idi.bootstrapArgs());
            String target = sandboxPass.lambda(idi, args, enumTargets);
            // wave-1220 P2: a subclass may link a method reference the sandbox left alone to a
            // runtime method of its own, as it rewrites the same call written as an invoke
            // ({@link #lambdaImplementation}). The site then records the original target, as a
            // sandbox forwarder's does.
            DirectMethodHandleDesc swapped = target.isEmpty() ? lambdaImplementation(idi) : null;
            MethodTypeDesc site = idi.typeSymbol();
            if (swapped != null) {
                // LambdaMetafactory wants a captured argument's type to equal the implementation's
                // parameter type, so a bound receiver is captured as that (wider) type.
                for (int i = 0; i < site.parameterCount(); i++) {
                    site = site.changeParameterType(i, swapped.invocationType().parameterType(i));
                }
                DirectMethodHandleDesc old = (DirectMethodHandleDesc) args.get(1);
                String owner = old.owner().descriptorString();
                target = owner.substring(1, owner.length() - 1) + "#" + old.methodName() + old.lookupDescriptor();
                args.set(1, swapped);
            }
            args.add(target);
            args.add(source);
            args.add(siteOffset);
            args.add(idi.bootstrapMethod().methodName().equals("altMetafactory") ? "alt"
                    : sandboxPass.lambdaKind(idi));
            cob.invokedynamic(DynamicCallSiteDesc.of(LAMBDAS, idi.name().stringValue(), site,
                    args.toArray(ConstantDesc[]::new)));
            return;
        }
        cob.with(coe);
    }
}
