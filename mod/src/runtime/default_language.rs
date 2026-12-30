//! 26.3's default `Language`, as a client's `main` and `client` entrypoints see it.
//!
//! `Language.<clinit>` stores `loadDefault()` in `instance` (javap): the keys of
//! `/assets/minecraft/lang/en_us.json`, without `deprecated.json`'s `removed` ones and with its
//! `renamed` ones moved, in an immutable map. `Language$1.has(key)` is `map.containsKey(key)`. The
//! one vanilla call of `Language.inject` is in `LanguageManager`, which `Minecraft.<init>` makes at
//! bci 1601. The entrypoints run before bci 555 ([`crate::runtime::client_surface::ClientPhase`]), so they
//! see the default table and never a mod's own language file: a mod that asks for its own key there
//! is answered `false`.
//!
//! **The table** ([`DefaultLanguage`]). `Language` reads the files through its class loader. Knot
//! holds the mod jars beside the game's, so a mod's `assets/minecraft/lang/en_us.json` may be the
//! copy that is read. Which one is not decided here: every candidate gets its own table and only an
//! answer all of them share is given. A mod's `deprecated.json`, a file this cannot read exactly
//! as Gson does, and a mod's copy of one of the classes leave the call counted.
//!
//! **What is asked** ([`StdHost::default_language_exact`]) before `getInstance()` answers it:
//!
//! - the launch is in its entrypoints, and `Minecraft` is the one it is constructing;
//! - no Mixin that may apply changes what `loadDefault`, `getInstance` or the classes they use do.
//!   A plain `@Inject` at the end of `loadDefault` may stay: it cannot replace the result. Its own
//!   side effects are not run here; the launch counts such a hook as not applied, as before;
//! - nothing in the pack can store another `Language` by name ([`Names`]): no class calls or names
//!   `Language.inject`, stores `instance`, or constructs a `LanguageManager`. FancyMenu's
//!   `AiExportLanguage` is known by SHA-256: it returns before its `inject` unless
//!   `Minecraft.isSameThread()`, which is false while `gameThread` is `null` (stored at bci 558).
//!
//! The scan does not see what [`crate::runtime::array_alias`] names: a name built at run time, a member
//! found without its name, `Unsafe`, JNI and generated classes.
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::runtime::{ClassFile, Cp, NativeJar, StdHost, class_name, name_type, utf8};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::Arc;

/// The object `Language.getInstance()` answers.
pub(crate) const DEFAULT_LANGUAGE: &str = "client/default-language";
pub(crate) const LANGUAGE: &str = "net/minecraft/locale/Language";
pub(crate) const LANGUAGE_DESCRIPTOR: &str = "Lnet/minecraft/locale/Language;";
pub(crate) const INJECT_DESCRIPTOR: &str = "(Lnet/minecraft/locale/Language;)V";
const MANAGER: &str = "net/minecraft/client/resources/language/LanguageManager";

/// The game classes that read the files and answer `has`, besides [`LANGUAGE`] itself.
pub(crate) const READERS: [&str; 4] = [
    "net/minecraft/locale/Language$1",
    "net/minecraft/locale/DeprecatedTranslationsInfo",
    "net/minecraft/util/GsonHelper",
    "net/minecraft/util/StrictJsonParser",
];

const TABLE: &str = "assets/minecraft/lang/en_us.json";
const DEPRECATED: &str = "assets/minecraft/lang/deprecated.json";

/// `de/keksuccino/fancymenu/customization/aiexport/AiExportLanguage` of FancyMenu 3.11.1.
const GUARDED_INJECT: [u8; 32] = [
    0xd6, 0x3d, 0xa0, 0xde, 0x05, 0x84, 0xf3, 0x5b, 0x2f, 0x32, 0x5a, 0x3e, 0x9d, 0x7c, 0x3b, 0x84,
    0xcf, 0xa8, 0x2d, 0x3a, 0xf0, 0x2e, 0xe4, 0x77, 0x01, 0x33, 0x4b, 0xed, 0x9d, 0xc6, 0x73, 0xc9,
];

/// Feed what the scan pins into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"default-language-v1");
    sink(&GUARDED_INJECT);
}

/// The keys of the default `Language`, under every file it may have been read from.
#[derive(Clone)]
pub struct DefaultLanguage {
    removed: Arc<BTreeSet<String>>,
    renamed: Arc<BTreeMap<String, String>>,
    /// In every candidate table.
    always: Arc<BTreeSet<String>>,
    /// In some candidate table and not in another.
    sometimes: Arc<BTreeSet<String>>,
}

