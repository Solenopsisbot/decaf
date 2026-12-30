package tp;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.FileReader;
import java.io.FileWriter;
import java.lang.ref.Cleaner;
import java.lang.ref.PhantomReference;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerLifecycleEvents;
import net.fabricmc.fabric.api.event.lifecycle.v1.ServerTickEvents;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;
import net.minecraft.ChatFormatting;
import net.minecraft.core.BlockPos;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.resources.Identifier;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.ARGB;
import net.minecraft.util.Mth;
import net.minecraft.world.level.gamerules.GameRules;

/**
 * Verification fixture for opt-verify Task 2:
 * Exercises real Fabric ServerTickEvents (start/end server & start/end level),
 * ServerLifecycleEvents, a ScheduledExecutorService worker task, model object
 * allocation/retention/drop across HashMap/WeakHashMap/IdentityHashMap, Cleaner
 * + ReferenceQueue cleanup callbacks, static fields, virtual config file R/W,
 * boxing & unboxing of all 8 primitive types through model calls, worker-thread
 * admitted and refused bridge crossings, and full transcript logging.
 */
public final class TickParityMod implements ModInitializer {
    private static final int WINDOW = 12;

    // Static fields read and written across ticks
    public static int startTicks;
    public static int endTicks;
    public static int phaseTicks;
    public static int levelStartTicks;
    public static int levelEndTicks;
    public static long accum;
    public static Identifier lastKeptId;
    public static BlockPos lastKeptPos;

    // Identity tracking across ticks (never raw hash ints in transcript; only equality booleans)
    private static MinecraftServer firstServer;
    private static int firstServerIdHash;
    private static boolean serverIdentityOk = true;
    private static boolean serverIdHashOk = true;
    private static final List<ServerLevel> firstLevels = new ArrayList<>();
    private static final List<Integer> firstLevelIdHashes = new ArrayList<>();

    // Maps holding kept model objects across ticks (12-slot rotating window -> hits & evicts 8-slot Lookup.recent)
    private static final Identifier[] keptIds = new Identifier[WINDOW];
    private static final BlockPos[] keptPos = new BlockPos[WINDOW];
    private static final ListTag[] keptLists = new ListTag[WINDOW];
    private static final int[] keptIdHashes = new int[WINDOW];
    private static final HashMap<Identifier, BlockPos> hashMap = new HashMap<>();
    private static final WeakHashMap<Object, String> weakMap = new WeakHashMap<>();
    private static final IdentityHashMap<Object, Integer> idMap = new IdentityHashMap<>();

    // Cleaner + ReferenceQueue tracking
    private static Cleaner cleaner;
    private static String cleanerInitStatus = "uninit";
    private static final ReferenceQueue<Object> refQueue = new ReferenceQueue<>();
    private static final Map<Reference<?>, String> pendingRefs = new ConcurrentHashMap<>();
    private static final Map<Reference<?>, Runnable> cleanupActions = new ConcurrentHashMap<>();
    private static final List<String> cleanerCallbackLog = new CopyOnWriteArrayList<>();
    private static final AtomicInteger refQueueDrainedTotal = new AtomicInteger();
    private static final AtomicInteger cleanerRanTotal = new AtomicInteger();

    // Persistent scheduled worker task admitted during onInitialize, synchronized deterministically via queues
    private static ScheduledExecutorService scheduler;
    private static final BlockingQueue<Integer> workerReq = new ArrayBlockingQueue<>(4);
    private static final BlockingQueue<String> workerResp = new ArrayBlockingQueue<>(4);

    // Full per-tick transcript lines
    private static final List<String> transcript = new ArrayList<>(2048);

    private static String formatExc(Throwable t) {
        String msg = t.getMessage();
        return t.getClass().getName() + ":" + (msg == null ? "null" : msg.replace('\n', ' '));
    }

