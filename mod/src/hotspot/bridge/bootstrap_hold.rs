//! What the interpreter's bootstrap pass did to the files waits until the game may have been used.
//!
//! Decaf runs the Mixin handlers of the game's bootstrap and class initializers before Mixin's
//! selection. Those it counts leave the state of the whole game folder unknown, and so may the
//! listeners of what the pass registered. Real Fabric runs that code when the game class it is in is
//! initialized. The launch class's `main` starts that after `preLaunch`, unless a mod uses the game
//! earlier. Until then nothing of it has touched a file, so a file answer that ignores it is exact.
//!
//! The mods' own code that runs while Mixins are applied waits with them (`Backend::application`):
//! `preApply` and `postApply` of config plugins, Mixin extensions, error handlers, injectors and
//! selectors a mod registered. Real Fabric runs it whenever Knot loads a class with a Mixin. Decaf
//! runs it for the classes it weaves, which are the mods', and not for a game class. So from the
//! first load it does not run it for, any file may be changed, and the root becomes unknown.
//!
//! # The proof
//!
//! The pass's two effects wait ([`Backend::settle_bootstrap_effects`]) only when all of this holds:
//!
//! - the pass changed no file and nothing registered since ([`BootstrapPass`]). What a handler
//!   really wrote is in the model already and cannot wait;
//! - the root is known, and the selection succeeded;
//! - nothing below happened yet.
//!
//! JVMS 5.5: a class's code first runs when it is initialized. Loading and linking it run none. So
//! the game was not used while each of these holds ([`Backend::game_use`]):
//!
//! - no crossing had an owner but the JDK's and Fabric Loader's ([`Backend::use_game`]). Decaf's
//!   shims reach the game through the bridge alone;
//! - no game class and no other shim but the Loader's is initialized in the JVM, or has a failed
//!   initializer (JVMTI's `GetClassStatus`, `game_init_trace.rs`). What JVMTI cannot say is a use;
//! - no lookup that initializes was answered without initializing ([`initialized_by_name`]);
//! - no call was refused, and none was counted whose skipped code might use the game
//!   ([`uses_no_game_code`]);
//! - no Mixin targets a library class, no class of the server's libraries that Decaf lacks was
//!   asked for, and no mod looked into Knot's class loader, where it can put a transformer of its
//!   own ([`Sign::Differs`], `RealLoads.java`). From there the real launch may run code that Decaf
//!   does not.
//!
//! And while mods have code that runs at a Mixin's application, a load is a use as well:
//!
//! - no class that Decaf answers from a shim was asked for ([`Sign::Load`]). Every load of a game
//!   class by a mod's class goes through the mod loader: its supertypes, what its verification
//!   compares, what its code names, and lookups by name. A game class can only load another once it
//!   is loaded itself. Mixin applies nothing to a class loaded while it selects, but that class may
//!   be linked later, and its verification can load more. So a load during selection counts too.
//!
//! Every file decision asks again before it answers, through
//! [`Backend::settle_registration_effects`]. The first use applies all that waits, the pass's
//! effects first, in the order and with the causes they always had. So does an entrypoint that
//! fails, and the end of `preLaunch`.
//!
//! Not proven here: that the root stays unknown once application code may run. It is marked once,
//! at the first load, and a file a mod writes later is known again. Code that an entrypoint
//! registers with Mixin itself is asked for at every load, but not when a class loaded before that
//! is linked after it.

use super::{Backend, SessionLedger, State};
use crate::runtime::cow_io::FilesChange;
use crate::runtime::{MethodRef, OperandTier, StdHost};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

/// What Java saw that only the real launch does. Set where the bridge state may be borrowed and
/// loader monitors are held, so it takes this lock alone.
static SIGNS: Mutex<[Option<String>; 6]> = Mutex::new([None, None, None, None, None, None]);

/// The first game class a mod had initialized by name, as [`SIGNS`] keeps the first sign of all.
static BY_NAME: Mutex<Option<String>> = Mutex::new(None);

/// The kinds of [`SIGNS`]. `RealLoads.java` has the same numbers.
#[derive(Clone, Copy)]
enum Sign {
    /// Real Fabric loads a class through Mixin that Decaf has a shim for.
    Load = 0,
    /// Other code runs in the real launch: a use of the game for all this can tell.
    Differs = 1,
    /// A selected Mixin targets a parent library class, which Decaf cannot weave.
    Library = 2,
    /// Real Fabric loads a shim after mods registered late application code with Mixin.
    LateLoad = 3,
    /// A mod called `Mixins.addConfiguration`/`addConfigurations` after selection (B2).
    LateConfig = 4,
    /// A mod accessed a non-inert parent class or overrode `Object.finalize()` (ends `exact_returns`
    /// without altering the separate pre-launch file-hold semantics).
    ExactOutside = 5,
}

fn signs() -> std::sync::MutexGuard<'static, [Option<String>; 6]> {
    SIGNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `RealLoads.sign`: the first of each kind is kept.
pub(crate) fn real_launch_sign(kind: i32, what: String) {
    let kind = match kind {
        0 => Sign::Load,
        2 => Sign::Library,
        3 => Sign::LateLoad,
        4 => Sign::LateConfig,
        5 => Sign::ExactOutside,
        _ => Sign::Differs,
    };
    signs()[kind as usize].get_or_insert(what);
}

// ---- Declared 26.3 server classpath index (B5) ----

const SERVER_26_3_CLASSPATH: &str = "# Declared Minecraft 26.3 + Fabric Loader 0.20.1 server classpath package index.
# Derived directly from the 48 jar names and SHA-256 digests recorded in
# crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt.
# For server-26.3.jar, exact class names live in crates/decaf-hotspot/data/server-26.3-entries.txt.
# For every non-Mojang library jar below, packages were extracted from the exact SHA-256-verified jar.
# For the two Mojang-only library jars (authlib-10.0.77.jar, jtracy-1.14.38.jar), whose jars are not
# fetched or shipped, conservative package prefixes are recorded.
# Format: `jar <name> sha256:<hex>` followed by indented `<pkg>/` lines (or `(entries: server-26.3-entries.txt)`).
jar server-26.3.jar sha256:a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6
  @server-26.3-entries.txt
jar asm-9.10.1.jar sha256:ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb
  org/objectweb/asm/
  org/objectweb/asm/signature/
jar asm-analysis-9.10.1.jar sha256:dede75a21306b65974ecd8f87114ff6970f09fb794157a4ca09ab25c888c2bfc
  org/objectweb/asm/tree/analysis/
jar asm-commons-9.10.1.jar sha256:6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895
  org/objectweb/asm/commons/
jar asm-tree-9.10.1.jar sha256:3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b
  org/objectweb/asm/tree/
jar asm-util-9.10.1.jar sha256:1bb99d091fba2597dc6d51193e9bbcf0d8447e7ed96bd8f0198b18152f09655c
  org/objectweb/asm/util/
jar lz4-java-1.10.1.jar sha256:a58a84c4271e50df4c96ed916ccb7e48a869f8ed9cdcda1ad5d3d4c33b0214a3
  net/jpountz/lz4/
  net/jpountz/util/
  net/jpountz/xxhash/
