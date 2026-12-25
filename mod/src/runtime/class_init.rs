//! JVM class initialization (JVMS §5.5) for the classes a jar (or a library
//! linked beside it) declares.
//!
//! The rules the interpreter keeps, each checked against a real JVM:
//!
//! * A class is initialized once, before its first active use. A same-thread
//!   re-entry while its `<clinit>` runs (a static initializer that calls back
//!   into its own class through another one) sees the partially initialized
//!   class, as the JVM does: fields not assigned yet read their defaults.
//! * Before a class's own `<clinit>`, its superclass is initialized, then each
//!   superinterface that declares a default (non-abstract, non-static) method.
//!   An interface's superinterfaces are not initialized with it.
//! * A `<clinit>` that throws marks the class erroneous. The first access fails
//!   with `ExceptionInInitializerError` wrapping the throw, or the throw itself
//!   when it already is an `Error`. Every later access fails with
//!   `NoClassDefFoundError: Could not initialize class <binary name>`, never
//!   with a half-initialized class. A superclass that fails makes the subclass
//!   erroneous too, with the superclass's failure propagated unchanged.
//!
//! The interpreter can also refuse a `<clinit>` (an unmodelled call under a
//! strict host, the execution budget). That is not a JVM event, so it is not
//! turned into a Java exception a jar could catch: the class is marked
//! erroneous with the refusal, and every later access is refused again with the
//! same cause instead of running on the static fields the refused initializer
//! left half-written. Earlier the class stayed marked initialized, which is
//! what jamlib's `Event#listeners` hit in a strict game-hook firing.
//!
//! * JVMS §5.5 step 6: before the superclass and `<clinit>`, every static
//!   field with a `ConstantValue` attribute (JVMS §4.7.2) takes its constant.
//!   javac inlines such constants at their use sites, but a `getstatic` from
//!   another compiler (or from a class compiled against an older, non-constant
//!   version of the field) reads the field itself, and must see the constant
//!   rather than the type's default. OpenJDK 27 (HotSpot) applies the
//!   attribute to every static field, final or not, and stores an `int`
//!   constant into a narrower field as `i2b`/`i2s`/`i2c` would, and into a
//!   `boolean` as its lowest bit (a hand-made class with 300, 70000, -1 and 2
//!   in `byte`, `short`, `char` and `boolean` fields reads 44, 4464, 65535 and
//!   0). A constant whose pool entry does not fit the field's type is a
//!   format error the JVM refuses at load; it is left unassigned here.
//!
//! * A `@Mixin` class applied to exactly one jar class has no initialization of its
//!   own: Mixin moves its static fields onto the target and appends its `<clinit>`
//!   to the target's (`MixinApplicatorStandard.appendInsns`, before the target
//!   `<clinit>`'s first `RETURN`). Touching the mixin's statics initializes the
//!   target, and the target's initialization runs its own `<clinit>`, then each such
//!   mixin's in apply order, as one initializer: a throw from either makes the
//!   target erroneous. Mixins on host-modelled game classes (whose initializers ran
//!   in the game, not here) and multi-target mixins keep their own initialization.
//!
//! * A jar class a rejected mixin (`InvalidMixinException`) of a `required` Mixin
//!   config targets never loads in real Fabric: Mixin rethrows, and Knot fails the
//!   class load with `RuntimeException: Mixin transformation of <class> failed`.
//!   The jar's own references to it are counted where they resolve it
//!   (`mixin_class_loading.rs`); an initialization that still reaches it is refused
//!   here (a later load's behavior is not modelled), or counted when the failure
//!   depends on a config plugin answer that is not known.
//!
//! * A class nothing here can see (not in the jar or a linked library, and no model
//!   knows it) still has a `<clinit>` that Java runs on the first `getstatic`,
//!   `putstatic`, `new` or `invokestatic`. Its body is unknown: it takes no arguments
//!   but reaches every static, so its first trigger taints what an opaque no-argument
//!   static call would (#716). Later triggers do not run it again, and a class an
//!   opaque call initialized earlier was tainted by that call. A static access counts
//!   itself and `invokestatic` counts its call; `new` and a superclass count the
//!   `<clinit>` (an omitted class's constructor is not itself counted). A constructor
//!   reference triggers it as `new` does, before its arguments are checked or unboxed. A
//!   field a jar class inherits from a supertype outside the jar triggers that supertype
//!   on its first access. An omitted superinterface of a jar class, a lambda or a proxy
//!   counts its `<clinit>` and taints: that it declares no default method cannot be
//!   known. A static access the host refuses to count records nothing as run.
//! * No value is read back from an omitted class's static: which field of an omitted
//!   hierarchy a write names, and what its code did since, cannot be known. The stored
//!   value only stays reachable for later taint. Likewise a jar superclass's field that
//!   the accessing class does not inherit (private, or package-private across packages),
//!   behind an omitted superinterface: the name can then only mean that interface's
//!   field. An inherited one is the field, since `javac` rejects the ambiguity.
//!
//! The state lives in the runtime's initialized-class set, which the host
//! persists between entrypoints and callbacks. An erroneous class is recorded
//! there under a key no internal class name can collide with (it starts with a
//! NUL), so the existing persistence carries it unchanged.