    @Override
    public void onInitialize() {
        // Schedule persistent worker task while entrypoint admission is open
        scheduler = Executors.newSingleThreadScheduledExecutor();
        scheduler.schedule(() -> {
            while (true) {
                Integer wt;
                try {
                    wt = workerReq.take();
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                    break;
                }
                if (wt.intValue() < 0) {
                    workerResp.offer("bye");
                    break;
                }
                try {
                    StringBuilder wb = new StringBuilder();
                    try {
                        boolean selfLoaded = FabricLoader.getInstance().isModLoaded("tick-parity");
                        boolean absentLoaded = FabricLoader.getInstance().isModLoaded("no-such-mod");
                        String ver = FabricLoader.getInstance().getModContainer("tick-parity")
                                .map(ModContainer::getMetadata)
                                .map(m -> m.getVersion().getFriendlyString())
                                .orElse("none");
                        wb.append(selfLoaded).append('/').append(absentLoaded).append('/').append(ver);
                    } catch (Throwable t) {
                        wb.append("fl:").append(formatExc(t));
                    }
                    wb.append('/');
                    try {
                        Identifier wid = Identifier.fromNamespaceAndPath("worker", "t" + wt);
                        wb.append(wid.toString());
                    } catch (Throwable t) {
                        wb.append("id:").append(formatExc(t));
                    }
                    wb.append('/');
                    try {
                        new BlockPos(wt.intValue(), 1, 2);
                        wb.append("noexc");
                    } catch (Throwable t) {
                        wb.append(formatExc(t));
                    }
                    workerResp.offer(wb.toString());
                } catch (Throwable t) {
                    workerResp.offer("workerExc:" + formatExc(t));
                }
            }
        }, 0L, TimeUnit.MILLISECONDS);

        // Test Cleaner.create() under Decaf sandbox policy
        try {
            cleaner = Cleaner.create();
            cleanerInitStatus = "ok";
        } catch (Throwable t) {
            cleaner = null;
            cleanerInitStatus = "exc:" + formatExc(t);
        }
        transcript.add("INIT cleaner=" + cleanerInitStatus
                + " loadedSelf=" + FabricLoader.getInstance().isModLoaded("tick-parity"));
        // Also exercise worker-thread admitted calls while entrypoint admission is open
        try {
            workerReq.put(Integer.valueOf(0));
            String initWorker = workerResp.poll(5, TimeUnit.SECONDS);
            transcript.add("INIT_WORKER " + (initWorker == null ? "timeout" : initWorker));
        } catch (Throwable t) {
            transcript.add("INIT_WORKER exc:" + formatExc(t));
        }

        // Register phase-ordered START_SERVER_TICK listeners
        Identifier phaseEarly = Identifier.fromNamespaceAndPath("tick_parity", "early");
        Identifier phaseLate = Identifier.fromNamespaceAndPath("tick_parity", "late");
        ServerTickEvents.START_SERVER_TICK.addPhaseOrdering(phaseEarly, phaseLate);
        ServerTickEvents.START_SERVER_TICK.register(phaseEarly, server -> onServerStartEarly(server));
        ServerTickEvents.START_SERVER_TICK.register(phaseLate, server -> {
            phaseTicks++;
            if (phaseTicks != startTicks) {
                throw new IllegalStateException("phase order violated: " + phaseTicks + " vs " + startTicks);
            }
        });

        // World/level tick listeners (start and end)
        ServerTickEvents.START_LEVEL_TICK.register(level -> onLevelStart(level));
        ServerTickEvents.END_LEVEL_TICK.register(new LevelEndListener());

        // End server tick listener (object listener)
        ServerTickEvents.END_SERVER_TICK.register(new ServerEndListener());

        // Lifecycle listeners
        ServerLifecycleEvents.SERVER_STARTED.register(server -> {
            transcript.add("STARTED serverCls=" + server.getClass().getName());
        });
        ServerLifecycleEvents.SERVER_STOPPED.register(server -> onServerStopped(server));
    }