jar azure-json-1.4.0.jar sha256:c50bc998cd1a6c689f8644b51c206217bf2da09d5b949e777490a60290cc3a0d
  com/azure/json/
  com/azure/json/implementation/
  com/azure/json/implementation/jackson/core/
  com/azure/json/implementation/jackson/core/base/
  com/azure/json/implementation/jackson/core/exc/
  com/azure/json/implementation/jackson/core/io/
  com/azure/json/implementation/jackson/core/json/
  com/azure/json/implementation/jackson/core/sym/
  com/azure/json/implementation/jackson/core/type/
  com/azure/json/implementation/jackson/core/util/
  com/azure/json/models/
jar oshi-core-6.9.0.jar sha256:b29ba9bce041e6ea822203d5b5a692660c87551241510ebc76eedffe684844c7
  oshi/
  oshi/annotation/
  oshi/annotation/concurrent/
  oshi/driver/linux/
  oshi/driver/linux/proc/
  oshi/driver/mac/
  oshi/driver/mac/disk/
  oshi/driver/mac/net/
  oshi/driver/unix/
  oshi/driver/unix/aix/
  oshi/driver/unix/aix/perfstat/
  oshi/driver/unix/freebsd/
  oshi/driver/unix/freebsd/disk/
  oshi/driver/unix/openbsd/disk/
  oshi/driver/unix/solaris/
  oshi/driver/unix/solaris/disk/
  oshi/driver/unix/solaris/kstat/
  oshi/driver/windows/
  oshi/driver/windows/perfmon/
  oshi/driver/windows/registry/
  oshi/driver/windows/wmi/
  oshi/hardware/
  oshi/hardware/common/
  oshi/hardware/platform/linux/
  oshi/hardware/platform/mac/
  oshi/hardware/platform/unix/
  oshi/hardware/platform/unix/aix/
  oshi/hardware/platform/unix/freebsd/
  oshi/hardware/platform/unix/openbsd/
  oshi/hardware/platform/unix/solaris/
  oshi/hardware/platform/windows/
  oshi/jna/
  oshi/jna/platform/linux/
  oshi/jna/platform/mac/
  oshi/jna/platform/unix/
  oshi/jna/platform/windows/
  oshi/software/common/
  oshi/software/os/
  oshi/software/os/linux/
  oshi/software/os/mac/
  oshi/software/os/unix/aix/
  oshi/software/os/unix/freebsd/
  oshi/software/os/unix/openbsd/
  oshi/software/os/unix/solaris/
  oshi/software/os/windows/
  oshi/util/
  oshi/util/platform/linux/
  oshi/util/platform/mac/
  oshi/util/platform/unix/freebsd/
  oshi/util/platform/unix/openbsd/
  oshi/util/platform/unix/solaris/
  oshi/util/platform/windows/
  oshi/util/tuples/
jar gson-2.14.0.jar sha256:2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f
  com/google/gson/
  com/google/gson/annotations/
  com/google/gson/internal/
  com/google/gson/internal/bind/
  com/google/gson/internal/bind/util/
  com/google/gson/internal/reflect/
  com/google/gson/internal/sql/
  com/google/gson/reflect/
  com/google/gson/stream/
jar failureaccess-1.0.3.jar sha256:cbfc3906b19b8f55dd7cfd6dfe0aa4532e834250d7f080bd8d211a3e246b59cb
  com/google/common/util/concurrent/internal/
jar guava-33.6.0-jre.jar sha256:dc573e1fca4fd5454f4a5fd3d7da2df03002876a4175bafc14a95980dd7713b3
  com/google/common/annotations/
  com/google/common/base/
  com/google/common/base/internal/
  com/google/common/cache/
  com/google/common/collect/
  com/google/common/escape/
  com/google/common/eventbus/
  com/google/common/graph/
  com/google/common/hash/
  com/google/common/html/
  com/google/common/io/
  com/google/common/math/
  com/google/common/net/
  com/google/common/primitives/
  com/google/common/reflect/
  com/google/common/util/concurrent/
  com/google/common/xml/
  com/google/thirdparty/publicsuffix/
jar msal4j-1.24.1.jar sha256:12e62f79d1a71d176a41c168c0587f8167f0add99b78f006f39595bd7242aebe
  com/microsoft/aad/msal4j/
jar authlib-10.0.77.jar sha256:521672866582633a412c82171d3cfa416ecaccdf05a43baf809c16f9aec07068
  prefix com/mojang/authlib/
  prefix com/mojang/util/
jar brigadier-1.3.11.jar sha256:9d09cf4819de83dfcd38bcb212d5f2227131791cef3abbfca3321d6fb2b9a64d
  com/mojang/brigadier/
  com/mojang/brigadier/arguments/
  com/mojang/brigadier/builder/
  com/mojang/brigadier/context/
  com/mojang/brigadier/exceptions/
  com/mojang/brigadier/suggestion/
  com/mojang/brigadier/tree/
jar datafixerupper-10.0.21.jar sha256:3547cb1da8993fb7ebd42494d0e78997d2cfbe90c421f5efd022863e6909941e
  com/mojang/datafixers/
  com/mojang/datafixers/functions/
  com/mojang/datafixers/kinds/
  com/mojang/datafixers/optics/
  com/mojang/datafixers/optics/profunctors/
  com/mojang/datafixers/schemas/
  com/mojang/datafixers/types/
  com/mojang/datafixers/types/constant/
  com/mojang/datafixers/types/families/
  com/mojang/datafixers/types/templates/
  com/mojang/datafixers/util/
  com/mojang/serialization/
  com/mojang/serialization/codecs/
jar jtracy-1.14.38.jar sha256:721bff502a9664d689d781ab7bfed19330606c2e1ef6b8e4d59fba67e7e765da
  prefix com/mojang/jtracy/
jar logging-1.7.12.jar sha256:3c7ac9742fa98c773275379eb1046c048b5d2ee989152a8c69e7ba696c3f8538
  com/mojang/logging/
  com/mojang/logging/plugins/
jar commons-io-2.20.0.jar sha256:df90bba0fe3cb586b7f164e78fe8f8f4da3f2dd5c27fa645f888100ccc25dd72
  org/apache/commons/io/
  org/apache/commons/io/build/
  org/apache/commons/io/channels/
  org/apache/commons/io/charset/
  org/apache/commons/io/comparator/
  org/apache/commons/io/file/
  org/apache/commons/io/file/attribute/
  org/apache/commons/io/file/spi/
  org/apache/commons/io/filefilter/
  org/apache/commons/io/function/
  org/apache/commons/io/input/
  org/apache/commons/io/input/buffer/
  org/apache/commons/io/monitor/
  org/apache/commons/io/output/
  org/apache/commons/io/serialization/
