//! Whether any mod class can store into an array a game object handed out (w1220-p1b, P3's
//! follow-up F-1).
//!
//! An `@Accessor` getter that returns an array hands every caller the game object's own array,
//! not a copy: ferritecore's `StateHolderAccess.getPropertyKeys()` returns `StateHolder`'s
//! private final `propertyKeys`. A store through that reference would change a state graph Decaf
//! has already answered, so P3's graph proof (`hotspot_api/blocks/hooks.rs`, `graph_inputs_kept`)
//! counts every graph while such an accessor is selected, unless this module proves that nothing
//! in the pack stores into the array.
//!
//! # The proof
//!
//! The launcher feeds every class of every jar on the mod class path to [`PackScan::add`]
//! (`decaf-hotspot` `mixin::game`: nested jars, libraries and Fabric API's own modules included,
//! straight from the jars). [`PackScan::never_stored`] then follows the array from the accessor
//! and from the game field behind it, which a class tweaker or access widener can open to any
//! mod, through the whole pack, as a fixpoint over a per-method dataflow ([`flow`]) in which
//! each local and stack word either may be the array or cannot be. The array may only:
//!
//! * be read (`aaload`, `arraylength`), compared, cast, or tested;
//! * be handed to a JDK method pinned as reading only ([`READERS`]), or cloned (a new array);
//! * be stored in a field, returned (not from a method that may override game or JDK code), or
//!   passed to a mod method the call names, each declared with exactly the array's type. That
//!   field, result or parameter is then the array too, everywhere in the pack.
//!
//! Anything else fails the proof: `aastore` into it, keeping it in another array, any other JDK or
//! game call, an `invokeinterface` or `invokedynamic` argument (a lambda's body has another
//! name), a position declared `Object`, `Object[]` or anything but the exact type, a method handle
//! on a member that carries it, and code the dataflow cannot follow.
//!
//! The exact-type rule is what makes the scan complete. A class can only touch the array by naming
//! a member whose descriptor contains the array's type, so its constant pool holds that type's
//! text; [`PackScan::add`] keeps exactly those classes, and an unreadable class fails the proof.
//! Fields and results are matched by name and descriptor under *any* owner, which covers
//! inheritance, overriding and `@Shadow` spellings; so do virtual calls' parameters.
//!
//! A Mixin woven into a class that holds the array could reach it without naming the type
//! (`@Coerce`), so the proof also fails when any Mixin in the pack, selected or not, targets one.
//! It fails too when a Mixin's own code holds the array: another Mixin on the same target could
//! reach into the merged method.
//!
//! What this does not see is what no check on Mixins or classes sees: reflection, `Unsafe`, JNI,
//! and classes generated at run time, the same scope `graph_inputs_kept` states for itself.
use crate::runtime::reference_identity::{fixed_effect, successors, words};
use crate::runtime::{ClassFile, Cp, MethodRef};
use std::collections::{BTreeMap, BTreeSet};

const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";

/// JDK methods that only read the elements of the array argument, by `(owner, name, descriptor)`
/// (JDK 25 source): `Arrays.toString` and `Arrays.hashCode` loop over it calling each element's
/// `toString`/`hashCode`, and `Arrays.copyOf` allocates another array and copies into that.
const READERS: &[(&str, &str, &str)] = &[
    (
        "java/util/Arrays",
        "toString",
        "([Ljava/lang/Object;)Ljava/lang/String;",
    ),
    ("java/util/Arrays", "hashCode", "([Ljava/lang/Object;)I"),
    (
        "java/util/Arrays",
        "copyOf",
        "([Ljava/lang/Object;I)[Ljava/lang/Object;",
    ),
];

/// The most abstract states one method may take before its dataflow gives up.
const MAX_STEPS: usize = 200_000;
/// The most rounds of the pack fixpoint: each adds at least one carrying member.
const MAX_ROUNDS: usize = 64;

/// Feed every policy constant of this module into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"array_alias-v3");
    sink(&(MAX_STEPS as u64).to_be_bytes());
    sink(&(MAX_ROUNDS as u64).to_be_bytes());
    for &(owner, name, desc) in READERS {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(desc.as_bytes());
    }
}

/// One accessor method that hands out a game object's array.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ArrayAccessor {
    /// The accessor Mixin, internal name.
    pub mixin: String,
    pub name: String,
    /// `()[L...;`
    pub descriptor: String,
    /// The target field it reads; empty when the summary does not name one.
    pub field: String,
}

impl ArrayAccessor {
    /// The array's type, when it is one [`PackScan`] can follow: one dimension of a game class.
    /// (`Object[]` and other common types would keep half the pack, and an array of arrays hands
    /// out arrays again.)
    pub fn array(&self) -> Option<&str> {
        self.descriptor
            .strip_prefix("()")
            .filter(|t| t.starts_with("[Lnet/minecraft/") && t.ends_with(';'))
    }
}

/// The classes of the launch's jars that can name one of the arrays, and every Mixin's targets.
#[derive(Debug)]
pub struct PackScan {
    arrays: Vec<String>,
    /// Methods whose every declaration is asked for ([`Self::declaring`]), by name and descriptor.
    watched: BTreeSet<(String, String)>,
    /// Watched names a lambda implements, with the first class seen to.
    lambdas: BTreeMap<String, String>,
    classes: Vec<ClassFile>,
    /// Every class some Mixin of the pack targets.
    mixed: BTreeSet<String>,
    /// Direct non-`java/lang/Object` superclasses and superinterfaces of every class in the pack,
    /// so [`Self::check_hierarchy_in_pack`] can find pack implementors that inherit a watched
    /// method from outside the pack without declaring it, and `apply_code.rs` every override.
    parents: BTreeMap<String, BTreeSet<String>>,
    /// A class whose parents could not be read.
    parents_unread: Option<String>,
    /// Classes read, for the launch's log.
    seen: usize,
    /// Why the scan cannot prove anything: a class or jar that could not be read.
    unread: Option<String>,
    /// A class whose constant pool names both `Bootstrap` and `bootStrap`.
    bootstrap: Option<String>,
    /// A class that may store `CommandSourceStack.silent` ([`crate::runtime::source_silent`]).
    silent_store: Option<String>,
    /// A class that may replace the client's default `Language` ([`crate::runtime::default_language`]).
    language_store: Option<String>,
    /// A class that may write the brush's dispenser behavior ([`crate::runtime::dispenser_brush`]).
    brush_write: Option<String>,
    /// A class that may store the potion's crafting remainder ([`crate::runtime::potion_remainder`]).
    remainder_write: Option<String>,
}