use super::*;

/// Prefix of an erroneous-class record in the initialized-class set:
/// `\0erroneous\0<internal name>\0<cause>`.
const ERRONEOUS_PREFIX: &str = "\u{0}erroneous\u{0}";
/// Whether an initialized-class set entry is an erroneous-class record.
pub(crate) fn is_erroneous_record(entry: &str) -> bool {
    entry.starts_with(ERRONEOUS_PREFIX)
}

/// Prefix of the record that an omitted class's initializer was already triggered:
/// `\0omitted\0<internal name>\0<member>`.
const OMITTED_PREFIX: &str = "\u{0}omitted\u{0}";
/// Libraries and JDK packages outside `host_models_class` that some model answers
/// members of. None of them can name a mod's classes, so their initializers reach no
/// mod state.
const MODELLED_LIBRARY_ROOTS: &[&str] = &[
    "com/electronwill/nightconfig/",
    "com/llamalad7/mixinextras/",
    "com/supermartijn642/configlib/",
    "dev/isxander/yacl3/",
    "io/netty/",
    "me/lucko/fabric/",
    "me/shedaniel/autoconfig/",
    "org/apache/commons/",
    "org/apache/maven/",
    "org/lwjgl/",
    "org/objectweb/asm/",
    "org/spongepowered/",
    "org/w3c/",
    "org/xml/",
];
/// What a static access of an omitted class, or of a jar class that may inherit the
/// field from one, triggered ([`Runtime::initialize_for_static`]).
#[derive(Default)]
pub(super) struct StaticTrigger {
    /// Whether an omitted class is, or may be, the field's declarer.
    pub(super) omitted: bool,
    /// The trigger records this access added.
    records: Vec<String>,
}

/// The cause tag of a class whose `<clinit>` threw a Java exception.
const JAVA_FAILURE: &str = "java";
/// The cause tag prefix of a class whose `<clinit>` the interpreter refused.
const REFUSED_FAILURE: &str = "refused:";
/// The longest refusal text an erroneous record keeps, in chars.
const MAX_REFUSAL_CHARS: usize = 512;
/// Superinterfaces one class initialization walks at most.
const MAX_INITIALIZED_SUPERINTERFACES: usize = 256;

fn class_initializer(class: &str) -> MethodRef {
    MethodRef {
        owner: class.to_owned(),
        name: "<clinit>".to_owned(),
        descriptor: "()V".to_owned(),
    }
}

/// `(name, descriptor, value)` of every static field of a class file that has
/// a `ConstantValue` attribute whose constant fits the field's type. The value
/// is `None` for a `String` constant over a lone surrogate (`Cp::LossyString`,
/// #447): the field has that constant, which no value here can stand for.
fn static_constant_values(
    file: &ClassFile,
) -> Result<Vec<(String, String, Option<Value>)>, NativeError> {
    let mut reader = file.reader_after_pool().ok_or(NativeError::Truncated)?;
    let pool = &file.pool;
    reader.skip(6)?; // access, this, super
    let interfaces = reader.u2()? as usize;
    reader.skip(interfaces * 2)?;
    let mut constants = Vec::new();
    for _ in 0..reader.u2()? {
        let access = reader.u2()?;
        let name = utf8(pool, reader.u2()?)?;
        let descriptor = utf8(pool, reader.u2()?)?;
        for _ in 0..reader.u2()? {
            let attribute = utf8(pool, reader.u2()?)?;
            let length = reader.u4()? as usize;
            if access & 0x0008 == 0 || attribute != "ConstantValue" || length != 2 {
                reader.skip(length)?;
                continue;
            }
            let index = reader.u2()?;
            if descriptor == "Ljava/lang/String;"
                && matches!(pool.get(index as usize), Some(Cp::LossyString))
            {
                constants.push((name.clone(), descriptor.clone(), None));
            } else if let Some(value) = constant_for_field(pool, index, &descriptor) {
                constants.push((name.clone(), descriptor.clone(), Some(value)));
            }
        }
    }
    Ok(constants)
}