jar fabric-loader-0.20.1.jar sha256:d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad
  net/fabricmc/api/
  net/fabricmc/loader/
  net/fabricmc/loader/api/
  net/fabricmc/loader/api/entrypoint/
  net/fabricmc/loader/api/metadata/
  net/fabricmc/loader/api/metadata/version/
  net/fabricmc/loader/impl/
  net/fabricmc/loader/impl/discovery/
  net/fabricmc/loader/impl/entrypoint/
  net/fabricmc/loader/impl/game/
  net/fabricmc/loader/impl/game/minecraft/
  net/fabricmc/loader/impl/game/minecraft/applet/
  net/fabricmc/loader/impl/game/minecraft/launchwrapper/
  net/fabricmc/loader/impl/game/minecraft/patch/
  net/fabricmc/loader/impl/game/patch/
  net/fabricmc/loader/impl/gui/
  net/fabricmc/loader/impl/launch/
  net/fabricmc/loader/impl/launch/knot/
  net/fabricmc/loader/impl/launch/server/
  net/fabricmc/loader/impl/lib/classtweaker/api/
  net/fabricmc/loader/impl/lib/classtweaker/api/visitor/
  net/fabricmc/loader/impl/lib/classtweaker/classvisitor/
  net/fabricmc/loader/impl/lib/classtweaker/impl/
  net/fabricmc/loader/impl/lib/classtweaker/reader/
  net/fabricmc/loader/impl/lib/classtweaker/utils/
  net/fabricmc/loader/impl/lib/classtweaker/visitors/
  net/fabricmc/loader/impl/lib/classtweaker/writer/
  net/fabricmc/loader/impl/lib/gson/
  net/fabricmc/loader/impl/lib/mappingio/
  net/fabricmc/loader/impl/lib/mappingio/adapter/
  net/fabricmc/loader/impl/lib/mappingio/format/
  net/fabricmc/loader/impl/lib/mappingio/format/enigma/
  net/fabricmc/loader/impl/lib/mappingio/format/intellij/
  net/fabricmc/loader/impl/lib/mappingio/format/jobf/
  net/fabricmc/loader/impl/lib/mappingio/format/proguard/
  net/fabricmc/loader/impl/lib/mappingio/format/simple/
  net/fabricmc/loader/impl/lib/mappingio/format/srg/
  net/fabricmc/loader/impl/lib/mappingio/format/tiny/
  net/fabricmc/loader/impl/lib/mappingio/tree/
  net/fabricmc/loader/impl/lib/sat4j/core/
  net/fabricmc/loader/impl/lib/sat4j/minisat/constraints/
  net/fabricmc/loader/impl/lib/sat4j/minisat/constraints/card/
  net/fabricmc/loader/impl/lib/sat4j/minisat/constraints/cnf/
  net/fabricmc/loader/impl/lib/sat4j/minisat/core/
  net/fabricmc/loader/impl/lib/sat4j/minisat/learning/
  net/fabricmc/loader/impl/lib/sat4j/minisat/orders/
  net/fabricmc/loader/impl/lib/sat4j/minisat/restarts/
  net/fabricmc/loader/impl/lib/sat4j/pb/
  net/fabricmc/loader/impl/lib/sat4j/pb/constraints/
  net/fabricmc/loader/impl/lib/sat4j/pb/constraints/pb/
  net/fabricmc/loader/impl/lib/sat4j/pb/core/
  net/fabricmc/loader/impl/lib/sat4j/pb/orders/
  net/fabricmc/loader/impl/lib/sat4j/pb/tools/
  net/fabricmc/loader/impl/lib/sat4j/specs/
  net/fabricmc/loader/impl/lib/sat4j/tools/
  net/fabricmc/loader/impl/lib/sat4j/tools/xplain/
  net/fabricmc/loader/impl/lib/tinyremapper/
  net/fabricmc/loader/impl/lib/tinyremapper/api/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/common/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/common/data/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/hard/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/hard/annotation/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/hard/data/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/hard/util/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/soft/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/soft/annotation/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/soft/annotation/injection/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/soft/data/
  net/fabricmc/loader/impl/lib/tinyremapper/extension/mixin/soft/util/
  net/fabricmc/loader/impl/metadata/
  net/fabricmc/loader/impl/mrj/
  net/fabricmc/loader/impl/transformer/
  net/fabricmc/loader/impl/util/
  net/fabricmc/loader/impl/util/log/
  net/fabricmc/loader/impl/util/mappings/
  net/fabricmc/loader/impl/util/version/
  net/fabricmc/loader/language/
  net/fabricmc/loader/launch/
  net/fabricmc/loader/launch/common/
  net/fabricmc/loader/launch/knot/
  net/fabricmc/loader/launch/server/
  net/fabricmc/loader/metadata/
  net/fabricmc/loader/util/
  net/fabricmc/loader/util/version/
jar netty-buffer-4.2.16.Final.jar sha256:cc36ae9fbd0b03fe755eb4eb4424ca53b59cfd297d7fd47d49e5b1059beded6c
  io/netty/buffer/
  io/netty/buffer/search/
jar netty-codec-base-4.2.16.Final.jar sha256:feb410225938d9970de6b624a0c031d079804fa5cc5e1ec6e9298f16db5998a7
  io/netty/handler/codec/
  io/netty/handler/codec/base64/
  io/netty/handler/codec/bytes/
  io/netty/handler/codec/json/
  io/netty/handler/codec/serialization/
  io/netty/handler/codec/string/
jar netty-codec-compression-4.2.16.Final.jar sha256:13c8565414dd2115281303ef4ad1f7cc69bd7771d8d12c7d2fb31307dff26d11
  io/netty/handler/codec/compression/
jar netty-codec-http-4.2.16.Final.jar sha256:0d16f981de8d0d304a2ab1a81f0a674892089fbaa8a583100aebb4a5b00456ec
  io/netty/handler/codec/http/
  io/netty/handler/codec/http/cookie/
  io/netty/handler/codec/http/cors/
  io/netty/handler/codec/http/multipart/
  io/netty/handler/codec/http/websocketx/
  io/netty/handler/codec/http/websocketx/extensions/
  io/netty/handler/codec/http/websocketx/extensions/compression/
  io/netty/handler/codec/rtsp/
  io/netty/handler/codec/spdy/
jar netty-common-4.2.16.Final.jar sha256:9825ee68a0dc4cd2b53e2f532502401b2211bad9b77e8b04882d9e64487283ff
  io/netty/util/
  io/netty/util/collection/
  io/netty/util/concurrent/
  io/netty/util/internal/
  io/netty/util/internal/logging/
  io/netty/util/internal/shaded/org/jctools/counters/
  io/netty/util/internal/shaded/org/jctools/maps/
  io/netty/util/internal/shaded/org/jctools/queues/
  io/netty/util/internal/shaded/org/jctools/queues/atomic/
  io/netty/util/internal/shaded/org/jctools/queues/atomic/unpadded/
  io/netty/util/internal/shaded/org/jctools/queues/unpadded/
  io/netty/util/internal/shaded/org/jctools/util/
  io/netty/util/internal/svm/
jar netty-handler-4.2.16.Final.jar sha256:a259ca496da05ac1981f95cd856211f894a328056a6129e9cd70dbbd5df401f7
  io/netty/handler/address/
  io/netty/handler/flow/
  io/netty/handler/flush/
  io/netty/handler/ipfilter/
  io/netty/handler/logging/
  io/netty/handler/pcap/
  io/netty/handler/ssl/
  io/netty/handler/ssl/util/
  io/netty/handler/stream/
  io/netty/handler/timeout/
  io/netty/handler/traffic/