impl std::fmt::Debug for DefaultLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DefaultLanguage({} keys, {} undecided)",
            self.always.len(),
            self.sometimes.len()
        )
    }
}

impl DefaultLanguage {
    /// The game's own `en_us.json` and `deprecated.json`.
    pub fn vanilla(table: &[u8], deprecated: &[u8]) -> Result<Self, String> {
        let info: serde_json::Value =
            serde_json::from_slice(deprecated).map_err(|e| e.to_string())?;
        let removed = info["removed"]
            .as_array()
            .and_then(|keys| {
                keys.iter()
                    .map(|key| key.as_str().map(str::to_owned))
                    .collect::<Option<BTreeSet<_>>>()
            })
            .ok_or("deprecated.json has no list of removed keys")?;
        let renamed = info["renamed"]
            .as_object()
            .and_then(|keys| {
                keys.iter()
                    .map(|(from, to)| Some((from.clone(), to.as_str()?.to_owned())))
                    .collect::<Option<BTreeMap<_, _>>>()
            })
            .ok_or("deprecated.json has no map of renamed keys")?;
        // `applyToMap` walks a `Map` whose order is not known here. The order is only visible when
        // two renames share a key; one that renames a key to itself changes nothing.
        let mut named = BTreeSet::new();
        for (from, to) in renamed.iter().filter(|(from, to)| from != to) {
            if !named.insert(from) || !named.insert(to) {
                return Err(format!("the rename of {from} depends on another"));
            }
        }
        let mut language = Self {
            removed: Arc::new(removed),
            renamed: Arc::new(renamed),
            always: Arc::default(),
            sometimes: Arc::default(),
        };
        language.always = Arc::new(language.table(table)?);
        Ok(language)
    }

    /// The keys `loadDefault` keeps of the file `bytes`.
    fn table(&self, bytes: &[u8]) -> Result<BTreeSet<String>, String> {
        let file: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if let Some((key, _)) = file.iter().find(|(_, value)| !value.is_string()) {
            return Err(format!("the value of {key} is not a string"));
        }
        // An object of strings alone holds two strings an entry, unless a key came twice.
        if strings(bytes) != 2 * file.len() {
            return Err("a key is there twice".into());
        }
        let mut keys: BTreeSet<String> = file.into_iter().map(|(key, _)| key).collect();
        for key in self.removed.iter() {
            keys.remove(key);
        }
        for (from, to) in self.renamed.iter().filter(|(from, to)| from != to) {
            if keys.remove(from) {
                keys.insert(to.clone());
            } else {
                keys.remove(to);
            }
        }
        Ok(keys)
    }

    /// The same language when `bytes` may have been read in place of a file it already has.
    fn or_table(&self, bytes: &[u8]) -> Result<Self, String> {
        let table = self.table(bytes)?;
        let always: BTreeSet<String> = self.always.intersection(&table).cloned().collect();
        let sometimes = self
            .sometimes
            .union(&self.always)
            .chain(&table)
            .filter(|key| !always.contains(*key))
            .cloned()
            .collect();
        Ok(Self {
            always: Arc::new(always),
            sometimes: Arc::new(sometimes),
            ..self.clone()
        })
    }

    /// The same language in a launch whose class loader holds `jars` beside the game's.
    pub fn beside<'a>(
        &self,
        jars: impl IntoIterator<Item = &'a NativeJar>,
    ) -> Result<Self, String> {
        const VERSIONS: &str = "META-INF/versions/";
        let mut language = self.clone();
        for jar in jars {
            let id = jar.fabric_id.as_deref().unwrap_or("a jar without an id");
            if let Some(class) = [LANGUAGE]
                .iter()
                .chain(&READERS)
                .find(|class| jar.contains_class(class))
            {
                return Err(format!("{id} has its own {class}"));
            }
            if jar.resources.contains_key(DEPRECATED) {
                return Err(format!("{id} has its own {DEPRECATED}"));
            }
            // A multi-release jar answers `name` with its versioned copy.
            if let Some((name, _)) = jar
                .resources
                .range::<str, _>((Bound::Included(VERSIONS), Bound::Unbounded))
                .take_while(|(name, _)| name.starts_with(VERSIONS))
                .find(|(name, _)| name.ends_with(TABLE) || name.ends_with(DEPRECATED))
            {
                return Err(format!("{id} has {name}"));
            }
            if jar.resources.contains_key(TABLE) {
                let bytes = jar
                    .resource_bytes
                    .get(TABLE)
                    .ok_or_else(|| format!("{id}'s {TABLE} was not kept"))?;
                language = language
                    .or_table(bytes)
                    .map_err(|why| format!("{id}'s {TABLE}: {why}"))?;
            }
        }
        Ok(language)
    }

    /// `Language.has(key)`, or `None` when it depends on which file was read.
    pub fn has(&self, key: &str) -> Option<bool> {
        if self.sometimes.contains(key) {
            return None;
        }
        Some(self.always.contains(key))
    }

    /// How many keys every candidate has.
    pub fn len(&self) -> usize {
        self.always.len()
    }

    pub fn is_empty(&self) -> bool {
        self.always.is_empty()
    }
}