/// The value a `ConstantValue` pool entry gives a field of `descriptor`
/// (JVMS §4.7.2's table), narrowed as HotSpot stores it; `None` when the
/// entry's kind does not match the type.
fn constant_for_field(pool: &[Cp], index: u16, descriptor: &str) -> Option<Value> {
    let int = match pool.get(index as usize) {
        Some(Cp::Integer(value)) => Some(*value),
        _ => None,
    };
    Some(match descriptor {
        "I" => Value::Int(int?),
        "S" => Value::Int(i32::from(int? as i16)),
        "C" => Value::Int(i32::from(int? as u16)),
        "B" => Value::Int(i32::from(int? as i8)),
        "Z" => Value::Int(int? & 1),
        "J" => match pool.get(index as usize)? {
            Cp::Long(value) => Value::Long(*value),
            _ => return None,
        },
        "F" => match pool.get(index as usize)? {
            Cp::Float(value) => Value::Float(f64::from(*value)),
            _ => return None,
        },
        "D" => match pool.get(index as usize)? {
            Cp::Double(value) => Value::Float(*value),
            _ => return None,
        },
        "Ljava/lang/String;" => match pool.get(index as usize)? {
            Cp::String(_) => constant_value(pool, index).ok()?,
            _ => return None,
        },
        _ => return None,
    })
}

/// The key prefix every record for `class` starts with.
fn erroneous_class_prefix(class: &str) -> String {
    format!("{ERRONEOUS_PREFIX}{class}\u{0}")
}

/// The binary name the JVM's messages use: `a.b.Outer$Inner`.
fn binary_name(class: &str) -> String {
    class.replace('/', ".")
}

/// Whether a class-file access word names an interface.
fn is_interface(file: &ClassFile) -> bool {
    jdk_model::class_access_flags(file).is_some_and(|flags| flags & 0x0200 != 0)
}

/// Whether an interface declares a default method: one with a body that is
/// neither static nor its initializer.
fn declares_default_method(file: &ClassFile) -> bool {
    file.methods
        .iter()
        .any(|method| method.code.is_some() && !method.is_static() && method.name != "<clinit>")
}