impl PackScan {
    pub fn new(arrays: impl IntoIterator<Item = String>) -> Self {
        Self {
            arrays: arrays.into_iter().collect(),
            watched: BTreeSet::new(),
            lambdas: BTreeMap::new(),
            classes: Vec::new(),
            mixed: BTreeSet::new(),
            parents: BTreeMap::new(),
            parents_unread: None,
            seen: 0,
            unread: None,
            bootstrap: None,
            silent_store: None,
            language_store: None,
            brush_write: None,
            remainder_write: None,
        }
    }

    /// The direct parents of every class of the pack, `java/lang/Object` left out. An error when the
    /// scan is not complete or read nothing.
    pub(crate) fn hierarchy(&self) -> Result<&BTreeMap<String, BTreeSet<String>>, String> {
        match &self.unread {
            Some(why) => Err(why.clone()),
            None if self.seen == 0 => Err("no class of the pack was read".into()),
            None => match &self.parents_unread {
                Some(class) => Err(format!("unreadable parents in {class}")),
                None => Ok(&self.parents),
            },
        }
    }

    /// Also keep every class whose constant pool names one of `methods`, for [`Self::declaring`].
    pub fn watch(mut self, methods: impl IntoIterator<Item = (String, String)>) -> Self {
        self.watched.extend(methods);
        self
    }