/// How many strings the valid JSON document `bytes` holds.
fn strings(bytes: &[u8]) -> usize {
    let (mut quotes, mut escaped) = (0, false);
    for byte in bytes {
        match byte {
            _ if escaped => escaped = false,
            // Valid JSON has a backslash inside a string only.
            b'\\' => escaped = true,
            b'"' => quotes += 1,
            _ => {}
        }
    }
    quotes / 2
}

/// What the constant pool of one class names, for [`crate::runtime::PackScan`].
#[derive(Default)]
pub(crate) struct Names {
    language: bool,
    member: bool,
    manager: bool,
}

impl Names {
    pub(crate) fn text(&mut self, text: &[u8]) {
        // The class itself, the name `Class.forName` takes, or a member's descriptor.
        self.language |= text == LANGUAGE.as_bytes()
            || text == b"net.minecraft.locale.Language"
            || text == LANGUAGE_DESCRIPTOR.as_bytes()
            || text == INJECT_DESCRIPTOR.as_bytes();
        self.member |= text == b"inject" || text == b"instance";
        self.manager |= text == MANAGER.as_bytes();
    }

    /// Whether the class `bytes` with these names may give the game another `Language` while the
    /// entrypoints run.
    pub(crate) fn may_replace(&self, bytes: &[u8]) -> bool {
        self.may_replace_beside(bytes, &GUARDED_INJECT)
    }

    fn may_replace_beside(&self, bytes: &[u8], known: &[u8; 32]) -> bool {
        // Both words are common; the pool says whether they name the member.
        if !(self.language && self.member || self.manager) || sha256(bytes) == *known {
            return false;
        }
        let Ok(file) = ClassFile::parse(bytes) else {
            return true;
        };
        let pool = &file.pool;
        pool.iter().any(|entry| match entry {
            // A Mixin's `@Shadow` is called under the Mixin's own name, so no owner is asked.
            Cp::NameType { name, descriptor } => {
                match (utf8(pool, *name), utf8(pool, *descriptor)) {
                    (Ok(name), Ok(descriptor)) => matches!(
                        (name.as_str(), descriptor.as_str()),
                        ("inject", INJECT_DESCRIPTOR) | ("instance", LANGUAGE_DESCRIPTOR)
                    ),
                    _ => true,
                }
            }
            // A reflective lookup.
            Cp::String(text) => {
                self.language
                    && utf8(pool, *text)
                        .map_or(true, |text| matches!(text.as_str(), "inject" | "instance"))
            }
            Cp::MethodRef { class, nt } if self.manager => {
                class_name(pool, *class).map_or(true, |owner| owner == MANAGER)
                    && name_type(pool, *nt).map_or(true, |(name, _)| name == "<init>")
            }
            _ => false,
        })
    }
}

impl StdHost {
    /// The default `Language` of the client this launch constructs, from
    /// [`DefaultLanguage::beside`]. Without one, `Language.getInstance()` stays counted.
    pub fn set_client_default_language(&mut self, language: DefaultLanguage) {
        if self.client_environment() {
            self.client.default_language = Some(language);
        }
    }