impl<H: Host> Runtime<'_, H> {
    /// Whether nothing knows `class`: not the jar, a linked library or a model.
    pub(crate) fn is_omitted_class(&self, class: &str) -> bool {
        !host_models_class(class)
            && !jvm_dispatch::library_modelled(class)
            && !MODELLED_LIBRARY_ROOTS
                .iter()
                .any(|root| class.starts_with(root))
            && !class.starts_with('[')
            && !self.host.models_class(class)
            && !self.has_class(class)
    }

    /// Taint what an omitted class's `<clinit>` can reach, on the first trigger only
    /// (module docs). `member` is the static field accessed (`name:descriptor`), or
    /// empty for `new` and a supertype, which have no access to count, so the
    /// `<clinit>` is counted here. Answers the record this trigger added.
    #[inline(never)]
    fn trigger_omitted_initializer(
        &mut self,
        class: &str,
        member: &str,
    ) -> Result<Option<String>, NativeError> {
        if !self.is_omitted_class(class) {
            return Ok(None);
        }
        let record = format!("{OMITTED_PREFIX}{class}\u{0}{member}");
        if self.initialized_classes.contains(&record) {
            return Ok(None);
        }
        let clinit = class_initializer(class);
        // A host may refuse the count: nothing is recorded as run then.
        if member.is_empty() {
            self.host.unknown_operand_call(&clinit)?;
        }
        std::sync::Arc::make_mut(&mut self.initialized_classes).insert(record.clone());
        self.post_dispatch_counted_taint(&clinit, false, true, None, &[], &Value::Void);
        Ok(Some(record))
    }

    /// The initialization a `getstatic` or `putstatic` of `field` triggers. Which
    /// class of an omitted hierarchy declares a field is not known, so the first access
    /// of each field counts as a first trigger. `merged` is the runtime's own slot for
    /// a mixin's static, which no supertype declares. The access that follows counts
    /// itself: pass its result to [`Self::settle_static_access`].
    pub(super) fn initialize_for_static(
        &mut self,
        class: &str,
        field: &MethodRef,
        merged: bool,
    ) -> Result<StaticTrigger, NativeError> {
        let mut trigger = StaticTrigger::default();
        let declarers = if self.has_class(class) {
            self.ensure_initialized(class)?;
            if merged {
                return Ok(trigger);
            }
            self.outside_field_supertypes(class, field)
        } else if self.is_omitted_class(class) {
            vec![class.to_owned()]
        } else {
            return Ok(trigger);
        };
        for declarer in declarers {
            trigger.omitted |= self.is_omitted_class(&declarer);
            let member = format!("{}:{}", field.name, field.descriptor);
            trigger
                .records
                .extend(self.trigger_omitted_initializer(&declarer, &member)?);
        }
        Ok(trigger)
    }

    /// A static access the host refused to count never happened: forget its triggers, so
    /// a later run on a host that counts taints again.
    pub(super) fn settle_static_access<T>(
        &mut self,
        trigger: &StaticTrigger,
        access: Result<T, NativeError>,
    ) -> Result<T, NativeError> {
        if matches!(access, Err(NativeError::UnknownHostCall(_))) {
            let initialized = std::sync::Arc::make_mut(&mut self.initialized_classes);
            for record in &trigger.records {
                initialized.remove(record);
            }
        }
        access
    }

    /// The class a `getstatic` or `putstatic` of `symbolic` names. A jar superclass's
    /// field the named class does not inherit, searched after an omitted superinterface,
    /// stays the symbolic class's: the interface may declare the one Java finds (module
    /// docs).
    pub(super) fn static_field_owner(&self, symbolic: &MethodRef) -> String {
        let owner = self.field_owner(symbolic);
        if owner != symbolic.owner
            && !self.inherits_field(&symbolic.owner, &owner, symbolic)
            && self
                .outside_field_supertypes(&symbolic.owner, symbolic)
                .iter()
                .any(|supertype| self.is_omitted_class(supertype))
        {
            return symbolic.owner.clone();
        }
        owner
    }

    /// Whether `class` inherits `field` of its ancestor `declarer`: public or protected,
    /// or package-private with the whole chain in the declarer's package.
    fn inherits_field(&self, class: &str, declarer: &str, field: &MethodRef) -> bool {
        let Some(declared) = self.class(declarer).and_then(|file| {
            file.fields.iter().find(|declared| {
                declared.name == field.name && declared.descriptor == field.descriptor
            })
        }) else {
            return true;
        };
        if declared.access & 0x0005 != 0 {
            return true;
        }
        if declared.access & 0x0002 != 0 {
            return false;
        }
        let package = |name: &str| name.rsplit_once('/').map(|(package, _)| package.to_owned());
        let mut current = class.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            if current == declarer {
                return true;
            }
            if package(&current) != package(declarer) {
                return false;
            }
            let Some(file) = self.class(&current) else {
                break;
            };
            current = file.super_name.clone();
        }
        true
    }

    /// The supertypes outside every jar that JVMS §5.4.3.2 searches for `field` from
    /// jar class `class` before a jar class declares it; empty when `class` does.
    fn outside_field_supertypes(&self, class: &str, field: &MethodRef) -> Vec<String> {
        let mut outside = Vec::new();
        let Some(mut file) = self.class(class) else {
            return outside;
        };
        if declares_field(file, field) {
            return outside;
        }
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let mut pending = file.interface_names();
            while let Some(interface) = pending.pop() {
                if seen.len() >= MAX_INITIALIZED_SUPERINTERFACES || !seen.insert(interface.clone())
                {
                    continue;
                }
                match self.class(&interface) {
                    Some(declared) => pending.extend(declared.interface_names()),
                    None => outside.push(interface),
                }
            }
            if file.super_name.is_empty() {
                break;
            }
            let Some(above) = self.class(&file.super_name) else {
                outside.push(file.super_name.clone());
                break;
            };
            if declares_field(above, field) {
                break;
            }
            file = above;
        }
        outside
    }

    /// Initialize a jar-owned class before its first active use, following
    /// the rules in this module's documentation. A class neither the jar nor a
    /// linked library declares has nothing to run here; an omitted one taints what
    /// its initializer can reach.
    pub(super) fn ensure_initialized(&mut self, class: &str) -> Result<(), NativeError> {
        if !self.has_class(class) {
            self.trigger_omitted_initializer(class, "")?;
            return Ok(());
        }
        // An applied mixin's statics are its jar target's (module docs).
        if let Some(target) = self.merged_initializer_owner(class) {
            return self.ensure_initialized(&target);
        }
        self.refuse_failed_mixin_target(class)?;
        if let Some(cause) = self.erroneous_cause(class) {
            return Err(erroneous_access(class, &cause));
        }
        // Done, or in progress on this (the only) thread: either way the JVM
        // returns at once.
        if self.initialized_classes.contains(class) {
            return Ok(());
        }
        std::sync::Arc::make_mut(&mut self.initialized_classes).insert(class.to_owned());
        // Step 6: the `ConstantValue` statics, before anything else runs.
        self.assign_constant_values(class)?;
        let supertypes = self.initialize_supertypes(class);
        let outcome = match supertypes {
            // A supertype's failure is this class's failure, propagated as is.
            Err(error) => Err(error),
            Ok(()) => self
                .run_class_initializer(class)
                .and_then(|()| self.run_merged_mixin_initializers(class))
                .map_err(|error| match error {
                    NativeError::UncaughtException {
                        class: thrown,
                        message,
                        frame,
                    } => wrap_initializer_throw(self.classes, &self.linked, thrown, message, frame),
                    other => other,
                }),
        };
        if let Err(error) = &outcome {
            let initialized = std::sync::Arc::make_mut(&mut self.initialized_classes);
            initialized.remove(class);
            let cause = match error {
                NativeError::UncaughtException { .. } => JAVA_FAILURE.to_owned(),
                refusal => {
                    let text: String = refusal
                        .to_string()
                        .chars()
                        .take(MAX_REFUSAL_CHARS)
                        .collect();
                    format!("{REFUSED_FAILURE}{text}")
                }
            };
            initialized.insert(format!("{}{cause}", erroneous_class_prefix(class)));
        }
        outcome
    }

    /// JVMS §5.5 step 6 (module docs): each static field's `ConstantValue`.
    /// The constant is not written into `static_fields`: a read of a field no
    /// one stored answers it from the class's bytes ([`Self::static_constant`],
    /// `getstatic` and reflection), so constants never enter the persistent
    /// class state a host keeps and bounds (#195 review: a class with a
    /// thousand constants used to fill it). A final constant is never written
    /// after preparation (javac inlines it and emits no `putstatic`).
    fn assign_constant_values(&mut self, class: &str) -> Result<(), NativeError> {
        let Some(file) = self.class(class) else {
            return Ok(());
        };
        if !file.raw.is_empty() {
            // Validate the attributes now, as preparation would.
            static_constant_values(file)?;
        }
        Ok(())
    }

    /// A static field's stored value, else its `ConstantValue` (constants are
    /// never stored); `None` when neither.
    pub(crate) fn stored_static(
        &self,
        field: &crate::runtime::MethodRef,
    ) -> Result<Option<Value>, NativeError> {
        match self.static_fields.get(&Self::static_field_key(field)) {
            Some(value) => Ok(Some(value.clone())),
            None => self.static_constant(&field.owner, &field.name, &field.descriptor),
        }
    }

    /// The `ConstantValue` of static field `name descriptor` of `class`, if it
    /// has one: what preparation gives it before `<clinit>`.
    pub(crate) fn static_constant(
        &self,
        class: &str,
        name: &str,
        descriptor: &str,
    ) -> Result<Option<Value>, NativeError> {
        let Some(file) = self.class(class) else {
            return Ok(None);
        };
        if file.raw.is_empty() {
            return Ok(None);
        }
        match static_constant_values(file)?
            .into_iter()
            .find(|(field, desc, _)| field == name && desc == descriptor)
        {
            Some((_, _, Some(value))) => Ok(Some(value)),
            // javac inlines a constant variable, so only reflection or
            // hand-made bytecode reads this one: refuse it by name rather
            // than answer a `null` or the replaced text.
            Some((_, _, None)) => Err(NativeError::UnknownHostCall(
                crate::runtime::lossy_string_constant_call(),
            )),
            None => Ok(None),
        }
    }

    /// The recorded cause of an erroneous class, or `None`.
    fn erroneous_cause(&self, class: &str) -> Option<String> {
        let prefix = erroneous_class_prefix(class);
        self.initialized_classes
            .range(prefix.clone()..)
            .next()
            .and_then(|key| key.strip_prefix(&prefix))
            .map(str::to_owned)
    }

    /// JVMS §5.5 step 7: the superclass, then the superinterfaces
    /// ([`Self::initialize_superinterfaces`]). Nothing for an interface.
    fn initialize_supertypes(&mut self, class: &str) -> Result<(), NativeError> {
        let Some(file) = self.class(class) else {
            return Ok(());
        };
        if is_interface(file) {
            return Ok(());
        }
        let super_name = file.super_name.clone();
        let interfaces = file.interface_names();
        if !super_name.is_empty() && super_name != class {
            self.ensure_initialized(&super_name)?;
        }
        self.initialize_superinterfaces(interfaces)
    }

    /// The initialization of the class Java makes for a lambda or method reference:
    /// `interfaces` is its comma-separated list (`callback_marker.rs`). Java throws what
    /// fails here as the cause of an `InternalError`
    /// ([`Self::lambda_initialization_error`]).
    #[inline(never)]
    pub(super) fn initialize_lambda_interfaces(
        &mut self,
        interfaces: &str,
    ) -> Result<(), NativeError> {
        let interfaces = interfaces.split(',').filter(|name| !name.is_empty());
        self.initialize_superinterfaces(interfaces.map(str::to_owned).collect())
            .or_else(|error| match error {
                NativeError::UncaughtException {
                    class,
                    message,
                    frame,
                } => Err(self.lambda_initialization_error(&class, message, frame.as_deref())?),
                other => Err(other),
            })
    }

    /// The `InternalError` Java throws for a lambda class whose initialization threw
    /// `class`: its cause is that throwable (the thrown object itself when the jar
    /// threw it), and its message the cause's `toString()`, which a jar throwable
    /// may override (`Throwable(Throwable)`).
    fn lambda_initialization_error(
        &mut self,
        class: &str,
        message: Option<String>,
        frame: Option<&str>,
    ) -> Result<NativeError, NativeError> {
        let cause = self.caught_throwable(class, message.clone(), frame);
        let jar =
            crate::runtime::jar_object::object_class(&cause).is_some_and(|class| self.jar_throwable(class));
        let text = if jar {
            match self.throwable_member(&cause, "toString")? {
                Value::Ref(text) => text,
                _ => None,
            }
        } else {
            let mut text = binary_name(class);
            if let Some(message) = message {
                text.push_str(": ");
                text.push_str(&message);
            }
            Some(text)
        };
        let error = self.new_object("java/lang/InternalError");
        if let Some(marker) = expect_ref(&error) {
            self.host.record_throwable(marker, text.clone());
            self.host.record_throwable_cause(marker, cause);
        }
        let origin = frame.map(|frame| jar_throwables::printed_frame(frame).to_owned());
        Ok(self.throw_filed(&error, text, origin))
    }

    /// Initialize, of `direct` and everything they extend, the interfaces that declare a
    /// default method (or are outside the jar, where that is not known): each one's
    /// superinterfaces before itself, left to right (JVMS §5.5 step 7). `direct` are the
    /// interfaces of a class, or of the class Java makes for a lambda or a proxy.
    pub(super) fn initialize_superinterfaces(
        &mut self,
        direct: Vec<String>,
    ) -> Result<(), NativeError> {
        // `true`: the interface's own superinterfaces are done.
        let mut pending: Vec<(String, bool)> =
            direct.into_iter().rev().map(|name| (name, false)).collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some((interface, expanded)) = pending.pop() {
            if expanded {
                self.ensure_initialized(&interface)?;
                continue;
            }
            if seen.len() >= MAX_INITIALIZED_SUPERINTERFACES || !seen.insert(interface.clone()) {
                continue;
            }
            let Some(file) = self.class(&interface) else {
                self.ensure_initialized(&interface)?;
                continue;
            };
            let extended = file.interface_names();
            if declares_default_method(file) {
                pending.push((interface, true));
            }
            pending.extend(extended.into_iter().rev().map(|name| (name, false)));
        }
        Ok(())
    }

    /// The jar class whose initialization stands for `class`'s, when `class` is a
    /// `@Mixin` applied to that one jar target (module docs). The annotation check keeps
    /// the mixin index out of every other class's initialization check.
    #[inline(never)]
    fn merged_initializer_owner(&self, class: &str) -> Option<String> {
        let is_mixin = self.class(class).is_some_and(|file| {
            file.annotations
                .iter()
                .any(|annotation| annotation.descriptor == MIXIN_ANNOTATION_DESCRIPTOR)
        });
        if !is_mixin {
            return None;
        }
        self.merged_initializer_target(class)
            .filter(|target| target != class)
    }

    /// Refuse a jar class a `required` Mixin config's rejected mixin targets (module
    /// docs): real Fabric fails its class load with a `RuntimeException` from Knot, and
    /// what a later load does is not modelled, so this is a refusal, not a Java throw.
    /// The jar's own references to the class are counted before they get here
    /// (`mixin_class_loading.rs`); this is what is left, a load the jar's code does not
    /// resolve itself. A failure that depends on a config plugin answer that is not known
    /// is counted instead, and the class initialises.
    #[inline(never)]
    fn refuse_failed_mixin_target(&mut self, class: &str) -> Result<(), NativeError> {
        let Some(failure) = self.required_mixin_failure(class) else {
            return Ok(());
        };
        if !failure.certain {
            return self
                .host
                .unknown_operand_call(&crate::runtime::MethodRef {
                    owner: class.to_owned(),
                    name: "<load>".to_owned(),
                    descriptor: "()V".to_owned(),
                })
                .map(|_| ());
        }
        Err(NativeError::Metadata(format!(
            "jar class {class} fails to load: {}; Mixin rethrows for a required config and Fabric's Knot throws \"Mixin transformation of {} failed\"",
            failure.reason,
            class.replace('/', ".")
        )))
    }

    /// The `<clinit>` of every mixin Mixin appends to `class`'s, in apply order, after
    /// `class`'s own (module docs). An apply order this runtime cannot read exactly
    /// (initializers from more than one jar) is counted, then run in name order.
    #[inline(never)]
    fn run_merged_mixin_initializers(&mut self, class: &str) -> Result<(), NativeError> {
        let (mixins, exact) = self.merged_initializers(class);
        if !exact {
            self.host.unknown_operand_call(&crate::runtime::MethodRef {
                owner: class.to_owned(),
                name: "<clinit>".to_owned(),
                descriptor: "()V".to_owned(),
            })?;
        }
        for mixin in mixins {
            self.invoke(&mixin, "<clinit>", "()V", None, &[])?;
        }
        Ok(())
    }

    /// Run a class's own `<clinit>`, when it has one.
    fn run_class_initializer(&mut self, class: &str) -> Result<(), NativeError> {
        if self
            .class(class)
            .and_then(|file| file.method("<clinit>", "()V"))
            .is_some()
        {
            self.invoke(class, "<clinit>", "()V", None, &[])?;
        }
        Ok(())
    }
}

