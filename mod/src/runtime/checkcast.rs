//! `checkcast` to a class the runtime holds (the jar's own or a linked
//! library's), checked against the class hierarchy it knows.
//!
//! The interpreter used to keep every reference unchanged, so
//! `(Impl) (Object) "str"` passed and the next call ran `Impl`'s body on a
//! string, where the JVM throws `ClassCastException` (JVMS §6.5 `checkcast`).
//! Now the cast has three outcomes:
//!
//! - **passes**: `null`, or a value whose class the runtime can follow to the
//!   target;
//! - **throws** a catchable `java/lang/ClassCastException`: a value that cannot
//!   be the target (a jar object of an unrelated jar class, a boxed number,
//!   a collection, an optional, a JDK enum ...);
//! - **counted**: a value whose class the runtime cannot follow (a game
//!   object, which a Mixin may make implement a jar interface; an opaque host
//!   marker; a string the untyped runtime cannot tell from a marker). The cast
//!   goes to the host as the call `Target#<checkcast>(Object)`, so it is
//!   counted like an unmodelled call (and refused by a strict host) instead of
//!   passing silently.
//!
//! Named departures:
//! - a bare jar class name (how `ServiceLoader` hands out a jar provider) is
//!   read as an instance of that class, as `instanceof` already reads it; a
//!   `Class` object of the same name is not told apart;
//! - the exception message names a jar's or the game's class as in the
//!   unnamed module of loader `app` (a plain `java -cp` run): in the game its
//!   loader is Knot's, whose name carries an identity hash no run can know;
//! - a lambda cast to a type its class does not implement throws a counted
//!   `ClassCastException`: Java's message names the lambda's hidden class
//!   (`Demo$$Lambda/0x…`), which no run reproduces (`callback_marker.rs`).

use super::*;
use crate::runtime::hotspot_api::blocks::selected::{LaunchClasses, LaunchType, MixinInterfaces};

/// What the runtime knows about `value instanceof target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Yes,
    No,
    Unknown,
}

impl Verdict {
    /// Independent paths to a supertype. One certain path settles the
    /// question even when another goes through an uncertain Mixin.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Yes, _) | (_, Self::Yes) => Self::Yes,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            _ => Self::No,
        }
    }
}

/// Local to one target and one question. A launch can replace its decisions
/// or become pending without changing the interpreter's class files.
type InterfaceWalk = BTreeMap<String, Option<Verdict>>;

const ACC_INTERFACE: u16 = 0x0200;
const ACC_ABSTRACT: u16 = 0x0400;

/// 26.3's `MobCategory` implements this one interface, and NeoForge's patch
/// adds the second (`facts/fabric.txt`, `facts/neoforge.txt`). Neither
/// interface extends another.
const STRING_REPRESENTABLE: &str = "net/minecraft/util/StringRepresentable";
const EXTENSIBLE_ENUM: &str = "net/neoforged/fml/common/asm/enumextension/IExtensibleEnum";

/// What a cast is when a host handle decides it (`Runtime::host_cast`).
pub(crate) enum HostCast {
    Fits,
    /// A `ClassCastException`: the value's exact class (internal name).
    Throws(String),
    /// The value cannot be the class, or its class is not known exactly
    /// (a collection whose JDK class the host does not track, a game
    /// object): counted.
    Unknown,
    /// Provably not the class, but the value's exact class (which the
    /// exception's message names) is unknown: counted, and still a
    /// `ClassCastException`. Passing the cast would hand the jar a typed lie.
    FailsCounted,
}

/// The system modules Java 25's boot layer defines to the platform and the
/// application class loaders (`Module.getClassLoader().getName()`); every
/// other system module is the bootstrap loader's.
const PLATFORM_MODULES: &[&str] = &[
    "java.compiler",
    "java.net.http",
    "java.scripting",
    "java.se",
    "java.security.jgss",
    "java.smartcardio",
    "java.sql",
    "java.sql.rowset",
    "java.transaction.xa",
    "java.xml.crypto",
    "jdk.accessibility",
    "jdk.charsets",
    "jdk.crypto.cryptoki",
    "jdk.dynalink",
    "jdk.graal.compiler",
    "jdk.graal.compiler.management",
    "jdk.httpserver",
    "jdk.jsobject",
    "jdk.localedata",
    "jdk.naming.dns",
    "jdk.security.auth",
    "jdk.security.jgss",
    "jdk.xml.dom",
    "jdk.zipfs",
];
const APP_MODULES: &[&str] = &[
    "jdk.attach",
    "jdk.compiler",
    "jdk.crypto.ec",
    "jdk.editpad",
    "jdk.hotspot.agent",
    "jdk.internal.ed",
    "jdk.internal.jvmstat",
    "jdk.internal.le",
    "jdk.internal.md",
    "jdk.internal.opt",
    "jdk.jartool",
    "jdk.javadoc",
    "jdk.jcmd",
    "jdk.jconsole",
    "jdk.jdeps",
    "jdk.jdi",
    "jdk.jdwp.agent",
    "jdk.jlink",
    "jdk.jpackage",
    "jdk.jshell",
    "jdk.jstatd",
    "jdk.unsupported.desktop",
];

/// Where the JVM says class `class` lives, as a cast message names it: its
/// module (`module java.base`, or `unnamed module` for a jar's or the game's
/// class) and its loader's name. An array class lives where its element
/// class does; a primitive array in `java.base`. A jar's class is the
/// application loader's, as in a plain `java -cp` run: in the game a mod's
/// loader is Knot's, whose name carries an identity hash no run can know.
fn module_and_loader(class: &str) -> (String, &'static str) {
    let element = class.trim_start_matches('[');
    let element = match element.strip_prefix('L').and_then(|e| e.strip_suffix(';')) {
        Some(element) => element,
        None if element.len() < class.len() => "java/lang/Object",
        None => element,
    };
    match crate::runtime::jdk_closure::module_of(element) {
        Some(module) if PLATFORM_MODULES.contains(&module) => {
            (format!("module {module}"), "platform")
        }
        Some(module) if APP_MODULES.contains(&module) => (format!("module {module}"), "app"),
        Some(module) => (format!("module {module}"), "bootstrap"),
        None => ("unnamed module".to_owned(), "app"),
    }
}

/// The `ClassCastException` of a cast that fails where the runtime does not
/// know the value's exact class: the cast is counted by the caller, and the
/// message, which in Java names that class first, names only the target
/// (never a marker).
pub(crate) fn cast_failed_counted(target: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/ClassCastException".into(),
        message: Some(format!(
            "cannot be cast to class {}",
            target.replace('/', ".")
        )),
        frame: None,
    }
}

/// The `ClassCastException` `checkcast target` throws for an object of
/// `runtime_class` (internal names), with the JVM's message
/// (`SharedRuntime::generate_class_cast_message`): both classes, then where
/// each lives ([`module_and_loader`]), once when they share it.
pub(crate) fn class_cast_exception(runtime_class: &str, target: &str) -> NativeError {
    let (from, to) = (runtime_class.replace('/', "."), target.replace('/', "."));
    let (from_module, from_loader) = module_and_loader(runtime_class);
    let (to_module, to_loader) = module_and_loader(target);
    let message = if (&from_module, from_loader) == (&to_module, to_loader) {
        format!(
            "class {from} cannot be cast to class {to} ({from} and {to} are in {from_module} of loader '{from_loader}')"
        )
    } else {
        format!(
            "class {from} cannot be cast to class {to} ({from} is in {from_module} of loader '{from_loader}'; {to} is in {to_module} of loader '{to_loader}')"
        )
    };
    NativeError::UncaughtException {
        class: "java/lang/ClassCastException".into(),
        message: Some(message),
        frame: None,
    }
}