    /// Every class of the pack that declares `name` with `descriptor`, a watched method. An error
    /// when the scan is not complete, or when a lambda somewhere implements a method of that
    /// name, whose body is under another.
    pub(crate) fn declaring(
        &self,
        name: &str,
        descriptor: &str,
    ) -> Result<Vec<&ClassFile>, String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if !self
            .watched
            .iter()
            .any(|(n, d)| n == name && d == descriptor)
        {
            return Err(format!("no scan looked for {name}{descriptor}"));
        }
        if let Some(class) = self.lambdas.get(name) {
            return Err(format!("{class} implements {name} by a lambda"));
        }
        Ok(self
            .classes
            .iter()
            .filter(|file| file.method(name, descriptor).is_some())
            .collect())
    }

    /// Whether `root` and every transitive subtype of `root` in the pack have their entire
    /// superclass and superinterface closure inside the pack (`lookup` answers every ancestor other
    /// than `java/lang/Object`). Fails closed if the scan is incomplete or any subtype inherits
    /// from a non-pack class or interface (which could supply a watched method without the subtype
    /// declaring it).
    pub(crate) fn check_hierarchy_in_pack<'a>(
        &self,
        root: &str,
        lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    ) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if lookup(root).is_none() {
            return Err(format!("{root} is not a class of the pack"));
        }
        // Reverse map: direct parent -> direct pack subtypes.
        let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (child, supers) in &self.parents {
            for parent in supers {
                children
                    .entry(parent.as_str())
                    .or_default()
                    .push(child.as_str());
            }
        }
        let mut subtypes: BTreeSet<&str> = BTreeSet::from([root]);
        let mut queue: Vec<&str> = vec![root];
        while let Some(current) = queue.pop() {
            if let Some(direct) = children.get(current) {
                for &sub in direct {
                    if subtypes.insert(sub) {
                        queue.push(sub);
                    }
                }
            }
        }
        let mut visited: BTreeSet<String> = BTreeSet::new();
        for sub in subtypes {
            if !visited.insert(sub.to_owned()) {
                continue;
            }
            let mut up: Vec<String> = vec![sub.to_owned()];
            while let Some(class) = up.pop() {
                let mut direct_parents: BTreeSet<String> = BTreeSet::new();
                if let Some(scanned) = self.parents.get(&class) {
                    direct_parents.extend(scanned.iter().cloned());
                }
                if let Some(file) = lookup(&class) {
                    if !file.super_name.is_empty() && file.super_name != "java/lang/Object" {
                        direct_parents.insert(file.super_name.to_string());
                    }
                    direct_parents.extend(file.interfaces().iter().cloned());
                }
                for parent in direct_parents {
                    if parent.is_empty() || parent == "java/lang/Object" {
                        continue;
                    }
                    if lookup(&parent).is_none() {
                        return Err(format!("{sub} inherits from non-pack type {parent}"));
                    }
                    if visited.insert(parent.clone()) {
                        up.push(parent);
                    }
                }
            }
        }
        Ok(())
    }

    /// One `.class` entry of a jar. Bytes that do not start with the class file magic define no
    /// class. A class with a constant pool or structure this cannot read fails the proof.
    pub fn add(&mut self, name: &str, bytes: &[u8]) {
        self.seen += 1;
        if !bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
            return;
        }
        let (mut mixin, mut names_array, mut names_watched) = (false, false, false);
        let (mut names_bootstrap, mut names_start) = (false, false);
        let mut source = crate::runtime::source_silent::Names::default();
        let mut language = crate::runtime::default_language::Names::default();
        let mut brush = crate::runtime::dispenser_brush::Names::default();
        let mut remainder = crate::runtime::potion_remainder::Names::default();
        let read = scan_pool_and_hierarchy(bytes, |text| {
            mixin |= text == MIXIN.as_bytes();
            // A class reference, or the name `Class.forName` takes. A Mixin's `@Mixin` value
            // is a descriptor, which is neither.
            names_bootstrap |= text == b"net/minecraft/server/Bootstrap"
                || text == b"net.minecraft.server.Bootstrap";
            names_start |= text == b"bootStrap";
            source.text(text);
            language.text(text);
            brush.text(text);
            remainder.text(text);
            // Most texts have no `[`: ask that first, the pack has some 88,000 classes.
            names_array |= text.contains(&b'[')
                && self
                    .arrays
                    .iter()
                    .any(|array| text.windows(array.len()).any(|w| w == array.as_bytes()));
            names_watched |= self.watched.iter().any(|(name, _)| name.as_bytes() == text);
        });
        let Some(hierarchy) = read else {
            self.fail(format!("unreadable constant pool in {name}"));
            return;
        };
        if hierarchy.is_none() {
            // Only these two ask for it.
            if !self.watched.is_empty() {
                self.fail(format!("unreadable parents in {name}"));
                return;
            }
            self.parents_unread.get_or_insert_with(|| name.to_owned());
        }
        if names_bootstrap && names_start {
            self.bootstrap.get_or_insert_with(|| name.to_owned());
        }
        if source.may_store(bytes) {
            self.silent_store.get_or_insert_with(|| name.to_owned());
        }
        if self.language_store.is_none() && language.may_replace(bytes) {
            self.language_store = Some(name.to_owned());
        }
        if self.brush_write.is_none() && brush.may_write(bytes) {
            self.brush_write = Some(name.to_owned());
        }
        if self.remainder_write.is_none() && remainder.may_write(bytes) {
            self.remainder_write = Some(name.to_owned());
        }
        if let Some((this_class, parents)) = hierarchy
            && !parents.is_empty()
        {
            self.parents.entry(this_class).or_default().extend(parents);
        }
        if !mixin && !names_array && !names_watched {
            return;
        }
        let Ok(file) = ClassFile::parse(bytes) else {
            self.fail(format!("unreadable class {name}"));
            return;
        };
        if let Some(tag) = file
            .annotations
            .iter()
            .find(|a| a.descriptor.as_str() == MIXIN)
        {
            self.mixed.extend(crate::runtime::mixin_target_owners(tag));
        }
        if names_watched {
            for index in (0u16..).take(file.pool.len()) {
                if let Ok(name) = file.invoke_dynamic_name(index)
                    && self.watched.iter().any(|(n, _)| *n == name)
                {
                    self.lambdas.insert(name, file.name.to_string());
                }
            }
        }
        if names_array || names_watched {
            self.classes.push(file);
        }
    }

    /// A jar, or an entry of one, that could not be read.
    pub fn fail(&mut self, why: String) {
        self.unread.get_or_insert(why);
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: PackScan) {
        self.classes.extend(other.classes);
        self.mixed.extend(other.mixed);
        self.lambdas.extend(other.lambdas);
        for (class, supers) in other.parents {
            self.parents.entry(class).or_default().extend(supers);
        }
        if let Some(class) = other.parents_unread {
            self.parents_unread.get_or_insert(class);
        }
        self.seen += other.seen;
        if let Some(class) = other.bootstrap {
            self.bootstrap.get_or_insert(class);
        }
        if let Some(class) = other.silent_store {
            self.silent_store.get_or_insert(class);
        }
        if let Some(class) = other.language_store {
            self.language_store.get_or_insert(class);
        }
        if let Some(class) = other.brush_write {
            self.brush_write.get_or_insert(class);
        }
        if let Some(class) = other.remainder_write {
            self.remainder_write.get_or_insert(class);
        }
        if let Some(why) = other.unread {
            self.fail(why);
        }
    }

    pub fn classes_seen(&self) -> usize {
        self.seen
    }

    /// Whether every jar and class handed to this scan was read cleanly.
    pub fn is_complete(&self) -> bool {
        self.unread.is_none()
    }

    /// Whether no class of the pack names `Bootstrap.bootStrap`, so that the server's `Main` makes
    /// the first call. A second call returns at once, even when the first one threw. A name the
    /// pack builds at run time is not seen.
    pub fn bootstrap_once(&self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if self.seen == 0 {
            return Err("no class was scanned".into());
        }
        match &self.bootstrap {
            Some(class) => Err(format!("{class} names Bootstrap.bootStrap")),
            None => Ok(()),
        }
    }

    /// Whether no class of the pack can store `CommandSourceStack.silent` by name, Carpet's own
    /// use of its setter aside ([`crate::runtime::source_silent`]).
    pub(crate) fn source_silent_unstored(&self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if self.seen == 0 {
            return Err("no class was scanned".into());
        }
        match &self.silent_store {
            Some(class) => Err(format!("{class} may store CommandSourceStack.silent")),
            None => Ok(()),
        }
    }

    /// Whether no class of the pack can replace the client's default `Language` by name before
    /// `LanguageManager` does ([`crate::runtime::default_language`]).
    pub(crate) fn language_uninjected(&self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if self.seen == 0 {
            return Err("no class was scanned".into());
        }
        match &self.language_store {
            Some(class) => Err(format!("{class} may replace the default Language")),
            None => Ok(()),
        }
    }

    /// Whether no class of the pack but the ones that were read can write the brush's entry of
    /// `DispenserBlock.DISPENSER_REGISTRY` by name ([`crate::runtime::dispenser_brush`]).
    pub(crate) fn brush_unwritten(&self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if self.seen == 0 {
            return Err("no class was scanned".into());
        }
        match &self.brush_write {
            Some(class) => Err(format!("{class} may write the brush's dispenser behavior")),
            None => Ok(()),
        }
    }

    /// Whether no class of the pack but the ones that were read can store the potion's crafting
    /// remainder by name, or put another item in `Items.POTION` ([`crate::runtime::potion_remainder`]).
    pub(crate) fn potion_remainder_unwritten(&self) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        if self.seen == 0 {
            return Err("no class was scanned".into());
        }
        match &self.remainder_write {
            Some(class) => Err(format!("{class} may store the potion's crafting remainder")),
            None => Ok(()),
        }
    }

    /// Whether nothing in the pack can store into the array `accessor` hands out (module docs).
    /// The error is the first reason it may.
    pub fn never_stored(&self, accessor: &ArrayAccessor) -> Result<(), String> {
        if let Some(why) = &self.unread {
            return Err(why.clone());
        }
        let array = accessor
            .array()
            .filter(|a| self.arrays.iter().any(|known| known == a))
            .ok_or_else(|| format!("{} is not an array type it follows", accessor.descriptor))?;
        if accessor.field.is_empty() {
            return Err("the accessor's field is unknown".into());
        }
        let mut carried = Carried {
            array,
            // Read by name where a tweaker opened it, or through a `@Shadow`.
            fields: BTreeSet::from([(accessor.field.clone(), array.to_owned())]),
            results: BTreeSet::from([(accessor.name.clone(), accessor.descriptor.clone())]),
            ..Default::default()
        };
        let mut holders = BTreeSet::new();
        for _ in 0..MAX_ROUNDS {
            let before = carried.len();
            for file in &self.classes {
                if carried.named_by(file) && self.class(file, &mut carried)? {
                    holders.insert(file.name.to_string());
                }
            }
            if carried.len() == before {
                return match holders.iter().find(|h| self.mixed.contains(*h)) {
                    Some(holder) => Err(format!("a mixin targets {holder}, which holds it")),
                    None => Ok(()),
                };
            }
        }
        Err("the array is carried through too many members".into())
    }

    /// One round over a class that names a carrying member. Whether the class holds the array:
    /// declares such a member, or has it in some frame.
    fn class(&self, file: &ClassFile, carried: &mut Carried<'_>) -> Result<bool, String> {
        for entry in &file.pool {
            let Cp::MethodHandle {
                reference_index, ..
            } = entry
            else {
                continue;
            };
            let member = file
                .method_ref(*reference_index)
                .or_else(|_| file.field_ref(*reference_index))
                .map_err(|_| format!("unreadable method handle in {}", file.name))?;
            if carried.carries(&member) {
                return Err(format!(
                    "{} takes a method handle on {}#{}",
                    file.name, member.owner, member.name
                ));
            }
        }
        let mut holds = file
            .fields
            .iter()
            .any(|f| carried.has_field(&f.name, &f.descriptor));
        for method in &file.methods {
            let (name, descriptor) = (method.name.to_string(), method.descriptor.to_string());
            let parameters = carried.parameters(file, &name, &descriptor);
            holds |=
                !parameters.is_empty() || carried.has_result(name.as_str(), descriptor.as_str());
            let Some(code) = method.code.as_deref() else {
                continue;
            };
            let is_static = method.access & 0x0008 != 0;
            let at = |why: String| format!("{}#{name}{descriptor}: {why}", file.name);
            let mut returned = false;
            let held = flow(
                file,
                (&name, &descriptor, is_static),
                code,
                &parameters,
                &mut |site| {
                    returned |= matches!(site, Site::Return);
                    self.site(site, carried, &descriptor)
                },
            )
            .map_err(at)?;
            if held
                && file
                    .annotations
                    .iter()
                    .any(|a| a.descriptor.as_str() == MIXIN)
            {
                return Err(at("a mixin's own code holds it".into()));
            }
            holds |= held;
            if returned {
                // Overriding a game or JDK method would hand the array to that code. Only a
                // class with no superclass and no interface of its own overrides nothing.
                let private = method.access & 0x0002 != 0;
                if !is_static
                    && !private
                    && (file.super_name != "java/lang/Object" || !file.interfaces().is_empty())
                {
                    return Err(at("returned from a method that may override another".into()));
                }
                carried.results.insert((name, descriptor));
            }
        }
        Ok(holds)
    }

    /// Judge one instruction that has the array as an operand, or may produce it.
    fn site(
        &self,
        site: Site<'_>,
        carried: &mut Carried<'_>,
        method: &str,
    ) -> Result<bool, String> {
        match site {
            Site::Get { field, .. } => Ok(carried.has_field(&field.name, &field.descriptor)),
            Site::Put { field, .. } => {
                if field.descriptor != carried.array {
                    return Err(format!(
                        "kept in {}#{} as {}",
                        field.owner, field.name, field.descriptor
                    ));
                }
                carried
                    .fields
                    .insert((field.name.clone(), field.descriptor.clone()));
                Ok(false)
            }
            Site::Return => {
                if crate::runtime::return_desc(method) != carried.array {
                    return Err("returned as another type".into());
                }
                Ok(false)
            }
            Site::Call {
                op,
                callee,
                receiver,
                arguments,
            } => {
                let result = carried.has_result(&callee.name, &callee.descriptor);
                let named = || format!("{}#{}{}", callee.owner, callee.name, callee.descriptor);
                if receiver {
                    // Object's own methods on an array, and its clone (JLS 10.7: a new array).
                    return if matches!(callee.name.as_str(), "clone" | "getClass" | "hashCode") {
                        Ok(false)
                    } else {
                        Err(format!("receiver of {}", named()))
                    };
                }
                if arguments.is_empty()
                    || READERS.iter().any(|&(o, n, d)| {
                        o == callee.owner && n == callee.name && d == callee.descriptor
                    })
                {
                    return Ok(result);
                }
                let types = crate::runtime::descriptor_arguments(&callee.descriptor);
                let declared = self.classes.iter().any(|c| {
                    c.name == callee.owner && c.method(&callee.name, &callee.descriptor).is_some()
                });
                // A lambda may implement an interface method under another name.
                if op == 0xb9 || !declared || arguments.iter().any(|&i| types[i] != carried.array) {
                    return Err(format!("passed to {}", named()));
                }
                // The exact method a static or special call names; any override of a virtual one.
                let owner = (op != 0xb6).then(|| callee.owner.clone());
                for index in arguments {
                    carried.parameters.insert((
                        owner.clone(),
                        callee.name.clone(),
                        callee.descriptor.clone(),
                        index,
                    ));
                }
                Ok(result)
            }
        }
    }
}

