//! `SharedConstants.CHECK_DATA_FIXER_SCHEMA`, the one game field a mod may store
//! (`crate::runtime::SchemaScan` has the game's side of it).
//!
//! The field starts `true`, does nothing when stored, and is read by the game only in
//! `Util.fetchChoiceType`. No model of Decaf reads it, so what this module owes a mod is the
//! value: a read is answered only while the session knows it, and a store is accepted only when
//! the value after the matching restore is known too. That takes all of:
//!
//! * the pinned 26.3 Fabric surface, and no selected Mixin that can change the class's statics;
//! * a pack where nothing but recognised save, clear and restore initializers names the field
//!   (`mixin::game::schema_initializers`, over the launch's jars, on the first use of the field);
//! * for a store, the storing code itself: the `<clinit>` of one of those classes, in the
//!   launch's mod class loader (`decaf.rt.SchemaFlag#initializer`).
//!
//! One initializer may hold the field cleared at a time. While it does, a read is counted, as
//! every read was before: only another initializer could be asking, and whether the first one
//! is still running or died of an exception (which leaves the real field `false` for good, or
//! is Decaf's own refusal, which the real game would not have thrown) is not known. A store that
//! does not fit refuses as every other `putstatic` on a game class does, and leaves the value
//! unknown for the rest of the session. The state is the session's: a new one starts `true`.
use super::*;
use crate::runtime::{SCHEMA_FLAG, SCHEMA_FLAG_OWNER};
use std::collections::BTreeSet;

#[derive(Debug, Default, PartialEq, Eq)]
enum Known {
    /// The game's own value.
    #[default]
    On,
    /// Cleared by this class's initializer, which has not put it back.
    Cleared(String),
    Unknown,
}

#[derive(Default)]
pub(super) struct SchemaFlag {
    /// The launch's jars. Without them nothing says who else stores the field.
    jars: Option<Vec<String>>,
    /// The recognised initializers, once something used the field. Empty when the pack does not
    /// qualify.
    initializers: Option<BTreeSet<String>>,
    known: Known,
    /// Whether the last use of the field was an exact read: the value an initializer saves.
    saved: bool,
}

impl SchemaFlag {
    /// The value a `getstatic` finds, when it is known.
    fn read(&mut self, qualified: bool) -> Option<bool> {
        self.saved = qualified && self.known == Known::On;
        self.saved.then_some(true)
    }

    /// Whether `initializer`'s store of `value` is one whose effect stays known.
    fn write(&mut self, qualified: bool, initializer: &str, value: bool) -> bool {
        let saved = std::mem::take(&mut self.saved);
        let ours = qualified
            && self
                .initializers
                .as_ref()
                .is_some_and(|classes| classes.contains(initializer));
        self.known = match &self.known {
            Known::On if ours && saved && !value => Known::Cleared(initializer.to_owned()),
            Known::Cleared(by) if ours && by == initializer && value => Known::On,
            _ => Known::Unknown,
        };
        self.known != Known::Unknown
    }
}

fn is_schema_flag(route: &Route) -> bool {
    let r = &route.member;
    route.kind == RouteKind::StaticField
        && r.name == SCHEMA_FLAG
        && r.owner == SCHEMA_FLAG_OWNER
        && r.descriptor == "Z"
}

impl State {
    /// The jars whose classes this session's mods are, nested ones included.
    pub(crate) fn set_launch_jars(&mut self, jars: &[String]) {
        self.schema_flag.jars = Some(jars.to_vec());
    }

    /// Whether the launch leaves the field to the recognised initializers: see the module docs.
    fn schema_flag_qualified(&mut self) -> bool {
        if !self.supports_transfer_api()
            || !self
                .routes
                .fact_static_field(SCHEMA_FLAG_OWNER, SCHEMA_FLAG, "Z")
            || !self
                .backend
                .host()
                .game_class_statics_exact(SCHEMA_FLAG_OWNER)
        {
            return false;
        }
        let flag = &mut self.schema_flag;
        let Some(jars) = &flag.jars else {
            return false;
        };
        let initializers = flag.initializers.get_or_insert_with(|| {
            let started = std::time::Instant::now();
            let found = crate::hotspot::mixin::game::schema_initializers(jars);
            let ms = started.elapsed().as_millis();
            match found {
                Ok(classes) => {
                    eprintln!(
                        "decaf: {SCHEMA_FLAG}: {} initializers save, clear and restore it, {ms} ms",
                        classes.len()
                    );
                    classes
                }
                Err(why) => {
                    eprintln!("decaf: {SCHEMA_FLAG}: stores refuse, {ms} ms: {why}");
                    BTreeSet::new()
                }
            }
        });
        !initializers.is_empty()
    }

    /// The field's `getstatic`. `None` leaves it to the ordinary counted static field.
    pub(super) fn schema_flag_answer<'l>(&mut self, route: &Route) -> Option<Produced<'l>> {
        if !is_schema_flag(route) {
            return None;
        }
        let qualified = self.schema_flag_qualified();
        let value = self.schema_flag.read(qualified)?;
        self.backend.host_calls += 1;
        Some(Produced::Value(
            Value::Int(i32::from(value)),
            Arc::clone(&route.result),
        ))
    }

    /// A `putstatic` of a boolean by the initializer of `initializer`, or by other code (""):
    /// whether the session takes it. Any other member is not this module's, and is refused.
    fn schema_flag_store(&mut self, id: i32, initializer: &str, value: bool) -> bool {
        if self.poisoned.is_some() || !self.routes.get(id).is_some_and(|r| is_schema_flag(r)) {
            return false;
        }
        let qualified = self.schema_flag_qualified();
        let taken = self.schema_flag.write(qualified, initializer, value);
        if taken {
            self.backend.host_calls += 1;
        }
        taken
    }
}

/// `Bridge.storeSchemaFlag(member, value, initializer)`: false whenever the store must refuse,
/// which `Bridge.putStatic` then does, with its own count. So a thread or a session that may not
/// enter the bridge counts once, as before.
pub(super) extern "system" fn store<'l>(
    mut env: JNIEnv<'l>,
    _c: JClass<'l>,
    id: jint,
    value: jboolean,
    initializer: JString<'l>,
) -> jboolean {
    crate::hotspot::native::boundary(&mut env, 0, |env| {
        let Ok(initializer) = env.get_string(&initializer).map(String::from) else {
            return 0;
        };
        try_with(|s| s.schema_flag_store(id, &initializer, value != 0)).map_or(0, u8::from)
    })
}