    private static void onServerStartEarly(MinecraftServer server) {
        int tick = ++startTicks;
        if (firstServer == null) {
            firstServer = server;
            firstServerIdHash = System.identityHashCode(server);
            idMap.put(server, -1);
        } else {
            if (server != firstServer) serverIdentityOk = false;
            if (System.identityHashCode(server) != firstServerIdHash) serverIdHashOk = false;
        }

        // 1. Allocate model objects: some kept in rotating window, some dropped immediately
        int slot = (tick - 1) % WINDOW;
        Identifier oldId = keptIds[slot];
        BlockPos oldPos = keptPos[slot];
        if (oldId != null) {
            hashMap.remove(oldId);
            idMap.remove(oldId);
            idMap.remove(oldPos);
        }

        Identifier freshId = Identifier.fromNamespaceAndPath("tick_parity", "kept_" + tick);
        BlockPos freshPos = new BlockPos(tick * 3 - 1000, (tick & 63) - 32, -tick * 5 + 2000);
        ListTag freshList = new ListTag();

        keptIds[slot] = freshId;
        keptPos[slot] = freshPos;
        keptLists[slot] = freshList;
        keptIdHashes[slot] = System.identityHashCode(freshId);
        hashMap.put(freshId, freshPos);
        weakMap.put(freshId, "kept_" + tick);
        idMap.put(freshId, tick);
        idMap.put(freshPos, -tick);

        // Verify previous tick's kept object identity and identityHashCode stability across ticks
        boolean prevIdSameRef = true;
        boolean prevIdHashSame = true;
        boolean prevMapLookupOk = true;
        if (lastKeptId != null) {
            int prevSlot = (tick - 2) % WINDOW;
            Identifier fromSlot = keptIds[prevSlot];
            prevIdSameRef = (fromSlot == lastKeptId) && fromSlot.equals(lastKeptId);
            prevIdHashSame = (System.identityHashCode(fromSlot) == keptIdHashes[prevSlot]);
            BlockPos lookedUp = hashMap.get(Identifier.fromNamespaceAndPath("tick_parity", "kept_" + (tick - 1)));
            prevMapLookupOk = (lookedUp != null && lookedUp == lastKeptPos && lookedUp.equals(lastKeptPos));
            Integer idVal = idMap.get(fromSlot);
            if (idVal == null || idVal.intValue() != tick - 1) {
                prevMapLookupOk = false;
            }
        }
        lastKeptId = freshId;
        lastKeptPos = freshPos;

        // 2. Drop ephemeral model objects + register ReferenceQueue / Cleaner actions
        Identifier droppedId = Identifier.fromNamespaceAndPath("tick_parity", "drop_" + tick);
        BlockPos droppedPos = new BlockPos(tick + 7000, tick & 15, -tick - 7000);
        byte[] pressure = new byte[16384];
        pressure[0] = (byte) tick;
        weakMap.put(droppedId, "drop_" + tick);
        final int createdTick = tick;
        if (cleaner != null) {
            cleaner.register(droppedId, () -> {
                cleanerRanTotal.incrementAndGet();
                cleanerCallbackLog.add("cl@" + createdTick + "->t" + startTicks);
            });
        }
        WeakReference<Object> wr = new WeakReference<>(droppedId, refQueue);
        PhantomReference<Object> pr = new PhantomReference<>(droppedPos, refQueue);
        pendingRefs.put(wr, "W" + createdTick);
        pendingRefs.put(pr, "P" + createdTick);
        cleanupActions.put(wr, () -> {
            cleanerRanTotal.incrementAndGet();
            cleanerCallbackLog.add("rqW@" + createdTick + "->t" + startTicks);
        });
        cleanupActions.put(pr, () -> {
            cleanerRanTotal.incrementAndGet();
            cleanerCallbackLog.add("rqP@" + createdTick + "->t" + startTicks);
        });

        // Poll ReferenceQueue every tick
        Reference<?> polled;
        while ((polled = refQueue.poll()) != null) {
            refQueueDrainedTotal.incrementAndGet();
            pendingRefs.remove(polled);
            Runnable act = cleanupActions.remove(polled);
            if (act != null) act.run();
            polled.clear();
        }

        // 3. Box and unbox ALL 8 primitive types (Z, B, C, S, I, J, F, D) through answered model calls
        boolean inZ = (tick & 1) == 0;
        byte inB = (byte) ((tick * 13) & 0x7f);
        char inC = (char) ('0' + (tick % 10));
        short inS = (short) (tick * 7 - 5000);
        int inI = tick * 1009 + 12345;
        long inJ = tick * 1_000_003L - 999_999L;
        float inF = tick * 0.25f + 1.5f;
        double inD = tick * 0.125d - 3.75d;

        // FAST_ROUTES ListTag & CompoundTag
        boolean listEmpty = freshList.isEmpty();
        int listSize = freshList.size();
        CompoundTag tag = new CompoundTag();
        boolean tagEmpty = tag.isEmpty();
        int tagSize = tag.size();

        // Answered model calls for I, J, F, D, C
        int clampedI = Mth.clamp(inI, 0, 500_000);
        long clampedJ = Mth.clamp(inJ, -1_000_000L, 500_000_000L);
        int floorF = Mth.floor(inF);
        float absF = Mth.abs(-inF);
        int floorD = Mth.floor(inD);
        long lfloorD = Mth.lfloor(inD);
        int argb = ARGB.color(255, tick & 0xff, (tick * 3) & 0xff, (tick * 7) & 0xff);
        float alphaF = ARGB.alphaFloat(argb);
        int ch8 = ARGB.as8BitChannel(0.5f);
        ChatFormatting fmt = ChatFormatting.getByCode(inC);

        // BlockPos (I)
        boolean posRoundTrip = freshPos.getX() == (tick * 3 - 1000)
                && freshPos.getY() == ((tick & 63) - 32)
                && freshPos.getZ() == (-tick * 5 + 2000)
                && pressure[0] == (byte) tick;

        // Pass ALL 8 boxed primitive types (-1..-8 in Bridge.describe / UnboxMethods) into Object-typed model call
        boolean eqBoxesFalse = !freshPos.equals(Boolean.valueOf(inZ))
                && !freshPos.equals(Byte.valueOf(inB))
                && !freshPos.equals(Character.valueOf(inC))
                && !freshPos.equals(Short.valueOf(inS))
                && !freshPos.equals(Integer.valueOf(inI))
                && !freshPos.equals(Long.valueOf(inJ))
                && !freshPos.equals(Float.valueOf(inF))
                && !freshPos.equals(Double.valueOf(inD));

        boolean primOk = listEmpty && (listSize == 0) && tagEmpty && (tagSize == 0)
                && (clampedI == Math.min(Math.max(inI, 0), 500_000))
                && (clampedJ == Math.min(Math.max(inJ, -1_000_000L), 500_000_000L))
                && (floorF == (int) Math.floor(inF))
                && (Float.floatToRawIntBits(absF) == Float.floatToRawIntBits(Math.abs(-inF)))
                && (floorD == (int) Math.floor(inD))
                && (lfloorD == (long) Math.floor(inD))
                && (Float.floatToRawIntBits(alphaF) == Float.floatToRawIntBits(1.0f))
                && (ch8 == 127)
                && (fmt != null)
                && posRoundTrip
                && eqBoxesFalse;

        // 4. Touch all 12 kept objects across ticks (hits and evicts 8-slot Lookup.recent)
        long sumX = 0;
        for (int k = 0; k < WINDOW; k++) {
            if (keptPos[k] != null) {
                sumX += keptPos[k].getX();
            }
        }
        accum = accum * 31L + clampedI + clampedJ + sumX + floorF + floorD + argb + (inZ ? 1 : 0) + inB + inS;

        // 5. Read and write a config file through Decaf's virtual I/O model (every 5 ticks)
        String cfgObservation = "-";
        if (tick == 1 || tick % 5 == 0) {
            try {
                Path cfgDir = FabricLoader.getInstance().getConfigDir();
                File cfgFile = cfgDir.resolve("opt_verify_tick.cfg").toFile();
                String payload = "tick=" + tick + ";accum=" + accum;
                try (FileWriter fw = new FileWriter(cfgFile)) {
                    fw.write(payload);
                }
                char[] buf = new char[128];
                int nread;
                try (FileReader fr = new FileReader(cfgFile)) {
                    nread = fr.read(buf);
                }
                String txtBack = nread > 0 ? new String(buf, 0, nread) : "";
                cfgObservation = txtBack.equals(payload) ? "ok" : ("mismatch:" + txtBack);
            } catch (Throwable t) {
                cfgObservation = "exc:" + formatExc(t);
            }
        }

        // 6. Intentional model & sandbox exceptions (every 50 ticks)
        String excObs = "-";
        if (tick == 1 || tick % 50 == 0) {
            StringBuilder eb = new StringBuilder();
            try {
                Identifier.parse("INVALID::PATH");
                eb.append("id=noexc");
            } catch (Throwable t) {
                eb.append("id=").append(formatExc(t));
            }
            try {
                if (System.in == null) eb.append("|in=null");
                else eb.append("|in=ok");
            } catch (Throwable t) {
                eb.append("|in=").append(formatExc(t));
            }
            excObs = eb.toString();
        }

        // 7. Scheduled worker thread calling into models (every 10 ticks, deterministic sync)
        String workerObs = "-";
        if (tick == 1 || tick % 10 == 0) {
            try {
                workerReq.put(Integer.valueOf(tick));
                String ans = workerResp.poll(5, TimeUnit.SECONDS);
                workerObs = (ans == null) ? "timeout" : ans;
            } catch (Throwable t) {
                workerObs = "queueExc:" + formatExc(t);
            }
        }

        // Record full deterministic per-tick observation
        transcript.add("T" + tick
                + " prim=" + primOk
                + " idOk=" + (prevIdSameRef && prevIdHashSame && prevMapLookupOk)
                + " srvOk=" + (serverIdentityOk && serverIdHashOk)
                + " hm=" + hashMap.size()
                + " im=" + idMap.size()
                + " sumX=" + sumX
                + " acc=" + accum
                + " fmt=" + (fmt == null ? "null" : fmt.name())
                + " cfg=" + cfgObservation
                + " exc=" + excObs
                + " w=" + workerObs);
    }