/// The members the array has reached so far: fields and results under any owner, parameters by
/// index.
#[derive(Default)]
struct Carried<'a> {
    array: &'a str,
    fields: BTreeSet<(String, String)>,
    results: BTreeSet<(String, String)>,
    /// Owner (`None`: any, for a virtual call), name, descriptor, argument index.
    parameters: BTreeSet<(Option<String>, String, String, usize)>,
}

impl Carried<'_> {
    fn len(&self) -> usize {
        self.fields.len() + self.results.len() + self.parameters.len()
    }

    fn has_field(&self, name: &str, descriptor: &str) -> bool {
        self.fields
            .iter()
            .any(|(n, d)| n == name && d == descriptor)
    }

    fn has_result(&self, name: &str, descriptor: &str) -> bool {
        self.results
            .iter()
            .any(|(n, d)| n == name && d == descriptor)
    }

    fn carries(&self, member: &MethodRef) -> bool {
        self.has_field(&member.name, &member.descriptor)
            || self.has_result(&member.name, &member.descriptor)
            || self
                .parameters
                .iter()
                .any(|(_, n, d, _)| *n == member.name && *d == member.descriptor)
    }

    /// Whether `file`'s constant pool names one of the members, so its code may touch one or its
    /// declarations be one.
    fn named_by(&self, file: &ClassFile) -> bool {
        let named = |name: &str| {
            file.pool
                .iter()
                .any(|entry| matches!(entry, Cp::Utf8(text) if text.as_str() == name))
        };
        self.fields.iter().any(|(n, _)| named(n))
            || self.results.iter().any(|(n, _)| named(n))
            || self.parameters.iter().any(|(_, n, _, _)| named(n))
    }

    /// The argument indices of `file`'s own `name descriptor` that may be the array.
    fn parameters(&self, file: &ClassFile, name: &str, descriptor: &str) -> BTreeSet<usize> {
        self.parameters
            .iter()
            .filter(|(owner, n, d, _)| {
                n == name && d == descriptor && owner.as_deref().is_none_or(|o| file.name == o)
            })
            .map(|(_, _, _, index)| *index)
            .collect()
    }
}