jar netty-resolver-4.2.16.Final.jar sha256:c9eca6a99036485cf1d186b4a6a595b0a54c53808319ee03924270eae04c32bb
  io/netty/resolver/
jar netty-transport-4.2.16.Final.jar sha256:cfa3f654caff906653385f4b7ddaa539d795b78f5711a622482b17d2b73484c0
  io/netty/bootstrap/
  io/netty/channel/
  io/netty/channel/embedded/
  io/netty/channel/group/
  io/netty/channel/internal/
  io/netty/channel/local/
  io/netty/channel/nio/
  io/netty/channel/oio/
  io/netty/channel/pool/
  io/netty/channel/socket/
  io/netty/channel/socket/nio/
  io/netty/channel/socket/oio/
jar netty-transport-classes-epoll-4.2.16.Final.jar sha256:9f2b53210db9c8d24e787ed43f3896aaf30d686ed270c7afbb29ab6330c6aa23
  io/netty/channel/epoll/
jar netty-transport-classes-kqueue-4.2.16.Final.jar sha256:6599b495f69420cb240ab0a1aa60a19a2df3bc72791729170e0993727637a689
  io/netty/channel/kqueue/
jar netty-transport-native-epoll-4.2.16.Final-linux-aarch_64.jar sha256:212cc7d81390e31b580a1fb91b6c8d963b43e762ed072c555e2b09ad4476e928
jar netty-transport-native-epoll-4.2.16.Final-linux-x86_64.jar sha256:2e00548e731948881d0c73ee79d2ead759254e750929406a1d595484758f0267
jar netty-transport-native-kqueue-4.2.16.Final-osx-aarch_64.jar sha256:796c503f7a80217177bd315f6448263134ee0f9042627d5fd698c760bcf99c8c
jar netty-transport-native-kqueue-4.2.16.Final-osx-x86_64.jar sha256:05a09a4ab51f488f0c22f42ccce6c06935afbfac51173fae44170465aa072828
jar netty-transport-native-unix-common-4.2.16.Final.jar sha256:41ca8fe192083d17917be7ddcecded4da4fc1db1d1656d03d0bcb14e2f431155
  io/netty/channel/unix/
jar fastutil-8.5.18.jar sha256:9094ae67d01d0ad246f886f11ad557fc2e79c72cbf3feed83e1512a8ae90a74a
  it/unimi/dsi/fastutil/
  it/unimi/dsi/fastutil/booleans/
  it/unimi/dsi/fastutil/bytes/
  it/unimi/dsi/fastutil/chars/
  it/unimi/dsi/fastutil/doubles/
  it/unimi/dsi/fastutil/floats/
  it/unimi/dsi/fastutil/ints/
  it/unimi/dsi/fastutil/io/
  it/unimi/dsi/fastutil/longs/
  it/unimi/dsi/fastutil/objects/
  it/unimi/dsi/fastutil/shorts/
jar mixinextras-fabric-0.5.5.jar sha256:5da883dc4bfb16e4ceca3f16d8c4ad937bdfb1ce337ed5ba15472d4d81dd6242
  com/llamalad7/mixinextras/
  com/llamalad7/mixinextras/ap/
  com/llamalad7/mixinextras/ap/expressions/
  com/llamalad7/mixinextras/config/
  com/llamalad7/mixinextras/expression/
  com/llamalad7/mixinextras/expression/impl/
  com/llamalad7/mixinextras/expression/impl/ast/expressions/
  com/llamalad7/mixinextras/expression/impl/ast/identifiers/
  com/llamalad7/mixinextras/expression/impl/flow/
  com/llamalad7/mixinextras/expression/impl/flow/expansion/
  com/llamalad7/mixinextras/expression/impl/flow/postprocessing/
  com/llamalad7/mixinextras/expression/impl/flow/utils/
  com/llamalad7/mixinextras/expression/impl/point/
  com/llamalad7/mixinextras/expression/impl/pool/
  com/llamalad7/mixinextras/expression/impl/utils/
  com/llamalad7/mixinextras/expression/impl/wrapper/
  com/llamalad7/mixinextras/injector/
  com/llamalad7/mixinextras/injector/v2/
  com/llamalad7/mixinextras/injector/wrapmethod/
  com/llamalad7/mixinextras/injector/wrapoperation/
  com/llamalad7/mixinextras/lib/antlr/runtime/
  com/llamalad7/mixinextras/lib/antlr/runtime/atn/
  com/llamalad7/mixinextras/lib/antlr/runtime/dfa/
  com/llamalad7/mixinextras/lib/antlr/runtime/misc/
  com/llamalad7/mixinextras/lib/antlr/runtime/tree/
  com/llamalad7/mixinextras/lib/apache/commons/
  com/llamalad7/mixinextras/lib/apache/commons/builder/
  com/llamalad7/mixinextras/lib/apache/commons/mutable/
  com/llamalad7/mixinextras/lib/apache/commons/tuple/
  com/llamalad7/mixinextras/lib/grammar/expressions/
  com/llamalad7/mixinextras/lib/gson/
  com/llamalad7/mixinextras/lib/gson/annotations/
  com/llamalad7/mixinextras/lib/gson/internal/
  com/llamalad7/mixinextras/lib/gson/stream/
  com/llamalad7/mixinextras/lib/semver/
  com/llamalad7/mixinextras/lib/semver/expr/
  com/llamalad7/mixinextras/lib/semver/util/
  com/llamalad7/mixinextras/platform/fabric/
  com/llamalad7/mixinextras/service/
  com/llamalad7/mixinextras/sugar/
  com/llamalad7/mixinextras/sugar/impl/
  com/llamalad7/mixinextras/sugar/impl/handlers/
  com/llamalad7/mixinextras/sugar/impl/ref/
  com/llamalad7/mixinextras/sugar/impl/ref/generated/
  com/llamalad7/mixinextras/sugar/ref/
  com/llamalad7/mixinextras/transformer/
  com/llamalad7/mixinextras/utils/
  com/llamalad7/mixinextras/versions/
  com/llamalad7/mixinextras/wrapper/
  com/llamalad7/mixinextras/wrapper/factory/
jar jna-5.17.0.jar sha256:b3a9408e7c51e08ef0e3bfcc08f443f6ec0f6191ba8cd7c18d53d2b22e5bdbc0
  com/sun/jna/
  com/sun/jna/internal/
  com/sun/jna/ptr/
  com/sun/jna/win32/
jar jna-platform-5.17.0.jar sha256:b7e3d46c87bad2eb409b0e704916bcd81206168e357312dfddd0e253679cd9e0
  com/sun/jna/platform/
  com/sun/jna/platform/bsd/
  com/sun/jna/platform/dnd/
  com/sun/jna/platform/linux/
  com/sun/jna/platform/mac/
  com/sun/jna/platform/unix/
  com/sun/jna/platform/unix/aix/
  com/sun/jna/platform/unix/solaris/
  com/sun/jna/platform/win32/
  com/sun/jna/platform/win32/COM/
  com/sun/jna/platform/win32/COM/tlb/
  com/sun/jna/platform/win32/COM/tlb/imp/
  com/sun/jna/platform/win32/COM/util/
  com/sun/jna/platform/win32/COM/util/annotation/
  com/sun/jna/platform/wince/