    private static void onLevelStart(ServerLevel level) {
        int idx = levelStartTicks % 3;
        levelStartTicks++;
        if (firstLevels.size() < 3) {
            firstLevels.add(level);
            firstLevelIdHashes.add(System.identityHashCode(level));
            idMap.put(level, -10 - idx);
        } else {
            if (firstLevels.get(idx) != level
                    || System.identityHashCode(level) != firstLevelIdHashes.get(idx)) {
                throw new IllegalStateException("level identity changed at idx=" + idx
                        + " tick=" + startTicks);
            }
        }
        GameRules rules = level.getGameRules();
        if (rules == null) {
            throw new IllegalStateException("null GameRules at tick=" + startTicks);
        }
        if (startTicks == 1 || (startTicks % 100 == 0 && idx == 0)) {
            Boolean keepInv = rules.get(GameRules.KEEP_INVENTORY);
            Integer rts = rules.get(GameRules.RANDOM_TICK_SPEED);
            if (keepInv == null || rts == null) {
                throw new IllegalStateException("null gamerule value");
            }
            accum ^= (keepInv.booleanValue() ? 17L : 31L) + rts.intValue();
        }
    }

    private static final class LevelEndListener implements ServerTickEvents.EndLevelTick {
        @Override
        public void onEndTick(ServerLevel level) {
            levelEndTicks++;
            if (levelEndTicks != levelStartTicks) {
                throw new IllegalStateException("level end before start");
            }
        }
    }