/// An instruction the pack fixpoint judges: it reads or writes a member, calls, or returns.
pub(crate) enum Site<'s> {
    /// A field read (any field: the answer says whether it yields the array), with whether the
    /// array is the object it reads from (never an array, but [`crate::runtime::plugin_edits`] follows a
    /// class instance).
    Get {
        field: &'s MethodRef,
        receiver: bool,
    },
    /// The array stored in a field, or a field stored in it (`receiver`).
    Put {
        field: &'s MethodRef,
        receiver: bool,
    },
    /// The array returned.
    Return,
    /// A call, with whether the array is its receiver and which arguments are it.
    Call {
        op: u8,
        callee: &'s MethodRef,
        receiver: bool,
        arguments: Vec<usize>,
    },
}

/// The abstract frame before one instruction: which words may be the array.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Frame {
    locals: Vec<bool>,
    stack: Vec<bool>,
}

impl Frame {
    /// Join `other` in; whether anything changed, `None` for unequal stack heights.
    fn join(&mut self, other: &Frame) -> Option<bool> {
        if self.stack.len() != other.stack.len() {
            return None;
        }
        let mut changed = false;
        if self.locals.len() < other.locals.len() {
            self.locals.resize(other.locals.len(), false);
        }
        for (mine, theirs) in self
            .locals
            .iter_mut()
            .zip(&other.locals)
            .chain(self.stack.iter_mut().zip(&other.stack))
        {
            changed |= *theirs && !*mine;
            *mine |= theirs;
        }
        Some(changed)
    }

    fn pop(&mut self) -> Option<bool> {
        self.stack.pop()
    }

    /// Drop `n` words; whether one of them may be the array.
    fn drop(&mut self, n: usize) -> Option<bool> {
        let at = self.stack.len().checked_sub(n)?;
        Some(self.stack.drain(at..).fold(false, |any, w| any | w))
    }

    fn push(&mut self, n: usize) {
        self.stack.extend(std::iter::repeat_n(false, n));
    }

    fn set(&mut self, index: usize, value: bool) {
        if self.locals.len() <= index {
            self.locals.resize(index + 1, false);
        }
        self.locals[index] = value;
    }
}