jar jopt-simple-5.0.4.jar sha256:df26cc58f235f477db07f753ba5a3ab243ebe5789d9f89ecf68dd62ea9a66c28
  joptsimple/
  joptsimple/internal/
  joptsimple/util/
jar commons-lang3-3.20.0.jar sha256:69e5c9fa35da7a51a5fd2099dfe56a2d8d32cf233e2f6d770e796146440263f4
  org/apache/commons/lang3/
  org/apache/commons/lang3/arch/
  org/apache/commons/lang3/builder/
  org/apache/commons/lang3/compare/
  org/apache/commons/lang3/concurrent/
  org/apache/commons/lang3/concurrent/locks/
  org/apache/commons/lang3/event/
  org/apache/commons/lang3/exception/
  org/apache/commons/lang3/function/
  org/apache/commons/lang3/math/
  org/apache/commons/lang3/mutable/
  org/apache/commons/lang3/reflect/
  org/apache/commons/lang3/stream/
  org/apache/commons/lang3/text/
  org/apache/commons/lang3/text/translate/
  org/apache/commons/lang3/time/
  org/apache/commons/lang3/tuple/
  org/apache/commons/lang3/util/
jar log4j-api-2.26.0.jar sha256:820de7bbaf430eaf2e3e5ccb92f23e2085797c5ac4d4f7fc6c8b660fbefa1dbc
  org/apache/logging/log4j/
  org/apache/logging/log4j/internal/
  org/apache/logging/log4j/internal/annotation/
  org/apache/logging/log4j/internal/map/
  org/apache/logging/log4j/message/
  org/apache/logging/log4j/simple/
  org/apache/logging/log4j/simple/internal/
  org/apache/logging/log4j/spi/
  org/apache/logging/log4j/status/
  org/apache/logging/log4j/util/
  org/apache/logging/log4j/util/internal/
jar log4j-core-2.26.0.jar sha256:406bb3132c47a5d322e5c571feb0787ca84496469f346eb51f1ef2ee45499902
  org/apache/logging/log4j/core/
  org/apache/logging/log4j/core/appender/
  org/apache/logging/log4j/core/appender/db/
  org/apache/logging/log4j/core/appender/db/jdbc/
  org/apache/logging/log4j/core/appender/mom/
  org/apache/logging/log4j/core/appender/mom/jeromq/
  org/apache/logging/log4j/core/appender/mom/kafka/
  org/apache/logging/log4j/core/appender/nosql/
  org/apache/logging/log4j/core/appender/rewrite/
  org/apache/logging/log4j/core/appender/rolling/
  org/apache/logging/log4j/core/appender/rolling/action/
  org/apache/logging/log4j/core/appender/routing/
  org/apache/logging/log4j/core/async/
  org/apache/logging/log4j/core/config/
  org/apache/logging/log4j/core/config/arbiters/
  org/apache/logging/log4j/core/config/builder/api/
  org/apache/logging/log4j/core/config/builder/impl/
  org/apache/logging/log4j/core/config/composite/
  org/apache/logging/log4j/core/config/json/
  org/apache/logging/log4j/core/config/plugins/
  org/apache/logging/log4j/core/config/plugins/convert/
  org/apache/logging/log4j/core/config/plugins/processor/
  org/apache/logging/log4j/core/config/plugins/processor/internal/
  org/apache/logging/log4j/core/config/plugins/util/
  org/apache/logging/log4j/core/config/plugins/validation/
  org/apache/logging/log4j/core/config/plugins/validation/constraints/
  org/apache/logging/log4j/core/config/plugins/validation/validators/
  org/apache/logging/log4j/core/config/plugins/visitors/
  org/apache/logging/log4j/core/config/properties/
  org/apache/logging/log4j/core/config/status/
  org/apache/logging/log4j/core/config/xml/
  org/apache/logging/log4j/core/config/yaml/
  org/apache/logging/log4j/core/context/internal/
  org/apache/logging/log4j/core/filter/
  org/apache/logging/log4j/core/filter/mutable/
  org/apache/logging/log4j/core/impl/
  org/apache/logging/log4j/core/internal/annotation/
  org/apache/logging/log4j/core/jackson/
  org/apache/logging/log4j/core/jmx/
  org/apache/logging/log4j/core/jmx/internal/
  org/apache/logging/log4j/core/layout/
  org/apache/logging/log4j/core/layout/internal/
  org/apache/logging/log4j/core/lookup/
  org/apache/logging/log4j/core/message/
  org/apache/logging/log4j/core/net/
  org/apache/logging/log4j/core/net/ssl/
  org/apache/logging/log4j/core/osgi/
  org/apache/logging/log4j/core/parser/
  org/apache/logging/log4j/core/pattern/
  org/apache/logging/log4j/core/script/
  org/apache/logging/log4j/core/selector/
  org/apache/logging/log4j/core/time/
  org/apache/logging/log4j/core/time/internal/
  org/apache/logging/log4j/core/tools/
  org/apache/logging/log4j/core/tools/picocli/
  org/apache/logging/log4j/core/util/
  org/apache/logging/log4j/core/util/datetime/
  org/apache/logging/log4j/core/util/internal/
  org/apache/logging/log4j/core/util/internal/instant/
jar log4j-slf4j2-impl-2.26.0.jar sha256:cfc1bddbd39e684b698ae968291d8a3b3a55ee0ec2ef3d3ea5c2336a9e151598
  org/apache/logging/slf4j/
  org/apache/logging/slf4j/message/
jar joml-1.10.9.jar sha256:feca4db853371704338621c120acc5cc32300d8af635fa42414b6213301e216b
  org/joml/
  org/joml/experimental/
  org/joml/sampling/
jar jspecify-1.0.0.jar sha256:1fad6e6be7557781e4d33729d49ae1cdc8fdda6fe477bb0cc68ce351eafdfbab
  org/jspecify/annotations/
jar slf4j-api-2.0.17.jar sha256:7b751d952061954d5abfed7181c1f645d336091b679891591d63329c622eb832
  org/slf4j/
  org/slf4j/event/
  org/slf4j/helpers/
  org/slf4j/spi/