    private static final class ServerEndListener implements ServerTickEvents.EndTick {
        @Override
        public void onEndTick(MinecraftServer server) {
            endTicks++;
            if (endTicks != startTicks) {
                throw new IllegalStateException("server end before start");
            }
            if (server != firstServer || System.identityHashCode(server) != firstServerIdHash) {
                serverIdentityOk = false;
                serverIdHashOk = false;
            }
        }
    }

    private static void onServerStopped(MinecraftServer server) {
        try {
            workerReq.put(Integer.valueOf(-1));
            workerResp.poll(5, TimeUnit.SECONDS);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
        if (scheduler != null) {
            scheduler.shutdown();
        }
        Reference<?> polled;
        while ((polled = refQueue.poll()) != null) {
            refQueueDrainedTotal.incrementAndGet();
            pendingRefs.remove(polled);
            Runnable act = cleanupActions.remove(polled);
            if (act != null) act.run();
            polled.clear();
        }
        transcript.add("SUMMARY start=" + startTicks + " end=" + endTicks + " phase=" + phaseTicks
                + " lvlStart=" + levelStartTicks + " lvlEnd=" + levelEndTicks
                + " srvIdOk=" + serverIdentityOk + " srvHashOk=" + serverIdHashOk
                + " accum=" + accum + " cleanerInit=" + cleanerInitStatus);
        StringBuilder clOrder = new StringBuilder();
        int limit = Math.min(cleanerCallbackLog.size(), 64);
        for (int i = 0; i < limit; i++) {
            if (i > 0) clOrder.append(',');
            clOrder.append(cleanerCallbackLog.get(i));
        }
        transcript.add("GC_OBSERVED weakMapSize=" + weakMap.size()
                + " rqDrained=" + refQueueDrainedTotal.get()
                + " cleanerRan=" + cleanerRanTotal.get()
                + " count=" + cleanerCallbackLog.size()
                + " sample=" + clOrder);

        int chunkSize = 20;
        for (int i = 0; i < transcript.size(); i += chunkSize) {
            int end = Math.min(i + chunkSize, transcript.size());
            StringBuilder line = new StringBuilder("TR[").append(i / chunkSize).append("]:");
            for (int j = i; j < end; j++) {
                if (j > i) line.append(" || ");
                line.append(transcript.get(j));
            }
            System.out.println(line);
        }
    }
}