    /// The loader withdrew the client jar as an exact input before entrypoints.
    pub fn withdraw_client_default_language(&mut self) {
        self.client.default_language = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{GameMixins, LaunchMixinDecisions, MethodRef, PackScan, Selection, Value};
    use std::io::Write as _;

    const MINECRAFT: &str = "net/minecraft/client/Minecraft";
    const EVENT_LOOP: &str = "net/minecraft/util/thread/BlockableEventLoop";

    fn vanilla() -> DefaultLanguage {
        DefaultLanguage::vanilla(
            br#"{"a.name": "A \"quoted\" \\", "gone": "x", "old": "y", "same": "z", "new2": "w"}"#,
            br#"{"removed": ["gone", "never"],
                 "renamed": {"old": "new", "same": "same", "absent": "new2"}}"#,
        )
        .unwrap()
    }

    fn jar(entries: &[(&str, &[u8])]) -> NativeJar {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let metadata: (&str, &[u8]) = (
            "fabric.mod.json",
            br#"{"schemaVersion": 1, "id": "demo", "version": "1"}"#,
        );
        for (name, bytes) in entries.iter().chain([&metadata]) {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    #[test]
    fn the_table_is_the_file_after_its_deprecations() {
        let language = vanilla();
        for (key, there) in [
            ("a.name", true),
            ("gone", false),
            ("old", false),
            ("new", true),
            ("same", true),
            // A rename whose source is missing takes the destination away.
            ("new2", false),
            ("absent", false),
            ("demo.option.prefix", false),
        ] {
            assert_eq!(language.has(key), Some(there), "{key}");
        }
        assert_eq!(language.len(), 3);
        let plain = br#"{"removed": [], "renamed": {}}"#;
        for table in [
            &br#"{"a": "1", "a": "2"}"#[..],
            br#"{"a": 1}"#,
            br#"{"a": {"b": "c"}}"#,
            br#"["a"]"#,
            br#"{"a": "1"} "b""#,
            b"\xef\xbb\xbf{\"a\": \"1\"}",
            b"{\"a\": \"\xff\"}",
            b"",
        ] {
            assert!(DefaultLanguage::vanilla(table, plain).is_err());
        }
        for deprecated in [
            &br#"{"removed": []}"#[..],
            br#"{"removed": [1], "renamed": {}}"#,
            br#"{"removed": [], "renamed": {"a": 1}}"#,
            // The answer would be the order of a map.
            br#"{"removed": [], "renamed": {"a": "b", "b": "c"}}"#,
            br#"{"removed": [], "renamed": {"a": "c", "b": "c"}}"#,
        ] {
            assert!(DefaultLanguage::vanilla(br#"{"a": "1"}"#, deprecated).is_err());
        }
    }

    /// Knot may read a mod's copy of the file: only what every copy agrees on is answered.
    #[test]
    fn a_mods_copy_of_the_file_leaves_only_what_both_answer() {
        let language = vanilla();
        let own = jar(&[("assets/demo/lang/en_us.json", br#"{"demo.key": "D"}"#)]);
        let same = language.beside([&own]).unwrap();
        assert_eq!(same.has("a.name"), Some(true));
        assert_eq!(same.has("demo.key"), Some(false));

        let copy = jar(&[(TABLE, br#"{"same": "S", "extra": "E", "old": "O"}"#)]);
        let either = language.beside([&own, &copy]).unwrap();
        for (key, answer) in [
            ("same", Some(true)),
            ("new", Some(true)),
            ("a.name", None),
            ("extra", None),
            ("old", Some(false)),
            ("demo.option.prefix", Some(false)),
        ] {
            assert_eq!(either.has(key), answer, "{key}");
        }
        // A third file cannot decide what two left open.
        let third = jar(&[(TABLE, br#"{"same": "S", "extra": "E", "a.name": "A"}"#)]);
        let any = language.beside([&copy, &third]).unwrap();
        for key in ["a.name", "extra", "new"] {
            assert_eq!(any.has(key), None, "{key}");
        }

        for refused in [
            jar(&[(TABLE, b"{")]),
            jar(&[(DEPRECATED, br#"{"removed": [], "renamed": {}}"#)]),
            jar(&[(
                "META-INF/versions/25/assets/minecraft/lang/en_us.json",
                br#"{}"#,
            )]),
        ] {
            assert!(language.beside([&own, &refused]).is_err());
        }
    }

    /// Every way a class of the pack could replace the language by name.
    #[test]
    fn a_class_that_names_the_setter_or_the_field_may_replace() {
        let class = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo; import net.minecraft.locale.Language;\n\
                     import net.minecraft.client.resources.language.LanguageManager;\n\
                     public class {name} {{ {body} }}"
                ),
            )
        };
        let files = [
            (
                format!("{LANGUAGE}.java"),
                "package net.minecraft.locale; public class Language {\n\
                 public static Language instance;\n\
                 public static Language getInstance() { return instance; }\n\
                 public static void inject(Language to) {}\n\
                 public boolean has(String key) { return false; } }"
                    .to_owned(),
            ),
            (
                format!("{MANAGER}.java"),
                "package net.minecraft.client.resources.language; public class LanguageManager {\n\
                 public String getSelected() { return null; } }"
                    .to_owned(),
            ),
            class("Calls", "void a(Language l) { Language.inject(l); }"),
            class(
                "Refers",
                "java.util.function.Consumer<Language> a = Language::inject;",
            ),
            class("Puts", "void a(Language l) { Language.instance = l; }"),
            class(
                "Finds",
                "Object a() throws Exception {\n\
                 return Language.class.getDeclaredField(\"instance\"); }",
            ),
            class(
                "FindsByName",
                "Object a() throws Exception {\n\
                 return Class.forName(\"net.minecraft.locale.Language\")\n\
                   .getMethod(\"inject\", (Class<?>[]) null); }",
            ),
            class("Makes", "Object a() { return new LanguageManager(); }"),
            // What a Mixin on `Language` compiles to: the member under the Mixin's own name.
            class(
                "Shadows",
                "static Language instance; void a(Language l) { instance = l; }",
            ),
            class(
                "Asks",
                "boolean a() { return Language.getInstance().has(\"injected\"); }",
            ),
            class(
                "OtherInject",
                "Language l; void inject(Object o) {} void a() { inject(l); }",
            ),
            class(
                "Reads",
                "String a(LanguageManager m) { return m.getSelected(); }",
            ),
        ];
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("default-language", &sources) else {
            return;
        };
        let verdict = |name: &str| {
            let mut scan = PackScan::new([]);
            scan.add(name, &compiled[name]);
            scan.language_uninjected()
        };
        for name in [
            "Calls",
            "Refers",
            "Puts",
            "Finds",
            "FindsByName",
            "Makes",
            "Shadows",
        ] {
            let name = format!("demo/{name}");
            assert!(verdict(&name).unwrap_err().contains(&name), "{name}");
        }
        for name in ["demo/Asks", "demo/OtherInject", "demo/Reads"] {
            assert_eq!(verdict(name), Ok(()), "{name}");
        }
        // A known file is known by its bytes.
        let bytes = &compiled["demo/Calls"];
        let names = Names {
            language: true,
            member: true,
            manager: false,
        };
        assert!(names.may_replace(bytes));
        assert!(!names.may_replace_beside(bytes, &sha256(bytes)));
        // A class that names the member and cannot be read may do anything.
        assert!(names.may_replace(&bytes[..bytes.len() / 2]));

        // One worker's find survives the join, and an unread or empty pack proves nothing.
        let mut whole = PackScan::new([]);
        whole.add("demo/Asks", &compiled["demo/Asks"]);
        let mut half = PackScan::new([]);
        half.add("demo/Calls", bytes);
        whole.merge(half);
        assert!(whole.language_uninjected().is_err());
        assert!(PackScan::new([]).language_uninjected().is_err());
        let mut unread = PackScan::new([]);
        unread.add("demo/Asks", &compiled["demo/Asks"]);
        unread.fail("a jar".into());
        assert!(unread.language_uninjected().is_err());

        // The verdict is the scan's, and a later scan can take it back.
        let mut clean = PackScan::new([]);
        clean.add("demo/Asks", &compiled["demo/Asks"]);
        let mut selection = Selection::default();
        assert!(!selection.language_uninjected);
        let _ = selection.prove_bootstrap(&clean);
        assert!(selection.language_uninjected);
        selection.prove_arrays(&whole);
        assert!(!selection.language_uninjected);
    }

    fn call(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: LANGUAGE.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn get_instance() -> MethodRef {
        call("getInstance", "()Lnet/minecraft/locale/Language;")
    }

    /// A client whose launch selected `selection`, with every pair of `rows` possible.
    fn client(selection: Selection, rows: &[(String, String)]) -> StdHost {
        let rows: Vec<String> = rows
            .iter()
            .map(|(mixin, target)| format!("{mixin}\t0\t{target}"))
            .collect();
        let mut host = StdHost::new();
        host.set_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        host.set_client_default_language(vanilla());
        host
    }

    fn scanned() -> Selection {
        let mut selection = Selection::default();
        selection.language_uninjected = true;
        selection
    }

    /// Whether `Language.getInstance()` is the default one, and not the counted answer.
    fn answered(host: &mut StdHost) -> bool {
        match host.client_invoke(&get_instance(), &[]) {
            Some(Ok(value)) => {
                assert_eq!(
                    value,
                    crate::runtime::game_object::client_value(DEFAULT_LANGUAGE.into())
                );
                true
            }
            None => false,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_withdrawn_client_root_also_withholds_the_default_language() {
        let mut host = client(scanned(), &[]);
        host.withdraw_client_default_language();
        host.begin_client_entrypoints();
        assert!(!answered(&mut host));
    }

    #[test]
    fn the_default_language_answers_in_the_entrypoints_only() {
        let mut host = client(scanned(), &[]);
        assert!(!answered(&mut host), "before the entrypoints");
        host.begin_client_entrypoints();
        assert!(answered(&mut host));
        let language = host.client_invoke(&get_instance(), &[]).unwrap().unwrap();
        let has = call("has", "(Ljava/lang/String;)Z");
        let key = |text: &str| [Value::Ref(Some(text.into()))];
        let before = host.unknown_host_call_count();
        for (text, there) in [("a.name", 1), ("gone", 0), ("demo.option.prefix", 0)] {
            assert_eq!(
                host.client_call(&has, &language, &key(text))
                    .unwrap()
                    .unwrap(),
                Value::Int(there),
                "{text}"
            );
        }
        assert_eq!(host.unknown_host_call_count(), before);
        // A null key and every other member stay counted.
        let get = call("getOrDefault", "(Ljava/lang/String;)Ljava/lang/String;");
        for (r, args) in [(&has, [Value::Ref(None)]), (&get, key("a.name"))] {
            let before = host.unknown_host_call_count();
            assert!(host.client_call(r, &language, &args).unwrap().is_err());
            assert_eq!(host.unknown_host_call_count(), before + 1, "{}", r.name);
        }
        // `LanguageManager` may have injected another one now. The first keeps its table.
        host.finish_client_entrypoints();
        assert!(!answered(&mut host), "after the entrypoints");
        assert_eq!(
            host.client_call(&has, &language, &key("a.name"))
                .unwrap()
                .unwrap(),
            Value::Int(1)
        );

        // A key only one of two possible files has.
        let mut host = client(scanned(), &[]);
        let copy = jar(&[(TABLE, br#"{"extra": "E"}"#)]);
        host.set_client_default_language(vanilla().beside([&copy]).unwrap());
        host.begin_client_entrypoints();
        assert!(answered(&mut host));
        assert!(
            host.client_call(&has, &language, &key("extra"))
                .unwrap()
                .is_err()
        );
        assert_eq!(
            host.client_call(&has, &language, &key("demo"))
                .unwrap()
                .unwrap(),
            Value::Int(0)
        );
    }

    #[test]
    fn an_unproved_launch_keeps_the_call_counted() {
        let entered = |mut host: StdHost| {
            host.begin_client_entrypoints();
            answered(&mut host)
        };
        assert!(entered(client(scanned(), &[])));
        assert!(!entered(client(Selection::default(), &[])));
        let mut without = client(scanned(), &[]);
        without.client.default_language = None;
        assert!(!entered(without));
        let mut late = client(scanned(), &[]);
        late.note_late_selection();
        assert!(!entered(late));
        let mut pending = client(scanned(), &[]);
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!entered(pending));
        for class in [LANGUAGE, MINECRAFT, EVENT_LOOP].iter().chain(&READERS) {
            let mut partial = scanned();
            partial.mark_incomplete(&[(*class).to_owned()].into());
            assert!(!entered(client(partial, &[])), "{class}");
            // A Mixin the launch may apply and the selection has not.
            let row = ("demo/Unseen".to_owned(), (*class).to_owned());
            assert!(!entered(client(scanned(), &[row])), "{class}");
        }
        let mut server = StdHost::new().with_environment_type("SERVER");
        server.set_client_default_language(vanilla());
        assert!(server.client.default_language.is_none());
        assert!(server.client_invoke(&get_instance(), &[]).is_none());
    }

    #[test]
    fn only_a_mixin_that_leaves_the_result_is_kept() {
        const RETURNS: &str = "org.spongepowered.asm.mixin.injection.callback.CallbackInfo";
        let mixin = |name: &str, target: &str, kind: &str, body: &str| {
            (
                name.to_owned(),
                target.to_owned(),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import net.minecraft.locale.Language;\n\
                     @Mixin(targets = \"{}\") public {kind} {name} {{ {body} }}",
                    target.replace('/', ".")
                ),
            )
        };
        let runs = |method: &str, at: &str, more: &str, body: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"{at}\"){more})\n\
                 private static void hook({RETURNS} ci) {{ {body} }}"
            )
        };
        let inject = |method: &str, at: &str, more: &str| runs(method, at, more, "ci.getId();");
        let load = "loadDefault()Lnet/minecraft/locale/Language;";
        let kept = [
            mixin("Tail", LANGUAGE, "class", &inject(load, "TAIL", "")),
            mixin(
                "Return",
                LANGUAGE,
                "class",
                &inject("loadDefault", "RETURN", ""),
            ),
            mixin(
                "Getter",
                LANGUAGE,
                "interface",
                "@Accessor(\"instance\") Language current();",
            ),
        ];
        let changed = [
            // Collective's shape: an event it does not own, fired at the end. Nobody read who listens.
            mixin(
                "TailEvent",
                LANGUAGE,
                "class",
                &runs(load, "TAIL", "", "Runnable r = demo.Event.LOADED; r.run();"),
            ),
            mixin("Head", LANGUAGE, "class", &inject(load, "HEAD", "")),
            mixin(
                "Cancels",
                LANGUAGE,
                "class",
                &inject(load, "TAIL", ", cancellable = true"),
            ),
            mixin(
                "Elsewhere",
                LANGUAGE,
                "class",
                &inject("getInstance", "TAIL", ""),
            ),
            mixin("AnyMethod", LANGUAGE, "class", &inject("*", "TAIL", "")),
            mixin(
                "Replaces",
                LANGUAGE,
                "class",
                "private static Language getInstance() { return null; }",
            ),
            mixin(
                "Setter",
                LANGUAGE,
                "interface",
                "@Accessor(\"instance\") void current(Language to);",
            ),
            mixin(
                "Calls",
                LANGUAGE,
                "interface",
                "@Invoker(\"inject\") void give(Language to);",
            ),
            mixin(
                "Hides",
                LANGUAGE,
                "class",
                "private static Language instance;",
            ),
            mixin("Table", READERS[0], "class", &inject("has", "HEAD", "")),
            mixin(
                "Reads",
                READERS[1],
                "class",
                &inject("applyToMap", "TAIL", ""),
            ),
            mixin(
                "Thread",
                EVENT_LOOP,
                "class",
                &inject("isSameThread", "HEAD", ""),
            ),
            mixin(
                "Running",
                MINECRAFT,
                "class",
                &inject("getRunningThread", "HEAD", ""),
            ),
        ];
        let files: Vec<(String, String)> = kept
            .iter()
            .chain(&changed)
            .map(|(name, _, body)| (format!("demo/{name}.java"), body.clone()))
            .chain([
                (
                    format!("{LANGUAGE}.java"),
                    "package net.minecraft.locale; public class Language {}".to_owned(),
                ),
                (
                    "demo/Event.java".to_owned(),
                    "package demo; public class Event { public static Runnable LOADED; }"
                        .to_owned(),
                ),
            ])
            .collect();
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(compiled) = javac("default-language-mixins", &sources) else {
            return;
        };
        let parsed: BTreeMap<String, ClassFile> = compiled
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let under = |name: &str, target: &str, plugin: bool| {
            let name = format!("demo/{name}");
            let selected = [(name.clone(), [target.to_owned()].into())].into();
            let mut selection = Selection::build(&selected, vec![], &|class| parsed.get(class));
            selection.language_uninjected = true;
            if plugin {
                selection.replace_mixins(|_, m| Some(Arc::new(m.opaque("a plugin edit".into()))));
            }
            let mut host = client(selection, &[(name, target.to_owned())]);
            host.begin_client_entrypoints();
            answered(&mut host)
        };
        for (name, target, _) in &kept {
            assert!(under(name, target, false), "{name}");
            assert!(!under(name, target, true), "{name} edited by a plugin");
        }
        for (name, target, _) in &changed {
            assert!(!under(name, target, false), "{name}");
        }
    }
}