jar sponge-mixin-0.17.5+mixin.0.8.7.jar sha256:03f0065023bfc3045d71bfb99872451d9ad5a0800a5a0dac34ab8c7d5c134f5d
  org/spongepowered/asm/bridge/
  org/spongepowered/asm/launch/
  org/spongepowered/asm/launch/platform/
  org/spongepowered/asm/launch/platform/container/
  org/spongepowered/asm/lib/
  org/spongepowered/asm/lib/tree/
  org/spongepowered/asm/logging/
  org/spongepowered/asm/mixin/
  org/spongepowered/asm/mixin/connect/
  org/spongepowered/asm/mixin/extensibility/
  org/spongepowered/asm/mixin/gen/
  org/spongepowered/asm/mixin/gen/throwables/
  org/spongepowered/asm/mixin/injection/
  org/spongepowered/asm/mixin/injection/callback/
  org/spongepowered/asm/mixin/injection/code/
  org/spongepowered/asm/mixin/injection/invoke/
  org/spongepowered/asm/mixin/injection/invoke/arg/
  org/spongepowered/asm/mixin/injection/invoke/util/
  org/spongepowered/asm/mixin/injection/modify/
  org/spongepowered/asm/mixin/injection/points/
  org/spongepowered/asm/mixin/injection/selectors/
  org/spongepowered/asm/mixin/injection/selectors/dynamic/
  org/spongepowered/asm/mixin/injection/selectors/throwables/
  org/spongepowered/asm/mixin/injection/struct/
  org/spongepowered/asm/mixin/injection/throwables/
  org/spongepowered/asm/mixin/refmap/
  org/spongepowered/asm/mixin/struct/
  org/spongepowered/asm/mixin/throwables/
  org/spongepowered/asm/mixin/transformer/
  org/spongepowered/asm/mixin/transformer/debug/
  org/spongepowered/asm/mixin/transformer/ext/
  org/spongepowered/asm/mixin/transformer/ext/extensions/
  org/spongepowered/asm/mixin/transformer/meta/
  org/spongepowered/asm/mixin/transformer/struct/
  org/spongepowered/asm/mixin/transformer/throwables/
  org/spongepowered/asm/obfuscation/
  org/spongepowered/asm/obfuscation/mapping/
  org/spongepowered/asm/obfuscation/mapping/common/
  org/spongepowered/asm/obfuscation/mapping/mcp/
  org/spongepowered/asm/service/
  org/spongepowered/asm/service/modlauncher/
  org/spongepowered/asm/service/mojang/
  org/spongepowered/asm/transformers/
  org/spongepowered/asm/util/
  org/spongepowered/asm/util/asm/
  org/spongepowered/asm/util/logging/
  org/spongepowered/asm/util/perf/
  org/spongepowered/asm/util/throwables/
  org/spongepowered/include/com/google/common/base/
  org/spongepowered/include/com/google/common/collect/
  org/spongepowered/include/com/google/common/io/
  org/spongepowered/include/com/google/common/primitives/
  org/spongepowered/include/com/google/common/util/concurrent/
  org/spongepowered/include/com/google/gson/
  org/spongepowered/include/com/google/gson/annotations/
  org/spongepowered/include/com/google/gson/internal/
  org/spongepowered/include/com/google/gson/internal/bind/
  org/spongepowered/include/com/google/gson/reflect/
  org/spongepowered/include/com/google/gson/stream/
  org/spongepowered/tools/agent/
  org/spongepowered/tools/obfuscation/
  org/spongepowered/tools/obfuscation/ext/
  org/spongepowered/tools/obfuscation/fg3/
  org/spongepowered/tools/obfuscation/interfaces/
  org/spongepowered/tools/obfuscation/mapping/
  org/spongepowered/tools/obfuscation/mapping/common/
  org/spongepowered/tools/obfuscation/mapping/fg3/
  org/spongepowered/tools/obfuscation/mapping/mcp/
  org/spongepowered/tools/obfuscation/mcp/
  org/spongepowered/tools/obfuscation/mirror/
  org/spongepowered/tools/obfuscation/mirror/mapping/
  org/spongepowered/tools/obfuscation/service/
  org/spongepowered/tools/obfuscation/struct/
  org/spongepowered/tools/obfuscation/validation/
";

struct DeclaredJar {
    #[cfg_attr(not(test), expect(dead_code))]
    name: &'static str,
    sha256: &'static str,
    server_entries: bool,
    exact_dirs: Vec<&'static str>,
    prefixes: Vec<&'static str>,
}

fn parse_declared_server_classpath() -> Vec<DeclaredJar> {
    let mut jars = Vec::new();
    let mut current: Option<DeclaredJar> = None;
    for raw in SERVER_26_3_CLASSPATH.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = raw.strip_prefix("jar ") {
            if let Some(jar) = current.take() {
                jars.push(jar);
            }
            let (name, sha_part) = rest
                .split_once(" sha256:")
                .expect("valid jar line in server-26.3-classpath.txt");
            current = Some(DeclaredJar {
                name,
                sha256: sha_part,
                server_entries: false,
                exact_dirs: Vec::new(),
                prefixes: Vec::new(),
            });
        } else if let Some(jar) = current.as_mut() {
            if trimmed == "@server-26.3-entries.txt" {
                jar.server_entries = true;
            } else if let Some(prefix) = trimmed.strip_prefix("prefix ") {
                jar.prefixes.push(prefix);
            } else {
                jar.exact_dirs.push(trimmed);
            }
        }
    }
    if let Some(jar) = current {
        jars.push(jar);
    }
    jars
}

static DECLARED_SERVER_JARS: LazyLock<Vec<DeclaredJar>> =
    LazyLock::new(parse_declared_server_classpath);

struct ServerPackageIndex {
    check_server_entries: bool,
    exact_dirs: HashSet<&'static str>,
    prefixes: Vec<&'static str>,
}

impl ServerPackageIndex {
    fn from_missing_shas(present_shas: &HashSet<String>) -> Self {
        let mut check_server_entries = false;
        let mut exact_dirs = HashSet::new();
        let mut prefixes = Vec::new();
        for jar in DECLARED_SERVER_JARS.iter() {
            if present_shas.contains(jar.sha256) {
                continue;
            }
            if jar.server_entries {
                check_server_entries = true;
            }
            for &dir in &jar.exact_dirs {
                exact_dirs.insert(dir);
            }
            for &prefix in &jar.prefixes {
                prefixes.push(prefix);
            }
        }
        Self {
            check_server_entries,
            exact_dirs,
            prefixes,
        }
    }

    fn matches(&self, internal: &str) -> bool {
        if self.check_server_entries && crate::hotspot::loader::builtin_roots::server_class(internal) {
            return true;
        }
        if let Some(slash) = internal.rfind('/') {
            let dir = &internal[..=slash];
            if self.exact_dirs.contains(dir) {
                return true;
            }
        }
        self.prefixes
            .iter()
            .any(|prefix| internal.starts_with(prefix))
    }
}

static ALL_DECLARED_SERVER_INDEX: LazyLock<ServerPackageIndex> =
    LazyLock::new(|| ServerPackageIndex::from_missing_shas(&HashSet::new()));

static MISSING_SERVER_INDEX: Mutex<Option<ServerPackageIndex>> = Mutex::new(None);

/// Record the SHA-256 digests of every jar on this launch's `--cp`, so B5's absent-class check
/// knows exactly which declared 26.3 server classpath jars are missing from Decaf's launch.
pub(crate) fn configure_launch_classpath(cp: &str) {
    let mut present = HashSet::new();
    for path in std::env::split_paths(cp) {
        if !path.is_file() {
            continue;
        }
        if let Ok(mut file) = std::fs::File::open(&path) {
            let mut hasher = Sha256::new();
            if std::io::copy(&mut file, &mut hasher).is_ok() {
                present.insert(format!("{:x}", hasher.finalize()));
            }
        }
    }
    let index = ServerPackageIndex::from_missing_shas(&present);
    *MISSING_SERVER_INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(index);
}