/// The class file's own access flags, parsed once with the class file.
/// `None` for a class built in memory without bytes.
pub(super) fn class_access(file: &ClassFile) -> Option<u16> {
    file.access_flags()
}

impl<H: Host> Runtime<'_, H> {
    /// Run `checkcast target` on `value`: `Ok` when the cast passes (or was
    /// counted), the `ClassCastException` when it cannot.
    pub(super) fn checkcast(&mut self, value: &Value, target: &str) -> Result<(), NativeError> {
        crate::runtime::refuse_unknown_value(value)?;
        if *value == Value::Ref(None) {
            return Ok(());
        }
        if matches!(value, Value::Host(handle) if handle.kind() == HostKind::ShapeProbe) {
            return self.count_cast(value, target);
        }
        if target == "java/lang/Object" {
            return Ok(());
        }
        if let Some(verdict) = self
            .collection_instance_of(value, target)
            .or_else(|| self.menu_object_instance_of(value, target))
        {
            return match verdict {
                Some(true) => Ok(()),
                Some(false) => Err(class_cast_exception(
                    crate::runtime::jar_object::object_class(value).unwrap_or_default(),
                    target,
                )),
                None => self.count_cast(value, target),
            };
        }
        if let Value::Ref(Some(marker)) = value
            && crate::runtime::value_class::string_shape(marker) == crate::runtime::value_class::Shape::Undecidable
            && crate::runtime::value_class::STRING_TYPES.contains(&target)
        {
            return self.count_cast(value, target);
        }
        // A `String` spelling an object's key is a `String`, certainly: no
        // other value is that text (`jar_object.rs`).
        if let Value::Ref(Some(text)) = value
            && crate::runtime::jar_object::spells_key(value)
        {
            if crate::runtime::value_class::string_instance_of(text, target) {
                return Ok(());
            }
            return Err(class_cast_exception("java/lang/String", target));
        }
        // A reference's text cast to `Class` or a reflective `Type` shape: no
        // text is either (classes and types are handles, `host_class.rs`,
        // `host_reflect_type.rs`). A plain string, however it is spelled
        // (`"int"`, `"java/lang/String"`), throws Java's CCE (#156 P13c); a
        // host marker is counted (the exception's class is not known).
        if let Value::Ref(Some(text)) = value
            && matches!(
                target,
                "java/lang/Class"
                    | "java/lang/reflect/ParameterizedType"
                    | "java/lang/reflect/TypeVariable"
                    | "java/lang/reflect/WildcardType"
                    | "java/lang/reflect/GenericArrayType"
                    | "java/lang/reflect/Type"
            )
        {
            if crate::runtime::value_class::is_plain_string(text) {
                return Err(class_cast_exception("java/lang/String", target));
            }
            return self.count_cast(value, target);
        }
        // A Gson tree value, or a `LinkedTreeMap` in either form the model makes (a tree
        // object, or the map a `fromJson` read hands back): the class's whole hierarchy is
        // `gson_tree`'s table, so the cast is exact either way. It is decided from the
        // class, never from the value's form: `(Map) gson.fromJson(json, Map.class)` holds.
        if let Some(class) = crate::runtime::jar_object::object_class(value)
            && (crate::runtime::gson_tree::is_tree(value) || class == crate::runtime::gson_tree::TREE_MAP)
        {
            if crate::runtime::gson_tree::class_instance_of(class, target) {
                return Ok(());
            }
            return Err(class_cast_exception(class, target));
        }
        // A fastutil primitive entry is a host map-entry handle. Its exact map family
        // determines whether the jar entry interface cast passes.
        if let Some(instance) = self.host.map_entry_is_instance_of(value, target) {
            if instance {
                return Ok(());
            }
            self.count_cast(value, target)?;
            return Err(cast_failed_counted(target));
        }
        // A host handle is its kind's class, and only a handle is one of a
        // handle kind's classes (`host_ref.rs`): `(String) Optional.empty()`
        // and `(Optional<?>) "text"` throw.
        match self.host_cast(value, target) {
            Some(HostCast::Fits) => return Ok(()),
            Some(HostCast::Throws(runtime_class)) => {
                return Err(class_cast_exception(&runtime_class, target));
            }
            Some(HostCast::Unknown) => return self.count_cast(value, target),
            Some(HostCast::FailsCounted) => {
                self.count_cast(value, target)?;
                return Err(cast_failed_counted(target));
            }
            None => {}
        }
        // A JDK throwable target and a throwable value: the JDK hierarchy
        // decides (`jar_throwables.rs`).
        if let Some((fits, runtime_class)) = self.throwable_cast(value, target) {
            if fits {
                return Ok(());
            }
            return Err(class_cast_exception(&runtime_class, target));
        }
        // A live stream is a pipeline stage of its stream interface: a cast to
        // that interface, `BaseStream` or `AutoCloseable` passes; any other
        // fails, naming a stage class the runtime does not model (counted,
        // and never passed: its marker would become a jar `String`).
        if let Value::Ref(Some(text)) = value
            && self.is_live_stream(text)
        {
            if self.live_stream_instance_of(text, target) == Some(true) {
                return Ok(());
            }
            self.count_cast(value, target)?;
            return Err(cast_failed_counted(target));
        }
        // A plain `String`, or a `stream/...` text that is no live stream (a
        // jar `String` spelled like one), is never a stream: Java's CCE.
        if crate::runtime::stream_pipeline::is_stream_interface(target)
            && let Value::Ref(Some(text)) = value
            && (crate::runtime::value_class::is_plain_string(text)
                || (text.starts_with("stream/") && !self.is_live_stream(text)))
        {
            return Err(class_cast_exception("java/lang/String", target));
        }
        // An object of a JDK class (`new ThreadPoolExecutor(..)`) cast to a
        // JDK type: Java 25's table decides; a class outside it is counted,
        // never a silent pass.
        if let Some(verdict) = self.jdk_object_instance_of(value, target) {
            return match verdict {
                Some(true) => Ok(()),
                Some(false) => Err(class_cast_exception(
                    crate::runtime::jar_object::object_class(value).unwrap_or_default(),
                    target,
                )),
                None => self.count_cast(value, target),
            };
        }
        // A jar object (or jar enum constant) cast to a JDK type or an array
        // (#242): its class chain decides, the held class files up to the
        // class it leaves the jar at and Java 25's table above, as the JVM's
        // `checkcast` does. A chain that leaves through a class the runtime
        // does not hold, or a Mixin that could add the interface, is counted.
        // So is the host's `MobCategory` cast to any type no jar holds: the
        // fallback below would pass it to another game type unasked.
        if (target.starts_with('[')
            || crate::runtime::jdk_closure::in_jdk_package(target)
            || self.is_mob_category(value))
            && self.class(target).is_none()
            && let Some(class) = self.cast_object_class(value)
        {
            let verdict = if target.starts_with('[') {
                // A jar class is never an array class.
                Verdict::No
            } else {
                let is_interface =
                    host_ref::ClassHierarchy::is_interface(&host_ref::JdkHierarchy, target);
                self.hierarchy_verdict(&class, target, is_interface)
            };
            return match verdict {
                Verdict::Yes => Ok(()),
                Verdict::No => Err(class_cast_exception(&class, target)),
                Verdict::Unknown => self.count_cast(value, target),
            };
        }
        let Some(target_file) = self.class(target) else {
            // A Fabric API interface can be known only to the proof. Check
            // held objects without exposing the interface to dispatch.
            let launch_type = self.launch_type(target).is_some();
            if (launch_type || target.starts_with("net/fabricmc/fabric/"))
                && let Some(class) = self.cast_object_class(value)
            {
                match self.hierarchy_verdict(&class, target, None) {
                    Verdict::Yes => return Ok(()),
                    Verdict::No
                        if launch_type || self.linked.platform_interface(target).is_some() =>
                    {
                        return Err(class_cast_exception(&class, target));
                    }
                    Verdict::Unknown => return self.count_cast(value, target),
                    Verdict::No => {} // Keep the host fallback for other platform types.
                }
            }

            // A plain `String` (`"hcoll:java/util/ArrayList#neutral0"`) cast
            // to a JDK type: `String` is final and its supertypes
            // are known, so Java's answer is exact (#208 review, #167). A
            // `Class` is a handle (#156 P13c): `"int"` or a held class's name
            // is that `String`.
            // The game's objects are handles or `game/`/`client/` markers,
            // never plain text, and so are Brigadier's (`host_brigadier.rs`):
            // a cast of a `String` to one of their classes is as exact, but
            // for a text shaped like a class name, which the host answers for
            // an object it does not model (`net/minecraft/core/Registry`).
            // A client class every object of which is a handle (#156 P16d,
            // `game_object::handle_only_class`) is never text, a class-name
            // text included.
            if let Value::Ref(Some(text)) = value
                && crate::runtime::value_class::is_plain_string(text)
                && (crate::runtime::jdk_closure::in_jdk_package(target)
                    || crate::runtime::game_object::handle_only_class(target)
                    || ((target.starts_with("net/minecraft/")
                        || target.starts_with("com/mojang/brigadier/"))
                        && !crate::runtime::value_class::class_name_shaped(text)))
            {
                if crate::runtime::value_class::string_instance_of(text, target) {
                    return Ok(());
                }
                return Err(class_cast_exception("java/lang/String", target));
            }
            // A library class (no class file here), or a game class and a
            // class-name text: the host still answers some of their objects
            // as plain-looking text (Fabric Loader's
            // `SemanticVersion`, a class name in jankson: ff926cd7), so a plain
            // `String` cast to one is counted, never a silent pass nor a throw
            // (#167).
            if let Value::Ref(Some(text)) = value
                && crate::runtime::value_class::is_plain_string(text)
                && !crate::runtime::value_class::STRING_TYPES.contains(&target)
            {
                return self.count_cast(value, target);
            }
            return Ok(());
        };
        let target_is_interface =
            class_access(target_file).map(|access| access & ACC_INTERFACE != 0);
        let (verdict, runtime_class) = self.cast_verdict(value, target, target_is_interface);
        match verdict {
            Verdict::Yes => Ok(()),
            // A stream's class is a pipeline stage's own, which the
            // exception's message would name: counted, its marker never shown.
            Verdict::No if expect_ref(value).is_some_and(|marker| self.is_live_stream(marker)) => {
                self.count_cast(value, target)
            }
            Verdict::No => Err(class_cast_exception(
                runtime_class.as_deref().unwrap_or("java/lang/Object"),
                target,
            )),
            Verdict::Unknown => self.count_cast(value, target),
        }
    }

    /// A cast the runtime cannot decide: the host's `Target#<checkcast>`,
    /// counted like an unmodelled call (and refused by a strict host).
    pub(super) fn count_cast(&mut self, value: &Value, target: &str) -> Result<(), NativeError> {
        let cast = MethodRef {
            owner: target.to_owned(),
            name: "<checkcast>".into(),
            // An array class is already a descriptor (`[I`).
            descriptor: if target.starts_with('[') {
                format!("(Ljava/lang/Object;){target}")
            } else {
                format!("(Ljava/lang/Object;)L{target};")
            },
        };
        self.host
            .invoke(&cast, std::slice::from_ref(value))
            .map(|_| ())
    }

    /// `value instanceof target` for an object of a JDK class the run does not
    /// hold (`new StringBuilder()`, `new ThreadPoolExecutor(..)`) against a JDK
    /// type, from Java 25's table (`jdk_closure.rs`): `Some(None)` when the
    /// class is outside it (the caller counts), `None` for any other value or
    /// target.
    pub(crate) fn jdk_object_instance_of(
        &self,
        value: &Value,
        target: &str,
    ) -> Option<Option<bool>> {
        let class = crate::runtime::jar_object::object_class(value)?;
        let jdk = crate::runtime::jdk_closure::in_jdk_package;
        (self.class(class).is_none() && self.class(target).is_none() && jdk(class) && jdk(target))
            .then(|| host_ref::ClassHierarchy::is_instance(&host_ref::JdkHierarchy, class, target))
    }

    /// `checkcast target` (and `Class.cast`) where a host handle decides it:
    /// a handle by its kind's row (`HostRef::instance_of`), or any value cast
    /// to a handle kind's class. Those classes are final and only handles
    /// are their objects, so every other non-null value throws, naming its
    /// class where the runtime knows it exactly. `None` when no handle is
    /// involved.
    pub(crate) fn host_cast(&self, value: &Value, target: &str) -> Option<HostCast> {
        // An object casts by its class's chain, as below (`jar_object.rs`).
        if let Value::Host(handle) = value
            && !crate::runtime::jar_object::is_object_handle(handle)
        {
            return Some(match handle.instance_of(target, self) {
                Some(true) => HostCast::Fits,
                // The exception names the exact class: unknown, counted.
                Some(false) => match handle.class() {
                    Some(class) => HostCast::Throws(class.to_owned()),
                    None => HostCast::FailsCounted,
                },
                // A callback no answer covers (its functional interface is
                // not held) fails counted, never passes: Java's verdict is
                // unknown, and a passed cast would hand the jar an object it
                // may not hold (#261 review B2).
                None if handle.kind() == HostKind::Callback => HostCast::FailsCounted,
                None => HostCast::Unknown,
            });
        }
        // A String spelled like a registry, holder or builder once was.
        if let Some(class) = crate::runtime::host_registry::retired_marker_cast(value, target) {
            return Some(HostCast::Throws(class));
        }
        // The game's MobCategory is final too, and only the host's constants
        // are its objects. An opaque marker keeps the callers' own fallback,
        // and so does a live stream, whose class isn't known.
        if self.host_owns_mob_category(target)
            && !expect_ref(value).is_some_and(|marker| self.is_live_stream(marker))
        {
            // A literal can spell a boolean or a loaded class name. The
            // exception must name String in either case.
            if let Value::Ref(Some(text)) = value
                && crate::runtime::value_class::is_plain_string(text)
            {
                return Some(HostCast::Throws("java/lang/String".to_owned()));
            }
            return match self.cast_verdict(value, target, None) {
                (Verdict::Yes, _) => Some(HostCast::Fits),
                (Verdict::No, Some(class)) => Some(HostCast::Throws(class)),
                (Verdict::No, None) => Some(HostCast::FailsCounted),
                (Verdict::Unknown, _) => None,
            };
        }
        // An array class's objects are array handles only (`host_array.rs`).
        if !target.starts_with('[') {
            HostKind::of_class(target)?;
        }
        if *value == Value::Ref(None) {
            return Some(HostCast::Fits);
        }
        Some(match self.exact_class(value) {
            Some(class) => HostCast::Throws(class),
            None => HostCast::Unknown,
        })
    }

    /// `value instanceof wanted` for a host handle, by its kind's row with
    /// this runtime's hierarchy, for every check that is not the opcode (a
    /// type switch label, `Class.isInstance`): an answer the row cannot give
    /// is counted as `wanted#<instanceof>`, and the host's answer stands.
    pub(crate) fn handle_instance_of(
        &mut self,
        handle: &HostRef,
        wanted: &str,
    ) -> Result<bool, NativeError> {
        if let Some(answer) = handle.instance_of(wanted, self) {
            return Ok(answer);
        }
        let check = MethodRef {
            owner: wanted.to_owned(),
            name: "<instanceof>".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        let value = Value::Host(handle.clone());
        Ok(matches!(
            self.host.invoke(&check, std::slice::from_ref(&value))?,
            Value::Int(flag) if flag != 0
        ))
    }

    /// The exact class of a value that is no handle, where the runtime knows
    /// it: a string, a box, a jar object, a JDK object a jar constructed
    /// (`java/util/ArrayList#3`), an unmodifiable collection the host made as
    /// Java's class (`List12`, `Collections$EmptyList`, #156 P14c). Not a
    /// host model's other collections (an unmodelled call's answer, a
    /// `subList`: `#neutral`, whose class is the host's stand-in) or entries.
    pub(super) fn exact_class(&self, value: &Value) -> Option<String> {
        if let Value::Host(handle) = value
            && handle.kind() == crate::runtime::host_ref::HostKind::Collection
        {
            return crate::runtime::jar_object::collection_key(handle.key())
                .filter(|_| handle.key().contains("#immutable"))
                .map(|(class, _)| class.to_owned());
        }
        if let Value::Host(handle) = value
            && handle.kind() == crate::runtime::host_ref::HostKind::MenuObject
        {
            return Some(crate::runtime::jar_object::menu_object_class(handle.key()).to_owned());
        }
        let marker = match value {
            Value::Host(handle) if crate::runtime::jar_object::is_object_handle(handle) => handle.key(),
            Value::Ref(Some(marker)) => marker,
            Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Boxed(_) => {
                return class_of_value(value);
            }
            _ => return None,
        };
        if matches!(value, Value::Ref(_)) && crate::runtime::value_class::is_plain_string(marker) {
            return Some("java/lang/String".into());
        }
        // `class#n`: an object `new` built (a host model's own copies use
        // other serials, `#neutral0`, `#immutable0`). A `Class` is not told
        // apart: its marker is a bare class name, which a `ServiceLoader`
        // provider instance shares.
        let class = crate::runtime::jar_object::packaged_object_class(value)?;
        (self.knows_object_class(value, class) || class.starts_with("java/"))
            .then(|| class.to_owned())
    }

    /// `value instanceof target` where `checkcast` could decide it, `None`
    /// where it would count the cast. `null` is never an instance.
    pub(super) fn known_instance_of(&self, value: &Value, target: &str) -> Option<bool> {
        if matches!(value, Value::Ref(None)) {
            return Some(false);
        }
        if let Some(verdict) = self
            .collection_instance_of(value, target)
            .or_else(|| self.menu_object_instance_of(value, target))
        {
            return verdict;
        }
        if let Value::Host(handle) = value
            && handle.kind() == HostKind::Callback
        {
            return handle.instance_of(target, self);
        }
        let target_is_interface = self
            .class(target)
            .and_then(class_access)
            .map(|access| access & ACC_INTERFACE != 0);
        match self.cast_verdict(value, target, target_is_interface).0 {
            Verdict::Yes => Some(true),
            Verdict::No => Some(false),
            Verdict::Unknown => None,
        }
    }

    /// [`Self::known_instance_of`] for an object of the class `class`, before
    /// one exists (a `ServiceLoader` provider the loader is about to build).
    pub(crate) fn class_known_instance_of(&self, class: &str, target: &str) -> Option<bool> {
        if !self.uses_launch_hierarchy()
            && self.class(class).is_some_and(|file| {
                file.interface_names()
                    .iter()
                    .any(|interface| interface == target)
            })
        {
            return Some(true);
        }
        let target_is_interface = self
            .class(target)
            .and_then(class_access)
            .map(|access| access & ACC_INTERFACE != 0);
        match self.hierarchy_verdict(class, target, target_is_interface) {
            Verdict::Yes => Some(true),
            Verdict::No => Some(false),
            Verdict::Unknown => None,
        }
    }

    /// Whether an `instanceof target` the opcode's models all answered `false`
    /// is a guess rather than a known "no".
    ///
    /// The JVM always knows; the runtime knows when it holds the value's
    /// class chain, or the value is a JDK object (boxes, collections, plain
    /// strings), which never extends a jar, game or loader type. It does not
    /// know for an opaque host marker (a game object, a loader's mod
    /// container) against a type no model answers for: a jar type where
    /// `checkcast` would count the cast, or a non-JDK type the runtime does
    /// not hold (`net/neoforged/fml/javafmlmod/FMLModContainer`). Those go to
    /// the host as `Target#<instanceof>(Object)`, counted like an unmodelled
    /// call.
    ///
    /// Named limit: a JDK target (`java/`, `javax/`, `jdk/`) keeps the
    /// uncounted `false` for anything but a jar object (whose chain decides,
    /// #242). The JDK models answer for the JDK objects they build, and an
    /// opaque marker against a JDK interface is left for a later change.
    pub(super) fn instance_of_is_guess(&self, value: &Value, target: &str) -> bool {
        if let Some(verdict) = self
            .collection_instance_of(value, target)
            .or_else(|| self.menu_object_instance_of(value, target))
        {
            return verdict.is_none();
        }
        let marker = match value {
            Value::Ref(Some(marker)) => marker.as_str(),
            // An object: by its class's chain, below.
            Value::Host(handle) if crate::runtime::jar_object::is_object_handle(handle) => handle.key(),
            // A host handle whose kind cannot tell (`host_ref.rs`).
            Value::Host(handle) => return handle.instance_of(target, self).is_none(),
            // `null` is never an instance; a box is a JDK object.
            _ => return false,
        };
        // Every array is a handle (`host_array.rs`): no other value is one.
        if target.starts_with('[') {
            return false;
        }
        // An object of a JDK class against a JDK type: a guess exactly when
        // Java 25's table cannot tell (a class outside it).
        if let Some(verdict) = self.jdk_object_instance_of(value, target) {
            return verdict.is_none();
        }
        // A jar object against a JDK type: a guess exactly where its cast is
        // counted (#242), the chain leaving through a class or interface no
        // table describes.
        if crate::runtime::jdk_closure::in_jdk_package(target)
            && self.class(target).is_none()
            && let Some(class) = self.cast_object_class(value)
        {
            let is_interface =
                host_ref::ClassHierarchy::is_interface(&host_ref::JdkHierarchy, target);
            return matches!(
                self.hierarchy_verdict(&class, target, is_interface),
                Verdict::Unknown
            );
        }
        if ["java/", "javax/", "jdk/"]
            .iter()
            .any(|prefix| target.starts_with(prefix))
        {
            return false;
        }
        // `String` is final and in `java.base`, so a text `instanceof String`
        // accepts is no jar, game or loader type. `checkcast` throws for most
        // such text (#167) but counts a class-name-shaped text and a library
        // target, which a host stand-in may be (`RegisterEvent.getRegistry`,
        // Fabric Loader's version); `instanceof`, a pattern, `Class.isInstance`
        // and `Class.cast` still answer those exactly as for a `String` (a
        // known gap, #167's review).
        if matches!(value, Value::Ref(_)) && crate::runtime::value_class::is_plain_string(marker) {
            return false;
        }
        if matches!(value, Value::Ref(Some(_)))
            && crate::runtime::value_class::string_shape(marker) == crate::runtime::value_class::Shape::Undecidable
            && crate::runtime::value_class::STRING_TYPES.contains(&target)
        {
            return true;
        }
        // An object a library model built itself: the model knows its whole
        // type, so its `false` is an answer.
        if crate::runtime::gson_tree::is_tree(value) {
            return false;
        }
        if self.class(target).is_some() {
            return self.known_instance_of(value, target).is_none();
        }
        // A jar object whose chain leaves the held classes at a JDK class is
        // known not to be a game or loader type; one whose chain reaches a
        // game class is not.
        !matches!(self.cast_verdict(value, target, None).0, Verdict::No)
    }

    /// The concrete class of a host collection is intentionally omitted for a
    /// sub-list whose parent class is unknown. Its list interfaces remain
    /// exact, while `RandomAccess` still depends on that omitted class.
    pub(super) fn collection_instance_of(
        &self,
        value: &Value,
        target: &str,
    ) -> Option<Option<bool>> {
        let Value::Host(handle) = value else {
            return None;
        };
        if handle.kind() != HostKind::Collection {
            return None;
        }
        let key = handle.key();
        let mapped_class = self.host.sub_list_class(value);
        let unknown_sublist = mapped_class == Some(None);
        let class = mapped_class
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or_else(|| crate::runtime::jar_object::collection_class(key));
        let list = unknown_sublist
            || crate::runtime::java_immutable::cast_supertypes(class).contains(&"java/util/List");
        if !list {
            return None;
        }
        match target {
            "java/util/List"
            | "java/util/Collection"
            | "java/lang/Iterable"
            | "java/util/SequencedCollection" => Some(Some(true)),
            "java/util/RandomAccess" if unknown_sublist => Some(None),
            "java/util/RandomAccess" => Some(Some(
                crate::runtime::java_immutable::cast_supertypes(class).contains(&target),
            )),
            _ => None,
        }
    }

    /// Type verdict for a host-synthesized menu model object ([`HostKind::MenuObject`]):
    /// exact for its known 26.3 supertypes, arrays, final JDK classes, non-interface
    /// jar classes, and final host handle kinds; `Some(None)` (counted) otherwise.
    fn menu_object_instance_of(&self, value: &Value, target: &str) -> Option<Option<bool>> {
        let Value::Host(handle) = value else {
            return None;
        };
        if handle.kind() != HostKind::MenuObject {
            return None;
        }
        if let Some(answer) = handle.instance_of(target, self) {
            return Some(Some(answer));
        }
        if let Some(file) = self.class(target)
            && class_access(file).is_some_and(|access| access & ACC_INTERFACE == 0)
        {
            return Some(Some(false));
        }
        if HostKind::of_class(target).is_some() {
            return Some(Some(false));
        }
        Some(None)
    }

    /// Whether the supertypes of `value`, an object of `class`, are known: from
    /// a class file the runtime holds, or because `class` is the game's
    /// `MobCategory`. A jar's copy of that enum is hidden (`primary_slot`), but
    /// the host's constants are still its objects. Text spelling its name is not.
    fn knows_object_class(&self, value: &Value, class: &str) -> bool {
        self.class(class).is_some()
            || (matches!(value, Value::Host(_)) && self.host_owns_mob_category(class))
    }

    /// Whether `value` is one of the host's `MobCategory` constants. Text
    /// spelling one is not.
    pub(super) fn is_mob_category(&self, value: &Value) -> bool {
        crate::runtime::jar_object::object_class(value)
            .is_some_and(|class| self.host_owns_mob_category(class))
    }

    /// The known class of a jar object (an object handle), of the host's
    /// `MobCategory` constants or of a jar enum constant
    /// (`enum/<class>/<NAME>`); `None` for any other value, a `String`
    /// spelling a class name included.
    pub(super) fn cast_object_class(&self, value: &Value) -> Option<String> {
        let class = match value {
            Value::Host(handle) if crate::runtime::jar_object::is_object_handle(handle) => {
                crate::runtime::jar_object::object_class(value)?
            }
            Value::Ref(Some(marker)) => marker
                .strip_prefix("enum/")
                .and_then(|rest| rest.rsplit_once('/'))
                .map(|(class, _)| class)?,
            _ => return None,
        };
        self.knows_object_class(value, class)
            .then(|| class.to_owned())
    }

    /// The class (internal name) a failed `Class.cast` names an allocated
    /// object by. It words the message only and decides no cast.
    ///
    /// `None` where the key's class is not known to be the object's own: a
    /// model's stand-in (`future#1`, a `Map$Entry`, an abstract class, the
    /// file stream a channel stream is modelled as), a class with neither a
    /// class file here nor a row in Java 25's table, or any value that is not
    /// such a handle. Text is never one, even when it spells a key or an enum
    /// constant.
    pub(super) fn jar_object_cast_name(&self, value: &Value) -> Option<String> {
        let Value::Host(handle) = value else {
            return None;
        };
        if handle.kind() != HostKind::JarObject || self.io_channel_streams.contains(handle.key()) {
            return None;
        }
        // A synchronized wrapper's class is recorded beside its key.
        if let Some(class) = self.host.sub_list_class(value) {
            return class;
        }
        let class = crate::runtime::jar_object::object_class(value)?;
        let own_class = match self.class(class) {
            Some(file) => {
                class_access(file).is_none_or(|access| access & (ACC_INTERFACE | ACC_ABSTRACT) == 0)
            }
            None => {
                self.host_owns_mob_category(class)
                    || crate::runtime::jdk_closure::class(class).is_some_and(|row| !row.is_interface)
            }
        };
        own_class.then(|| class.to_owned())
    }

    /// The class of a jar (or linked) object or enum constant marker, as
    /// `checkcast` reads it; `None` for any other value.
    pub(super) fn known_object_class(&self, value: &Value) -> Option<String> {
        let marker = expect_ref(value)?;
        marker
            .strip_prefix("enum/")
            .and_then(|rest| rest.rsplit_once('/').map(|(class, _)| class))
            .or_else(|| crate::runtime::jar_object::object_class(value))
            .or(Some(marker.as_str()))
            .filter(|class| self.class(class).is_some())
            .map(str::to_owned)
    }

    fn cast_verdict(
        &self,
        value: &Value,
        target: &str,
        target_is_interface: Option<bool>,
    ) -> (Verdict, Option<String>) {
        let marker = match value {
            // An object answers by its class's chain, below.
            Value::Host(handle) if crate::runtime::jar_object::is_object_handle(handle) => handle.key(),
            // A host handle answers by its kind's class (`host_ref.rs`).
            Value::Host(handle) => {
                let verdict = match handle.instance_of(target, self) {
                    Some(true) => Verdict::Yes,
                    Some(false) => Verdict::No,
                    None => Verdict::Unknown,
                };
                return (verdict, handle.class().map(str::to_owned));
            }
            // A boxed number is a JDK object, never a jar type.
            Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Boxed(_) => {
                return (Verdict::No, class_of_value(value));
            }
            Value::Void | Value::Ref(None) => return (Verdict::Yes, None),
            // A `String` spelling an object's key: its supertypes only.
            Value::Ref(Some(text)) if crate::runtime::jar_object::spells_key(value) => {
                let verdict = if crate::runtime::value_class::string_instance_of(text, target) {
                    Verdict::Yes
                } else {
                    Verdict::No
                };
                return (verdict, Some("java/lang/String".into()));
            }
            Value::Ref(Some(marker)) => marker.as_str(),
        };
        // A `stream/...` text that is no live stream is a jar `String`
        // spelled like one (`stream_pipeline::stream_marker`).
        if marker.starts_with("stream/") && !self.is_live_stream(marker) {
            let verdict = if self.forged_stream_instance_of(marker, target) {
                Verdict::Yes
            } else {
                Verdict::No
            };
            return (verdict, Some("java/lang/String".into()));
        }
        // An annotation object reflection handed out implements exactly its
        // annotation interface.
        if let Some(annotation) = self.annotations.get(marker) {
            let class = annotation
                .descriptor
                .strip_prefix('L')
                .and_then(|name| name.strip_suffix(';'))
                .unwrap_or(&annotation.descriptor);
            return (
                self.hierarchy_verdict(class, target, target_is_interface),
                Some(class.to_owned()),
            );
        }
        // A jar (or linked) object, or a jar enum constant marker.
        let object_class = marker
            .strip_prefix("enum/")
            .and_then(|rest| rest.rsplit_once('/').map(|(class, _)| class))
            .or_else(|| crate::runtime::jar_object::object_class(value))
            // A jar provider `ServiceLoader` hands out is its bare class name;
            // `instanceof` reads such a marker as an instance of that class,
            // and the cast agrees with it.
            .or(Some(marker))
            .filter(|class| self.knows_object_class(value, class));
        if let Some(class) = object_class {
            return (
                self.hierarchy_verdict(class, target, target_is_interface),
                Some(class.to_owned()),
            );
        }
        // A JDK value the runtime builds itself (a collection, a stream, a
        // builder): JDK classes never extend or implement a jar type.
        let jdk_kind = ["string-builder/", "stream/"]
            .iter()
            .any(|prefix| marker.starts_with(prefix))
            || matches!(marker, "true" | "false")
            // An object `new` made of a JDK class (`java/util/ArrayList#3`).
            || crate::runtime::jar_object::value_marker_class(value).is_some_and(|class| class.starts_with("java/"));
        if jdk_kind {
            return (Verdict::No, class_of_value(value));
        }
        // A plain `String` (#167): final, with exactly its JDK supertypes, so
        // no jar class or interface; a Mixin cannot add one to it. (A jar
        // class's name, `ServiceLoader`'s provider, is read above.) A text
        // shaped like a class name stays counted: the host answers some
        // objects it does not model by their class's name
        // (`RegisterEvent.getRegistry`, `registrar`), and a Mixin may give
        // that class a jar interface.
        if matches!(value, Value::Ref(_))
            && crate::runtime::value_class::is_plain_string(marker)
            && !crate::runtime::value_class::class_name_shaped(marker)
        {
            let verdict = if crate::runtime::value_class::string_instance_of(marker, target) {
                Verdict::Yes
            } else {
                Verdict::No
            };
            return (verdict, Some("java/lang/String".into()));
        }
        (Verdict::Unknown, None)
    }

    /// Walk `class`'s superclasses and interfaces for `target`.
    ///
    /// Leaving the classes the runtime holds is definitive for a JDK class
    /// (it never extends or implements a jar type) and for a jar class target
    /// (a game or library class cannot extend a jar class). It is unknown for
    /// a JDK class target that is not final (the unheld class may extend it)
    /// and for an interface target (a Mixin may add the interface to the game
    /// superclass).
    fn hierarchy_verdict(
        &self,
        class: &str,
        target: &str,
        target_is_interface: Option<bool>,
    ) -> Verdict {
        if self.host_owns_mob_category(class) {
            return self.category_verdict(target, target_is_interface);
        }
        let mut walk = InterfaceWalk::new();
        let target_is_interface = match self.launch_type(target) {
            Some(LaunchType::Unresolved) => return Verdict::Unknown,
            Some(definition) => definition.is_interface(),
            None if self.host_owns_mob_category(target) => Some(false),
            None => target_is_interface,
        };
        if self.launch_type(class).is_none()
            && self.class(class).is_none()
            && self.linked.platform_interface(class).is_some()
        {
            return self.interface_verdict(class, target, &mut walk);
        }
        let mut current = class.to_owned();
        let mut uncertain = false;
        let interface_possible = target_is_interface
            .or_else(|| crate::runtime::jdk_closure::class(target).map(|row| row.is_interface))
            != Some(false);
        let no = |uncertain: bool| {
            if uncertain {
                Verdict::Unknown
            } else {
                Verdict::No
            }
        };
        for _ in 0..MAX_SUPERCLASS_WALK {
            let parents = match self.launch_type(&current) {
                Some(LaunchType::Unresolved) => return Verdict::Unknown,
                Some(LaunchType::Interface(_)) if current == class => {
                    return self.interface_verdict(class, target, &mut walk);
                }
                Some(LaunchType::Interface(_)) => return Verdict::Unknown,
                Some(LaunchType::Class(facts)) => {
                    Some((facts.super_name.as_str(), facts.interfaces.as_slice()))
                }
                None => self
                    .class(&current)
                    .map(|file| (file.super_name.as_str(), file.interfaces())),
            };
            if current == target {
                return Verdict::Yes;
            }
            match self.mixin_interface_verdict(&current, target, &mut walk) {
                Verdict::Yes => return Verdict::Yes,
                Verdict::Unknown if interface_possible => uncertain = true,
                _ => {}
            }
            let Some((super_name, interfaces)) = parents else {
                // A JDK class's supertypes all come from system-module
                // packages (`jdk_closure.rs`): it is never a jar's or a game's
                // type. Against a JDK-module type only the JDK's own answer
                // stands (`AbstractList` is a `Collection`, `IIOMetadataNode`
                // an `org.w3c.dom.Element`), unknown where none is known. A
                // game class never extends a held jar class.
                // Some known JDK superclasses (e.g. javax/swing/JPanel)
                // live outside java/. Require a class row there since a
                // package name alone cannot establish the missing edges.
                if current.starts_with("java/") || crate::runtime::jdk_closure::class(&current).is_some() {
                    if !crate::runtime::jdk_closure::in_jdk_package(target) {
                        return no(uncertain);
                    }
                    return match host_ref::ClassHierarchy::is_instance(
                        &host_ref::JdkHierarchy,
                        &current,
                        target,
                    ) {
                        Some(true) => Verdict::Yes,
                        Some(false) => no(uncertain),
                        None => Verdict::Unknown,
                    };
                }
                // Every class is an `Object`, held or not.
                if target == "java/lang/Object" {
                    return Verdict::Yes;
                }
                if target_is_interface == Some(false) {
                    // A JDK class target may be any superclass of the unheld
                    // class (a `missing.Base extends Number`): only a final
                    // one in Java 25's table is proved out (#267 review).
                    if crate::runtime::jdk_closure::in_jdk_package(target)
                        && !crate::runtime::jdk_closure::class(target).is_some_and(|class| class.is_final)
                    {
                        return Verdict::Unknown;
                    }
                    return no(uncertain);
                }
                return Verdict::Unknown;
            };
            if interface_possible {
                for interface in interfaces {
                    match self.interface_verdict(interface, target, &mut walk) {
                        Verdict::Yes => return Verdict::Yes,
                        Verdict::Unknown => uncertain = true,
                        Verdict::No => {}
                    }
                }
            }
            if super_name.is_empty() {
                return no(uncertain);
            }
            if super_name == current {
                return Verdict::Unknown;
            }
            current = super_name.to_owned();
        }
        Verdict::Unknown
    }

    /// [`Self::hierarchy_verdict`] of the host's `MobCategory`, which has no
    /// class file. It extends Enum and implements `StringRepresentable`
    /// whatever a Mixin does to it, so those answers need no selection, and no
    /// other class is one of its types. An interface is ruled out only once
    /// every edge that could lead to it is known: a Mixin can add one to the
    /// enum or to an interface the enum already has.
    fn category_verdict(&self, target: &str, target_is_interface: Option<bool>) -> Verdict {
        const CATEGORY: &str = crate::runtime::entity_builder::MOB_CATEGORY;
        if target == CATEGORY
            || target == STRING_REPRESENTABLE
            || host_ref::ClassHierarchy::is_instance(
                &host_ref::JdkHierarchy,
                "java/lang/Enum",
                target,
            ) == Some(true)
        {
            return Verdict::Yes;
        }
        let target_is_interface = match crate::runtime::jdk_closure::class(target) {
            Some(row) => Some(row.is_interface),
            None => match self.launch_type(target) {
                Some(definition) => definition.is_interface(),
                None => target_is_interface,
            },
        };
        if target_is_interface == Some(false) {
            return Verdict::No;
        }
        let mut walk = InterfaceWalk::new();
        let mut answer = Verdict::No;
        if let Some(LaunchType::Class(facts)) = self.launch_type(CATEGORY) {
            for interface in &facts.interfaces {
                answer = answer.or(self.interface_verdict(interface, target, &mut walk));
            }
        } else {
            // Which loader patched the enum isn't known here. Its declared
            // interfaces lead to no JDK type unless a Mixin extends them.
            // Walk these edges first so a jar's stub of either interface
            // cannot supply the parents of the game's declaration.
            let declared = [STRING_REPRESENTABLE, EXTENSIBLE_ENUM];
            walk.extend(declared.map(|interface| (interface.to_owned(), None)));
            for interface in declared {
                let edge = match self.launch_type(interface) {
                    Some(LaunchType::Interface(facts)) if !facts.parents.is_empty() => {
                        Verdict::Unknown
                    }
                    None | Some(LaunchType::Interface(_)) => {
                        self.mixin_interface_verdict(interface, target, &mut walk)
                    }
                    Some(LaunchType::Unresolved | LaunchType::Class(_)) => Verdict::Unknown,
                };
                answer = answer.or(match edge {
                    // Only NeoForge's enum has this one.
                    Verdict::Yes if interface == EXTENSIBLE_ENUM => Verdict::Unknown,
                    edge => edge,
                });
                walk.insert(interface.to_owned(), Some(edge));
            }
            // Standalone, neither pinned declaration has other parents.
            // Only NeoForge adds IExtensibleEnum. With a launch selection,
            // keep non-JDK targets undecided until the loader supplies facts.
            let standalone = self.host.as_std_host().is_some_and(|host| {
                matches!(host.game_mixins(), GameMixins::Absent)
                    && host.launch_mixin_decisions().is_none()
            });
            if target == EXTENSIBLE_ENUM
                || (!standalone && !crate::runtime::jdk_closure::in_jdk_package(target))
            {
                answer = answer.or(Verdict::Unknown);
            }
        }
        answer = answer.or(self.mixin_interface_verdict(CATEGORY, target, &mut walk));
        // The walk holds every interface that was followed.
        let mut followed = std::iter::once(CATEGORY).chain(walk.keys().map(String::as_str));
        if answer == Verdict::No && !followed.all(|name| self.interface_edits_known(name)) {
            return Verdict::Unknown;
        }
        answer
    }

    /// Whether the current selection names every Mixin on `class` and none of
    /// them can add an interface that [`Self::mixin_interface_verdict`] does
    /// not see. An opaque one can: its class was not read, or its config
    /// plugin edits the target.
    pub(super) fn interface_edits_known(&self, class: &str) -> bool {
        self.host
            .as_std_host()
            .and_then(|host| host.entity_mixins(class))
            .is_some_and(|edits| edits.iter().all(|edit| edit.summary.opaque.is_none()))
    }

    /// Walk both declared and woven edges. Revisiting an unfinished entry
    /// means a cycle. Missing, malformed and over-budget ancestry
    /// cannot disprove membership in an interface.
    fn interface_verdict(&self, name: &str, target: &str, walk: &mut InterfaceWalk) -> Verdict {
        if matches!(
            self.launch_type(name),
            Some(LaunchType::Unresolved | LaunchType::Class(_))
        ) {
            return Verdict::Unknown;
        }
        if name == target {
            return Verdict::Yes;
        }
        if let Some(answer) = walk.get(name) {
            return answer.unwrap_or(Verdict::Unknown);
        }
        if walk.len() >= MAX_SUPERCLASS_WALK {
            return Verdict::Unknown;
        }
        walk.insert(name.to_owned(), None);
        let mut answer = self.mixin_interface_verdict(name, target, walk);
        let facts = self
            .launch_classes()
            .and_then(|c| c.interfaces.get(name))
            .cloned()
            .or_else(|| self.interface_facts(name));
        if let Some(facts) = facts {
            for parent in &facts.parents {
                answer = answer.or(self.interface_verdict(parent, target, walk));
                if answer == Verdict::Yes {
                    break;
                }
            }
        } else {
            answer = answer.or(
                match host_ref::ClassHierarchy::is_instance(&host_ref::JdkHierarchy, name, target) {
                    Some(true) => Verdict::Yes,
                    Some(false) => Verdict::No,
                    None => Verdict::Unknown,
                },
            );
        }
        walk.insert(name.to_owned(), Some(answer));
        answer
    }

    /// Keep launch facts out of the interpreter's class path and boolean
    /// interface cache. The host can replace the selection between calls.
    pub(super) fn launch_classes(&self) -> Option<&LaunchClasses> {
        match self.host.as_std_host()?.game_mixins() {
            GameMixins::Selected(selection) => selection.launch_classes.as_ref(),
            _ => None,
        }
    }

    /// The interpreter's boolean cache can contain a positive result through
    /// a base interface that the VM's version of an ancestor no longer extends.
    pub(super) fn uses_launch_hierarchy(&self) -> bool {
        self.launch_classes().is_some()
            || ((!self.classes.versioned.is_empty() || !self.linked.versioned.is_empty())
                && self
                    .host
                    .as_std_host()
                    .is_some_and(|host| !matches!(host.game_mixins(), GameMixins::Absent)))
    }

    pub(super) fn launch_type(&self, name: &str) -> Option<LaunchType<'_>> {
        if matches!(self.host.as_std_host()?.game_mixins(), GameMixins::Absent) {
            return None;
        }
        let definition = self
            .launch_classes()
            .and_then(|classes| classes.definition(name));
        // A local copy of the host's enum, versioned or not, says nothing
        // about it. The loader's definition does, if it is the game's: a
        // failed lookup or a bare stub leaves the host's own evidence.
        if self.host_owns_mob_category(name) {
            return definition.filter(|definition| {
                matches!(definition, LaunchType::Class(facts)
                    if facts.super_name == "java/lang/Enum"
                        && facts.interfaces.iter().any(|name| name == STRING_REPRESENTABLE))
            });
        }
        // Selection may still be pending, or this name may be outside the
        // loader walk. Neither establishes that the base declaration won.
        definition.or_else(|| {
            (self.classes.versioned.contains(name) || self.linked.versioned.contains(name))
                .then_some(LaunchType::Unresolved)
        })
    }

    fn proof_mixin_interfaces(&self, name: &str) -> Option<MixinInterfaces> {
        let Some(classes) = self.launch_classes() else {
            return MixinInterfaces::read(self.mixin_class(name)?);
        };
        let (_, edges) = classes.mixins.get(name)?;
        if classes.unresolved.contains(name)
            || edges
                .added()
                .any(|i| classes.unresolved.contains(i) || !classes.interfaces.contains_key(i))
        {
            return None;
        }
        Some(edges.clone())
    }

    /// Proof-only Mixins can establish a type after selection, but cannot
    /// make unsupported initializers runnable in the interpreter.
    fn mixin_interfaces_uncertain(&self, name: &str, class: &str) -> bool {
        self.mixin_selection_uncertain(name, class)
            || (self.mixin_index.launch.is_none()
                && !self.mixins_targeting(class).iter().any(|m| m == name)
                && !self
                    .platform_mixins_targeting(class)
                    .iter()
                    .any(|m| m == name))
    }

    /// Whether one of the jar's `@Mixin`s certainly gives `class` the interface
    /// `target` at weave time: an accessor/invoker interface that is itself the
    /// mixin, or a mixin class that implements it directly or via @Implements, naming
    /// `class` among its targets. A Mixin whose launch selection is uncertain
    /// or pending is skipped so it never gives an uncounted `true` where real
    /// Fabric may decline it.
    pub(crate) fn mixin_adds_interface(&self, class: &str, target: &str) -> bool {
        self.mixin_interface_verdict(class, target, &mut InterfaceWalk::new()) == Verdict::Yes
    }

    fn mixin_interface_verdict(
        &self,
        class: &str,
        target: &str,
        walk: &mut InterfaceWalk,
    ) -> Verdict {
        if self.incomplete_selection(class) {
            return Verdict::Unknown;
        }
        let mut answer = Verdict::No;
        for name in self.proof_mixins_targeting(class) {
            let Some(edges) = self.proof_mixin_interfaces(&name) else {
                answer = Verdict::Unknown;
                continue;
            };
            // Only an accessor Mixin adds itself. Both declared and soft
            // edges follow the same launch-aware, cycle-bounded walk.
            let mut added = if edges.accessor && name == target {
                Verdict::Yes
            } else {
                Verdict::No
            };
            for interface in edges.added() {
                added = added.or(self.interface_verdict(interface, target, walk));
                if added == Verdict::Yes {
                    break;
                }
            }
            if added == Verdict::Yes && self.mixin_interfaces_uncertain(&name, class) {
                added = Verdict::Unknown;
            }
            answer = answer.or(added);
            if answer == Verdict::Yes {
                break;
            }
        }
        answer
    }

    /// Direct interfaces only. If selection or the order of the woven
    /// interfaces is unknown, let the host count Class.getInterfaces.
    pub(crate) fn mixin_added_interfaces(&self, class: &str) -> Option<Vec<String>> {
        if self.incomplete_selection(class) {
            return None;
        }
        let target_interfaces =
            host_ref::ClassHierarchy::declared_interfaces(self, class).unwrap_or_default();
        let mut append: Option<(String, bool)> = None;
        for name in self.proof_mixins_targeting(class) {
            let edges = self.proof_mixin_interfaces(&name)?;
            let certain = !self.mixin_interfaces_uncertain(&name, class);
            for interface in edges.added().chain(edges.accessor.then_some(&name)) {
                if target_interfaces.contains(interface) {
                    continue;
                }
                // One certain contributor suffices, even if a possible one
                // came first. Two distinct appends leave membership or order
                // unknown (Sponge uses a HashSet even within one Mixin).
                match &mut append {
                    None => append = Some((interface.clone(), certain)),
                    Some((first, confirmed)) if first == interface => *confirmed |= certain,
                    Some(_) => return None,
                }
            }
        }
        match append {
            None => Some(Vec::new()),
            Some((interface, true)) => Some(vec![interface]),
            Some((_, false)) => None,
        }
    }
}