/// What the first access sees when a `<clinit>` throws: the throw itself when
/// it is an `Error`, otherwise `ExceptionInInitializerError` (whose message is
/// null). The wrapped cause stays in the diagnostic's frame text, as the
/// JVM's `Caused by:` line does.
fn wrap_initializer_throw(
    classes: &BTreeMap<String, ClassFile>,
    linked: &LinkedClassTable,
    thrown: String,
    message: Option<String>,
    frame: Option<String>,
) -> NativeError {
    if exception_is_subtype(classes, linked, &thrown, "java/lang/Error") {
        return NativeError::UncaughtException {
            class: thrown,
            message,
            frame,
        };
    }
    let mut cause = binary_name(&thrown);
    if let Some(message) = &message {
        cause.push_str(": ");
        cause.push_str(message);
    }
    let frame = match frame {
        Some(frame) => format!("{frame}; caused by {cause}"),
        None => format!("caused by {cause}"),
    };
    NativeError::UncaughtException {
        class: "java/lang/ExceptionInInitializerError".into(),
        message: None,
        frame: Some(frame),
    }
}

/// What a later access to an erroneous class sees.
fn erroneous_access(class: &str, cause: &str) -> NativeError {
    match cause.strip_prefix(REFUSED_FAILURE) {
        Some(refusal) => NativeError::Metadata(format!(
            "class {} failed to initialize earlier: {refusal}",
            binary_name(class)
        )),
        None => NativeError::UncaughtException {
            class: "java/lang/NoClassDefFoundError".into(),
            message: Some(format!("Could not initialize class {}", binary_name(class))),
            frame: None,
        },
    }
}