/// Whether `internal` (slash form) is provided by a jar in the real 26.3 server's declared
/// classpath that is absent from this launch's `--cp` (B5).
pub(crate) fn is_missing_server_classpath_class(internal: &str) -> bool {
    let guard = MISSING_SERVER_INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(index) => index.matches(internal),
        None => ALL_DECLARED_SERVER_INDEX.matches(internal),
    }
}

/// Whether `internal` (slash form) is provided by ANY jar in the real 26.3 server's declared
/// classpath (used for `Weaving.ABSENT` Mixin target detection).
pub(crate) fn is_declared_server_classpath_class(internal: &str) -> bool {
    ALL_DECLARED_SERVER_INDEX.matches(internal)
}

/// What the bootstrap pass left in the host, read right after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BootstrapPass {
    registrations: usize,
    /// It changed nothing of the files but the root's mark.
    only_root_mark: bool,
}

impl BootstrapPass {
    pub(crate) fn of(host: &StdHost, change: &FilesChange) -> Self {
        Self {
            registrations: host.registrations().len(),
            only_root_mark: change.other_rows == 0
                && change
                    .paths
                    .iter()
                    .all(|(path, what)| path == "/" && *what == "path_unknown"),
        }
    }
}

/// Whether the effects wait, and what became of them.
#[derive(Default)]
pub(super) struct Hold {
    active: bool,
    /// Knows of every refusal, those included that never reach the backend.
    ledger: Option<Arc<Mutex<SessionLedger>>>,
    /// What was counted before the loader opened, by member, and the total last looked at.
    before: BTreeMap<String, usize>,
    looked_at: usize,
    not_held: Option<String>,
    released_by: Option<String>,
    /// What was counted while the effects waited, for the report.
    counted: BTreeMap<String, usize>,
    /// The mods' code that runs while Mixins are applied, or `None` when that is not known.
    application: Option<Vec<MethodRef>>,
    /// Real Fabric cannot have run it yet for a class that Decaf did not weave.
    application_waits: bool,
    /// First routed game or Fabric API call seen, even after the file hold has ended.
    game_called: Option<String>,
}

impl Hold {
    /// What the mods' code inside the game's bootstrap is counted under (`bootstrap_window.rs`). It
    /// did not run, so its count is no use of the game.
    pub(super) fn counted_unrun(&mut self, key: String) {
        *self.before.entry(key).or_default() += 1;
        self.looked_at += 1;
    }
}

/// Whether code of `owner` is, or may start, the game's: anything but the JDK's and the Loader's.
pub(crate) fn game_owner(owner: &str) -> bool {
    ![
        "java/",
        "javax/",
        "jdk/",
        "sun/",
        "net/fabricmc/loader/",
        "net/fabricmc/api/",
    ]
    .iter()
    .any(|own| owner.starts_with(own))
}

/// Java answered a lookup of `internal`, a class it did not initialize where the JDK would have.
/// Inverted: any class not proven to be JDK or Fabric Loader records `BY_NAME`.
pub(crate) fn initialized_by_name(internal: &str) {
    initialized_by_name_loader(internal, game_owner(internal));
}

/// Like [`initialized_by_name`], but decides JDK vs non-JDK by the defining `ClassLoader`
/// (`non_platform == true` when the class was NOT defined by bootstrap or `PlatformClassLoader`),
/// so `--cp` classes named `jdk/*`, `javax/*`, or `sun/*` cannot bypass `BY_NAME` by name (B2).
pub(crate) fn initialized_by_name_loader(internal: &str, non_platform: bool) {
    if !non_platform {
        return;
    }
    let facts = super::active_facts();
    if !crate::hotspot::game_init_trace::is_proven_inert(internal, facts.as_deref()) {
        let what = format!("a lookup of {internal} by name");
        let mut first = BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        first.get_or_insert_with(|| what.clone());
        drop(first);
        real_launch_sign(Sign::Differs as i32, what);
    }
}

/// Whether what was not run of the counted member `key` (`owner#name` and descriptor) can use no
/// game class:
///
/// - JDK members that run no caller's code (`io_epoch::file_inert_tier`);
/// - a class that no jar holds, or one a plugin only asked for: a load at most;
/// - reads of a class file or a resource, and of a class's annotations;
/// - a delayed task. Its body runs in Decaf too, and what it does is seen there;
/// - `Properties.store`. It ran, into a stand-in stream (sandbox.md, "Properties.store"), or its
///   count has made the root unknown by itself.
fn uses_no_game_code(key: &str) -> bool {
    let Some((owner, rest)) = key.split_once('#') else {
        return false;
    };
    let name = rest.split('(').next().unwrap_or(rest);
    if name == "<load>" {
        return true;
    }
    matches!(
        (owner, name),
        ("hotspot", "scheduled delayed/periodic task")
            | (
                "org/spongepowered/asm/service/IClassBytecodeProvider",
                "getClassNode"
            )
            | (
                "java/lang/Class" | "java/lang/ClassLoader",
                "getResource"
                    | "getResources"
                    | "getResourceAsStream"
                    | "getSystemResource"
                    | "getSystemResources"
                    | "getSystemResourceAsStream"
            )
            | ("java/lang/Class", "isAnnotationPresent")
            | ("java/util/Properties", "store")
    ) || crate::runtime::counted_without_caller_code(key)
}

/// Whether the counted member `key` only lists members of a class. That initializes none (JVMS 5.5)
/// and runs no code of a mod. It can still show that the loader is not Knot's, so the files do not
/// wait for it ([`uses_no_game_code`]).
fn reads_members(key: &str) -> bool {
    let name = key
        .strip_prefix("java/lang/Class#get")
        .and_then(|rest| rest.split('(').next());
    name.is_some_and(|name| {
        let name = name.strip_prefix("Declared").unwrap_or(name);
        matches!(
            name.strip_suffix('s').unwrap_or(name),
            "Field" | "Method" | "Constructor"
        )
    })
}

impl State {
    /// Before the loader opens: what is counted from here on may stand for a use of the game.
    pub(crate) fn begin_bootstrap_hold(&mut self) {
        *signs() = [None, None, None, None, None, None];
        *BY_NAME.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let host = self.backend.host();
        let before = host.unknown_host_calls().into_iter().collect();
        let looked_at = host.unknown_host_call_count();
        self.backend.hold = Hold {
            ledger: Some(Arc::clone(&self.ledger)),
            before,
            looked_at,
            ..Hold::default()
        };
    }
}

impl Backend {
    /// The mods' code that runs while Mixins are applied, as Java read it after the selection
    /// (`owner#name` and descriptor). A row that is no member stands for code nobody could read.
    pub(crate) fn set_application_code(&mut self, rows: &[String]) {
        self.hold.application = rows
            .iter()
            .map(|row| {
                let (owner, rest) = row.split_once('#')?;
                let at = rest.find('(')?;
                Some(MethodRef {
                    owner: owner.into(),
                    name: rest[..at].into(),
                    descriptor: rest[at..].into(),
                })
            })
            .collect();
    }