/// The hierarchy a host handle's `instance_of` reads in the runtime
/// (`host_ref.rs`): the JDK's for a JDK class, the held classes' (and
/// Mixins') for a jar class, `None` where the chain leaves them.
impl<H: Host> host_ref::ClassHierarchy for Runtime<'_, H> {
    fn described_instance_of(&self, key: &str, wanted: &str) -> Option<bool> {
        self.host
            .described_instance_of(key, wanted)
            .or_else(|| self.host.game_instance_of(key, wanted))
    }

    fn shape_classes_replaced(&self) -> bool {
        Runtime::shape_classes_replaced(self)
    }

    fn declared_interfaces(&self, class: &str) -> Option<Vec<String>> {
        match self.launch_type(class) {
            Some(LaunchType::Unresolved) => None,
            Some(LaunchType::Interface(facts)) => Some(facts.parents.clone()),
            Some(LaunchType::Class(facts)) => Some(facts.interfaces.clone()),
            None => self.class(class).map(|file| file.interface_names()),
        }
    }

    fn is_instance(&self, class: &str, wanted: &str) -> Option<bool> {
        if wanted == "java/lang/Object" || class == wanted {
            return Some(true);
        }
        // The host's enum has no class file. Its "no" is a proof: it already
        // accounts for every selected Mixin.
        if self.host_owns_mob_category(class) {
            return self.class_known_instance_of(class, wanted);
        }
        // A loaded Mixin plan that adds `wanted` to `class` (a Fabric API
        // class too, `ArrayBackedEvent`): the woven class implements it.
        if self.mixin_adds_interface(class, wanted) {
            return Some(true);
        }
        if self.class(class).is_none() && self.launch_type(class).is_none() {
            return host_ref::JdkHierarchy.is_instance(class, wanted);
        }
        if host_ref::exact_class_rules_out(class, wanted) {
            return Some(false);
        }
        let wanted_is_interface = self
            .class(wanted)
            .and_then(class_access)
            .map(|access| access & ACC_INTERFACE != 0);
        // A "no" is not a proof for a jar class: another jar's Mixin, or an
        // interface this runtime does not hold, can make it a `wanted`
        // (`host_ref::proves_not_instance`).
        match self.hierarchy_verdict(class, wanted, wanted_is_interface) {
            Verdict::Yes => Some(true),
            Verdict::No | Verdict::Unknown => None,
        }
    }

    /// A held class's own `ACC_INTERFACE`; a class a host kind owns, its class side's answer
    /// (`host_ref::ClassSide`); Java 25's table for a JDK class.
    fn is_interface(&self, class: &str) -> Option<bool> {
        if let Some(definition) = self.launch_type(class) {
            return definition.is_interface();
        }
        match self.class(class) {
            Some(file) => class_access(file).map(|access| access & ACC_INTERFACE != 0),
            None => HostKind::owning_class(class)
                .and_then(HostKind::class_side)
                .and_then(|side| (side.is_interface)(class))
                .or_else(|| host_ref::JdkHierarchy.is_interface(class)),
        }
    }
}