/// Follow the array through one method. `parameters` are the argument indices that hold it on
/// entry, `judge` decides each [`Site`] and answers whether the instruction's result is the
/// array. Answers whether any frame held it; an error says how it may be stored into or escape.
pub(crate) fn flow(
    file: &ClassFile,
    (name, descriptor, is_static): (&str, &str, bool),
    code: &[u8],
    parameters: &BTreeSet<usize>,
    judge: &mut dyn FnMut(Site<'_>) -> Result<bool, String>,
) -> Result<bool, String> {
    let lost = || "bytecode it cannot follow".to_owned();
    let handlers = file
        .exception_handlers(name, descriptor)
        .map_err(|_| lost())?;
    let mut entry = Frame {
        locals: vec![false; usize::from(!is_static)],
        stack: Vec::new(),
    };
    for (index, argument) in crate::runtime::descriptor_arguments(descriptor).iter().enumerate() {
        entry.locals.push(parameters.contains(&index));
        entry.locals.extend((1..words(argument)).map(|_| false));
    }
    let mut holds = !parameters.is_empty();
    let mut frames = BTreeMap::from([(0usize, entry)]);
    let mut work = vec![0usize];
    let mut steps = 0usize;
    while let Some(pc) = work.pop() {
        steps += 1;
        if steps > MAX_STEPS {
            return Err(lost());
        }
        let mut frame = frames.get(&pc).ok_or_else(lost)?.clone();
        let mut join = |target: usize, frame: &Frame| -> Result<(), String> {
            let changed = match frames.get_mut(&target) {
                Some(known) => known.join(frame).ok_or_else(lost)?,
                None => {
                    frames.insert(target, frame.clone());
                    true
                }
            };
            if changed {
                work.push(target);
            }
            Ok(())
        };
        for handler in &handlers {
            if (usize::from(handler.start_pc)..usize::from(handler.end_pc)).contains(&pc) {
                let caught = Frame {
                    locals: frame.locals.clone(),
                    stack: vec![false],
                };
                join(usize::from(handler.handler_pc), &caught)?;
            }
        }
        step(file, code, pc, &mut frame, judge)?;
        holds |= frame.stack.contains(&true) || frame.locals.contains(&true);
        for target in successors(code, pc).ok_or_else(lost)? {
            join(target, &frame)?;
        }
    }
    Ok(holds)
}

/// Whether `method` keeps every array a `source` call hands it to itself: it only reads, casts
/// or compares the array, never stores into it, keeps it, returns it or passes it on. False when
/// it calls no source or the dataflow cannot follow it.
pub(crate) fn kept_local(
    file: &ClassFile,
    method: &crate::runtime::Method,
    source: &dyn Fn(&MethodRef) -> bool,
) -> bool {
    let Some(code) = method.code.as_deref() else {
        return false;
    };
    let (name, descriptor) = (method.name.to_string(), method.descriptor.to_string());
    flow(
        file,
        (&name, &descriptor, method.access & 0x0008 != 0),
        code,
        &BTreeSet::new(),
        &mut |site| match site {
            Site::Get { .. } => Ok(false),
            Site::Call {
                callee,
                receiver: false,
                arguments,
                ..
            } if arguments.is_empty() => Ok(source(callee)),
            _ => Err("it leaves the method".into()),
        },
    )
    .is_ok_and(|held| held)
}

/// Apply the instruction at `pc`.
fn step(
    file: &ClassFile,
    code: &[u8],
    pc: usize,
    frame: &mut Frame,
    judge: &mut dyn FnMut(Site<'_>) -> Result<bool, String>,
) -> Result<(), String> {
    let lost = || "bytecode it cannot follow".to_owned();
    let u1 = |at: usize| code.get(pc + at).copied().ok_or_else(lost);
    let u2 = |at: usize| Ok::<_, String>(u16::from_be_bytes([u1(at)?, u1(at + 1)?]));
    let op = u1(0)?;
    // `xload`/`xstore` with their kind (i, l, f, d, a) and local index.
    let (load, store) = match op {
        0x15..=0x19 => (Some((op - 0x15, usize::from(u1(1)?))), None),
        0x1a..=0x2d => (Some(((op - 0x1a) / 4, usize::from((op - 0x1a) % 4))), None),
        0x36..=0x3a => (None, Some((op - 0x36, usize::from(u1(1)?)))),
        0x3b..=0x4e => (None, Some(((op - 0x3b) / 4, usize::from((op - 0x3b) % 4)))),
        0xc4 => match u1(1)? {
            inner @ 0x15..=0x19 => (Some((inner - 0x15, usize::from(u2(2)?))), None),
            inner @ 0x36..=0x3a => (None, Some((inner - 0x36, usize::from(u2(2)?)))),
            // `iinc` changes an int local.
            0x84 => return Ok(()),
            _ => return Err(lost()),
        },
        _ => (None, None),
    };
    if let Some((kind, index)) = load {
        match kind {
            4 => {
                let value = frame.locals.get(index).copied().unwrap_or(false);
                frame.stack.push(value);
            }
            1 | 3 => frame.push(2),
            _ => frame.push(1),
        }
        return Ok(());
    }
    if let Some((kind, index)) = store {
        let wide = matches!(kind, 1 | 3);
        let value = frame.drop(1 + usize::from(wide)).ok_or_else(lost)?;
        frame.set(index, kind == 4 && value);
        if wide {
            frame.set(index + 1, false);
        }
        return Ok(());
    }
    match op {
        // aastore: value, index, array.
        0x53 => {
            let value = frame.pop().ok_or_else(lost)?;
            frame.pop().ok_or_else(lost)?;
            if frame.pop().ok_or_else(lost)? {
                return Err("stores an element into it".into());
            }
            if value {
                return Err("kept in another array".into());
            }
        }
        // dup, dup_x1, dup_x2, dup2, dup2_x1, dup2_x2: copy the top n words below the m words
        // under them.
        0x59..=0x5e => {
            let (n, m) = [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)][usize::from(op - 0x59)];
            let len = frame.stack.len();
            let at = len.checked_sub(n + m).ok_or_else(lost)?;
            let top = frame.stack[len - n..].to_vec();
            frame.stack.splice(at..at, top);
        }
        0x5f => {
            let len = frame.stack.len();
            if len < 2 {
                return Err(lost());
            }
            frame.stack.swap(len - 1, len - 2);
        }
        0x12 | 0x13 | 0xbb => frame.push(1),
        // checkcast keeps the reference.
        0xc0 => {}
        0xb0 => {
            if frame.pop().ok_or_else(lost)? {
                judge(Site::Return)?;
            }
        }
        0xc5 => {
            frame.drop(usize::from(u1(3)?)).ok_or_else(lost)?;
            frame.push(1);
        }
        0xb2..=0xb5 => {
            let field = file.field_ref_cached(u2(1)?).map_err(|_| lost())?;
            let size = words(&field.descriptor);
            let value = matches!(op, 0xb3 | 0xb5) && frame.drop(size).ok_or_else(lost)?;
            let receiver = op >= 0xb4 && frame.pop().ok_or_else(lost)?;
            if matches!(op, 0xb3 | 0xb5) && (value || receiver) {
                judge(Site::Put { field, receiver })?;
            }
            if matches!(op, 0xb2 | 0xb4) {
                let array = judge(Site::Get { field, receiver })?;
                frame.push(size);
                if array {
                    *frame.stack.last_mut().ok_or_else(lost)? = true;
                }
            }
        }
        0xb6..=0xba => {
            let callee = if op == 0xba {
                MethodRef {
                    owner: "invokedynamic".into(),
                    name: file.invoke_dynamic_name(u2(1)?).map_err(|_| lost())?,
                    descriptor: file.invoke_dynamic_descriptor(u2(1)?).map_err(|_| lost())?,
                }
            } else {
                file.method_site(u2(1)?).map_err(|_| lost())?.method.clone()
            };
            let types = crate::runtime::descriptor_arguments(&callee.descriptor);
            let mut arguments = Vec::new();
            for (index, argument) in types.iter().enumerate().rev() {
                if frame.drop(words(argument)).ok_or_else(lost)? {
                    arguments.push(index);
                }
            }
            let receiver = matches!(op, 0xb6 | 0xb7 | 0xb9) && frame.pop().ok_or_else(lost)?;
            let result = words(crate::runtime::return_desc(&callee.descriptor));
            let array = judge(Site::Call {
                op,
                callee: &callee,
                receiver,
                arguments,
            })?;
            frame.push(result);
            if array {
                *frame.stack.last_mut().ok_or_else(lost)? = true;
            }
        }
        _ => {
            let (popped, pushed) = fixed_effect(op).ok_or_else(lost)?;
            frame.drop(popped).ok_or_else(lost)?;
            frame.push(pushed);
        }
    }
    Ok(())
}

/// Call `each` with every `CONSTANT_Utf8` of a class file's constant pool (JVMS 4.4), or `None`
/// for a pool this cannot walk to its end. Also answers the class and its direct parents
/// (`java/lang/Object` left out), read right after the pool without parsing fields, methods or
/// code, or `None` when they cannot be read.
fn scan_pool_and_hierarchy(
    bytes: &[u8],
    mut each: impl FnMut(&[u8]),
) -> Option<Option<(String, Vec<String>)>> {
    let u2 = |at: usize| {
        Some(usize::from(u16::from_be_bytes([
            *bytes.get(at)?,
            *bytes.get(at + 1)?,
        ])))
    };
    let count = u2(8)?;
    let mut utf8: Vec<Option<&[u8]>> = vec![None; count];
    let mut classes: Vec<usize> = vec![0; count];
    let (mut index, mut at) = (1, 10);
    while index < count {
        at += match *bytes.get(at)? {
            1 => {
                let len = u2(at + 1)?;
                let text = bytes.get(at + 3..at + 3 + len)?;
                each(text);
                utf8[index] = Some(text);
                3 + len
            }
            3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => 5,
            // A long or double takes two pool entries.
            5 | 6 => {
                index += 1;
                9
            }
            7 => {
                classes[index] = u2(at + 1)?;
                3
            }
            8 | 16 | 19 | 20 => 3,
            15 => 4,
            _ => return None,
        };
        index += 1;
    }
    if at > bytes.len() {
        return None;
    }
    Some(direct_parents(bytes, at, &utf8, &classes))
}

/// The class at `at`, right behind its constant pool, and its direct parents but
/// `java/lang/Object`. `utf8` and `classes` are the pool's texts and class entries.
fn direct_parents(
    bytes: &[u8],
    at: usize,
    utf8: &[Option<&[u8]>],
    classes: &[usize],
) -> Option<(String, Vec<String>)> {
    let u2 = |at: usize| {
        Some(usize::from(u16::from_be_bytes([
            *bytes.get(at)?,
            *bytes.get(at + 1)?,
        ])))
    };
    let class_name = |pool_idx: usize| -> Option<String> {
        let name_idx = *classes.get(pool_idx)?;
        let raw = (*utf8.get(name_idx)?)?;
        std::str::from_utf8(raw).ok().map(str::to_owned)
    };
    // access_flags(2), this_class(2), super_class(2), interfaces_count(2)
    let _access = u2(at)?;
    let this_idx = u2(at + 2)?;
    let super_idx = u2(at + 4)?;
    let iface_count = u2(at + 6)?;
    let this_class = class_name(this_idx)?;
    let mut parents = Vec::with_capacity(iface_count + usize::from(super_idx != 0));
    if super_idx != 0 {
        let sup = class_name(super_idx)?;
        if sup != "java/lang/Object" {
            parents.push(sup);
        }
    }
    let mut cursor = at + 8;
    for _ in 0..iface_count {
        let iface_idx = u2(cursor)?;
        cursor += 2;
        parents.push(class_name(iface_idx)?);
    }
    Some((this_class, parents))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;

    const PROPERTY: &str = "[Lnet/minecraft/Property;";

    /// ferritecore's shape: an accessor Mixin hands the array to a state holder helper, which
    /// passes it to a map that keeps it in a private field, reads it and prints it.
    const PACK: &[(&str, &str)] = &[
        (
            "net/minecraft/Property.java",
            "package net.minecraft; public class Property {}",
        ),
        (
            "net/minecraft/Sink.java",
            "package net.minecraft; public class Sink { public static void take(Property[] p) {} }",
        ),
        // A game class with the field, as javac sees it once a tweaker made it public.
        (
            "net/minecraft/Holds.java",
            "package net.minecraft; public class Holds { public Property[] graph; public Property[] other; }",
        ),
        (
            "demo/KeysAccess.java",
            "package demo; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;\n\
             @Mixin(net.minecraft.Target.class) public interface KeysAccess { @Accessor(\"graph\") net.minecraft.Property[] keys(); }",
        ),
        (
            "demo/FastMap.java",
            "package demo; import net.minecraft.Property;\n\
             public class FastMap {\n\
               private final Property[] properties;\n\
               public FastMap(Property[] p, boolean compact) { this.properties = p; }\n\
               public Property[] getProperties() { return properties; }\n\
               public int find(Property q) { for (int i = 0; i < properties.length; i++) { if (properties[i] == q) return i; } return -1; }\n\
               public String toString() { return java.util.Arrays.toString(properties); }\n\
               public Property[] copy() { Property[] c = properties.clone(); c[0] = null; return c; }\n\
             }",
        ),
        (
            "demo/Holder.java",
            "package demo; public class Holder { public static FastMap map(KeysAccess a) { return new FastMap(a.keys(), true); } }",
        ),
    ];

    /// Scan [`PACK`] and one more mod class with body `body`, and judge `KeysAccess.keys`.
    /// `None` without javac.
    fn judge(extra: &[(&str, &str)]) -> Option<Result<(), String>> {
        let mut sources = PACK.to_vec();
        sources.extend_from_slice(extra);
        let classes = javac("array-alias", &sources)?;
        // Two workers' halves, joined, as the launcher scans jars.
        let mut halves = [
            PackScan::new([PROPERTY.to_owned()]),
            PackScan::new([PROPERTY.to_owned()]),
        ];
        // The game's own classes are not in any mod jar.
        for (index, (name, bytes)) in classes
            .iter()
            .filter(|(name, _)| !name.starts_with("net/minecraft/"))
            .enumerate()
        {
            halves[index % 2].add(name, bytes);
        }
        let [mut scan, other] = halves;
        scan.merge(other);
        Some(scan.never_stored(&keys()))
    }

    fn keys() -> ArrayAccessor {
        ArrayAccessor {
            mixin: "demo/KeysAccess".into(),
            name: "keys".into(),
            descriptor: format!("(){PROPERTY}"),
            field: "graph".into(),
        }
    }

    fn body(body: &str) -> String {
        format!(
            "package demo; import net.minecraft.*; import org.spongepowered.asm.mixin.*;\n{body}\n"
        )
    }

    #[test]
    fn an_array_kept_read_and_printed_is_never_stored() {
        let Some(result) = judge(&[]) else { return };
        assert_eq!(result, Ok(()));
        // Unrelated stores into the same type, and a store into a clone or a copy, are not it.
        let own = body(
            "public class Own { static Property[] make(KeysAccess a) { Property[] p = new Property[2]; p[0] = null; Property[] c = java.util.Arrays.copyOf(a.keys(), 3); c[1] = null; return p; } }",
        );
        assert_eq!(judge(&[("demo/Own.java", &own)]), Some(Ok(())));
        // Another field of the same type is another array.
        let other = body(
            "public class Other { static void f(Holds h) { h.other[0] = null; } static int n(Holds h) { return h.graph.length; } }",
        );
        assert_eq!(judge(&[("demo/Other.java", &other)]), Some(Ok(())));
    }

    /// Every way out of the proof, each through its own rule.
    #[test]
    fn an_array_that_may_be_stored_into_is_not_proved() {
        for (class, source, why) in [
            (
                "Direct",
                "public class Direct { static void f(KeysAccess a) { a.keys()[0] = null; } }",
                "stores an element into it",
            ),
            (
                "Getter",
                "public class Getter { static void f(FastMap m, Property q) { Property[] p = m.getProperties(); if (q != null) p[0] = q; } }",
                "stores an element into it",
            ),
            // Through a static, a private and an overridden parameter.
            (
                "Chain",
                "public class Chain { static void f(KeysAccess a) { g(a.keys()); } static void g(Property[] p) { p[0] = null; } }",
                "stores an element into it",
            ),
            (
                "Over",
                "public class Over { void g(Property[] p) {} static void f(KeysAccess a, Over o) { o.g(a.keys()); } static class Sub extends Over { void g(Property[] p) { p[0] = null; } } }",
                "stores an element into it",
            ),
            (
                "Copy",
                "public class Copy { static void f(KeysAccess a, Property[] from) { System.arraycopy(from, 0, a.keys(), 0, 1); } }",
                "passed to java/lang/System#arraycopy",
            ),
            (
                "Fill",
                "public class Fill { static void f(KeysAccess a) { java.util.Arrays.fill(a.keys(), null); } }",
                "passed to java/util/Arrays#fill",
            ),
            (
                "Game",
                "public class Game { static void f(KeysAccess a) { Sink.take(a.keys()); } }",
                "passed to net/minecraft/Sink#take",
            ),
            (
                "Wide",
                "public class Wide { static void f(KeysAccess a) { g(a.keys()); } static void g(Object o) { ((Object[]) o)[0] = null; } }",
                "passed to demo/Wide#g",
            ),
            (
                "Kept",
                "public class Kept { static Object kept; static void f(KeysAccess a) { kept = a.keys(); } }",
                "kept in demo/Kept#kept as Ljava/lang/Object;",
            ),
            (
                "Nested",
                "public class Nested { static Property[][] all = new Property[1][]; static void f(KeysAccess a) { all[0] = a.keys(); } }",
                "kept in another array",
            ),
            (
                "Loose",
                "public class Loose { static Object f(KeysAccess a) { return a.keys(); } }",
                "returned as another type",
            ),
            (
                "Handle",
                "public class Handle { static java.util.function.Function<KeysAccess, Object> f() { return KeysAccess::keys; } }",
                "takes a method handle on demo/KeysAccess#keys",
            ),
            (
                "Capture",
                "public class Capture { static Runnable f(KeysAccess a) { Property[] p = a.keys(); return () -> { p[0] = null; }; } }",
                "passed to invokedynamic#run",
            ),
            (
                "Iface",
                "public interface Iface { void g(Property[] p); static void f(KeysAccess a, Iface i) { i.g(a.keys()); } }",
                "passed to demo/Iface#g",
            ),
            // The array handed to whoever calls the overridden method.
            (
                "Impl",
                "public class Impl implements java.util.function.Supplier<Property[]> { KeysAccess a; public Property[] get() { return a.keys(); } }",
                "returned from a method that may override another",
            ),
            // The game's own field, opened by a class tweaker: read by name, no accessor.
            (
                "Opened",
                "public class Opened { static void f(Holds h) { h.graph[0] = null; } }",
                "stores an element into it",
            ),
            // Mixins woven into code that holds the array.
            (
                "MapMixin",
                "@Mixin(FastMap.class) public class MapMixin {}",
                "a mixin targets demo/FastMap, which holds it",
            ),
            (
                "UserMixin",
                "@Mixin(Target.class) public class UserMixin { int n(KeysAccess a) { Property[] p = a.keys(); return p.length; } }",
                "a mixin's own code holds it",
            ),
        ] {
            let source = body(source);
            let path = format!("demo/{class}.java");
            let Some(result) = judge(&[(&path, &source)]) else {
                return;
            };
            let error = result.expect_err(class);
            assert!(error.contains(why), "{class}: {error}");
        }
    }

    /// A class or jar the scan could not read may hold anything; an array it does not follow
    /// is never proved.
    #[test]
    fn an_unread_class_or_an_unfollowed_type_proves_nothing() {
        let mut scan = PackScan::new([PROPERTY.to_owned()]);
        scan.add("not-a-class.class", b"plain text");
        assert_eq!(scan.never_stored(&keys()), Ok(()));
        assert_eq!(scan.classes_seen(), 1);
        for descriptor in [
            "()[Ljava/lang/Object;",
            "()[[Lnet/minecraft/Property;",
            "()[Lnet/minecraft/Other;",
            "()[I",
        ] {
            let other = ArrayAccessor {
                descriptor: descriptor.into(),
                ..keys()
            };
            assert!(scan.never_stored(&other).is_err(), "{descriptor}");
        }
        let mut cut = PackScan::new([PROPERTY.to_owned()]);
        cut.add("Cut.class", &[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65, 0, 9, 1]);
        assert!(cut.never_stored(&keys()).is_err());
        // The failure survives joining another worker's part.
        scan.merge(cut);
        assert!(scan.never_stored(&keys()).is_err());
    }
}