    /// Mixin's selection is over (`selected`: without an error). Apply the pass's two file
    /// effects, or let them wait (module docs).
    pub(crate) fn settle_bootstrap_effects(&mut self, pass: BootstrapPass, selected: bool) {
        self.hold.application_waits =
            !matches!(&self.hold.application, Some(code) if code.is_empty());
        let used = self.game_use();
        self.hold.not_held = self.not_held(pass, selected).or_else(|| used.clone());
        self.hold.active = self.hold.not_held.is_none();
        if !self.hold.active {
            self.apply_bootstrap_effects();
        }
        if let Some(why) = used {
            self.release_bootstrap_effects(&why);
        }
    }

    fn not_held(&mut self, pass: BootstrapPass, selected: bool) -> Option<String> {
        if !selected {
            return Some("Mixin's selection failed".into());
        }
        if self.session().enter().file_epoch().0 {
            return Some("the game folder was unknown already".into());
        }
        if !pass.only_root_mark {
            return Some("the bootstrap pass changed files".into());
        }
        if self.host().registrations().len() != pass.registrations {
            return Some("something was registered during selection".into());
        }
        None
    }

    /// Whether mods have code that runs while Mixins are applied, or whether that is not known.
    fn has_application_code(&self) -> bool {
        !matches!(&self.hold.application, Some(code) if code.is_empty())
    }

    /// The first sign that game code may have run, if any (module docs).
    pub(super) fn game_use(&mut self) -> Option<String> {
        let [
            load,
            differs,
            library,
            late_load,
            late_config,
            _exact_outside,
        ] = &*signs();
        // Without such code a load runs nothing.
        let load = load.as_ref().filter(|_| self.hold.application_waits);
        if let Some(sign) = differs
            .as_ref()
            .or(library.as_ref())
            .or(late_config.as_ref())
            .or(late_load.as_ref())
            .or(load)
        {
            return Some(sign.clone());
        }
        self.initialized(uses_no_game_code, false)
    }

    /// Fail-closed check for `exact_returns`: any sign (absent real server class / loader shape
    /// `Sign::Differs`, library Mixin, late config, late load, shim load with application code,
    /// mod access to non-inert parent class / finalizer `Sign::ExactOutside`), lookup by name,
    /// routed game call, refusal, counted call, or ANY class outside `{JDK, mod's own class,
    /// verified proven-inert}` loaded/initialized via JVMTI.
    pub(super) fn game_ran(&mut self) -> Option<String> {
        let [
            load,
            differs,
            library,
            late_load,
            late_config,
            exact_outside,
        ] = &*signs();
        let load = load.as_ref().filter(|_| self.has_application_code());
        if let Some(sign) = differs
            .as_ref()
            .or(library.as_ref())
            .or(late_config.as_ref())
            .or(late_load.as_ref())
            .or(load)
            .or(exact_outside.as_ref())
        {
            return Some(sign.clone());
        }
        self.initialized(|key| uses_no_game_code(key) || reads_members(key), true)
    }

    /// `harmless` says which counted calls surely initialized no game class.
    /// `fail_closed_classes`: when true (`game_ran`), uses the inverted JVMTI classifier
    /// (`game_init_trace::exact_class_outside`).
    fn initialized(
        &mut self,
        harmless: fn(&str) -> bool,
        fail_closed_classes: bool,
    ) -> Option<String> {
        let by_name = BY_NAME.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if by_name.is_some() {
            return by_name;
        }
        if let Some(called) = &self.hold.game_called {
            return Some(called.clone());
        }
        if let Some(ledger) = &self.hold.ledger
            && ledger.lock().unwrap_or_else(|e| e.into_inner()).refused
        {
            return Some("a refused call".into());
        }
        let total = self.host().unknown_host_call_count();
        if total != self.hold.looked_at {
            self.hold.looked_at = total;
            for (key, count) in self.host().unknown_host_calls() {
                let before = self.hold.before.get(&key).copied().unwrap_or(0);
                if count > before {
                    self.hold.counted.insert(key, count - before);
                }
            }
        }
        if let Some(key) = self.hold.counted.keys().find(|key| !harmless(key)) {
            return Some(format!("a counted call of {key}"));
        }
        let vm = super::BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
        // Without a JVM no Java runs.
        let vm = vm.as_ref()?;
        match vm.get_env() {
            Ok(mut env) => {
                if fail_closed_classes {
                    crate::hotspot::game_init_trace::exact_class_outside(&mut env, &self.facts)
                } else {
                    crate::hotspot::game_init_trace::game_use(&mut env, &self.facts)
                }
            }
            Err(why) => Some(format!("initialized classes unread: {why}")),
        }
    }

    /// Before a routed member runs or is answered.
    pub(super) fn use_game(&mut self, owner: &str, name: &str) {
        if game_owner(owner) {
            let why = format!("a call of {owner}#{name}");
            self.hold.game_called.get_or_insert_with(|| why.clone());
            if self.waits() {
                self.release_bootstrap_effects(&why);
            }
        }
    }

    /// Whether dispatching a member of `owner` can observe no file and use no game class, so that
    /// nothing need be asked. Only the Loader's members and its collections get this far.
    pub(super) fn bootstrap_effects_wait_for(&self, owner: &str) -> bool {
        self.waits()
            && ["net/fabricmc/loader/", "net/fabricmc/api/", "java/util/"]
                .iter()
                .any(|own| owner.starts_with(own))
    }

    fn waits(&self) -> bool {
        self.hold.active || self.hold.application_waits
    }

    /// Before a file decision: whether the pass's effects still wait.
    pub(super) fn bootstrap_effects_wait(&mut self) -> bool {
        if self.waits()
            && let Some(why) = self.game_use()
        {
            self.release_bootstrap_effects(&why);
        }
        self.hold.active
    }

    /// Apply what waits, if anything does.
    pub(crate) fn release_bootstrap_effects(&mut self, why: &str) {
        if !self.waits() {
            return;
        }
        self.hold.released_by = Some(why.to_owned());
        if std::mem::take(&mut self.hold.active) {
            self.apply_bootstrap_effects();
        }
        if std::mem::take(&mut self.hold.application_waits) && self.session.is_some() {
            let code = self.hold.application.as_ref().and_then(|code| code.first());
            let code = code.cloned().unwrap_or_else(|| MethodRef {
                owner: "org/spongepowered/asm/mixin/transformer/ext/Extensions".into(),
                name: "preApply".into(),
                descriptor: "()V".into(),
            });
            self.session()
                .enter()
                .note_counted_call(&code, OperandTier::Other);
        }
    }

    fn apply_bootstrap_effects(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let mut context = session.enter();
        context.apply_deferred_file_epoch();
        context.account_pending_registration_effects();
    }

    /// The report's `fabric_bootstrap_hold`.
    pub(crate) fn bootstrap_hold_report(&self) -> Value {
        let hold = &self.hold;
        json!({
            "held": hold.not_held.is_none(),
            "not_held": hold.not_held,
            "released_by": hold.released_by,
            "counted_before_release": hold.counted,
            "application_code": hold.application.as_ref().map(|code| {
                code.iter()
                    .map(|m| format!("{}#{}{}", m.owner, m.name, m.descriptor))
                    .collect::<Vec<_>>()
            }),
        })
    }
}
