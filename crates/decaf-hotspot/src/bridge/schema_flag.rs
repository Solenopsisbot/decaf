//! `SharedConstants.CHECK_DATA_FIXER_SCHEMA`, the one game field a mod may store
//! (`horizon_native_java::SchemaScan` has the game's side of it).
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
use horizon_native_java::{SCHEMA_FLAG, SCHEMA_FLAG_OWNER};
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
            let found = crate::mixin::game::schema_initializers(jars);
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
    decaf_hotspot::native::boundary(&mut env, 0, |env| {
        let Ok(initializer) = env.get_string(&initializer).map(String::from) else {
            return 0;
        };
        try_with(|s| s.schema_flag_store(id, &initializer, value != 0)).map_or(0, u8::from)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "demo/A";
    const B: &str = "demo/B";

    fn flag() -> SchemaFlag {
        SchemaFlag {
            initializers: Some(BTreeSet::from([A.to_owned(), B.to_owned()])),
            ..Default::default()
        }
    }

    /// Runs `class`'s initializer up to the clearing store.
    fn clear(flag: &mut SchemaFlag, class: &str) -> bool {
        flag.read(true) == Some(true) && flag.write(true, class, false)
    }

    #[test]
    fn the_flag_is_on_cleared_and_on_again() {
        let mut flag = flag();
        for class in [A, B] {
            assert_eq!(flag.read(true), Some(true));
            assert!(flag.write(true, class, false));
            assert_eq!(flag.known, Known::Cleared(class.into()));
            assert!(flag.write(true, class, true));
            assert_eq!(flag.known, Known::On);
        }
        assert_eq!(flag.read(true), Some(true));
    }

    /// Nothing of one session reaches another.
    #[test]
    fn a_new_session_starts_on() {
        let mut first = flag();
        assert!(clear(&mut first, A));
        let mut lost = flag();
        assert!(!lost.write(true, "", false));
        for old in [first, lost] {
            assert_ne!(old.known, Known::On);
        }
        assert_eq!(flag().read(true), Some(true));
        let state = State::new(StdHost::new(), Facts::default());
        assert_eq!(state.schema_flag.known, Known::On);
        assert!(state.schema_flag.jars.is_none() && state.schema_flag.initializers.is_none());
    }

    /// Every other store refuses, and the value is unknown from then on, so nothing later is
    /// taken either.
    #[test]
    fn any_other_store_refuses_for_the_rest_of_the_session() {
        type Store = fn(&mut SchemaFlag) -> bool;
        let cases: [(&str, Store); 9] = [
            ("other code", |f| {
                f.read(true);
                f.write(true, "", false)
            }),
            ("an unrecognised class", |f| {
                f.read(true);
                f.write(true, "demo/C", false)
            }),
            ("a store without its read", |f| f.write(true, A, false)),
            ("a store of true", |f| {
                f.read(true);
                f.write(true, A, true)
            }),
            ("a second clear", |f| {
                assert!(clear(f, A));
                f.write(true, A, false)
            }),
            ("another class's restore", |f| {
                assert!(clear(f, A));
                f.write(true, B, true)
            }),
            // B found the field cleared by A, or A never put it back.
            ("a clear inside another", |f| {
                assert!(clear(f, A));
                assert_eq!(f.read(true), None);
                f.write(true, B, false)
            }),
            // The read an initializer saved was counted, so it did not save the value.
            ("an unqualified read", |f| {
                assert_eq!(f.read(false), None);
                f.write(true, A, false)
            }),
            ("an unqualified store", |f| {
                f.read(true);
                f.write(false, A, false)
            }),
        ];
        for (name, store) in cases {
            let mut flag = flag();
            assert!(!store(&mut flag), "{name}");
            assert_eq!(flag.known, Known::Unknown, "{name}");
            assert_eq!(flag.read(true), None, "{name}");
            for value in [false, true] {
                assert!(!flag.write(true, A, value), "{name}");
            }
            assert_eq!(flag.read(true), None, "{name}");
        }
    }

    /// A read inside the window is not answered, and does not end it.
    #[test]
    fn a_read_while_cleared_is_unknown_and_the_restore_still_counts() {
        let mut flag = flag();
        assert!(clear(&mut flag, A));
        assert_eq!(flag.read(true), None);
        assert!(flag.write(true, A, true));
        assert_eq!(flag.read(true), Some(true));
    }

    /// Without the launch's jars, or on a surface that is not the pinned one, the field is no
    /// answer of this module.
    #[test]
    fn a_session_without_the_pinned_surface_answers_nothing() {
        let mut state = State::new(StdHost::new(), Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::StaticField,
                member: MethodRef {
                    owner: SCHEMA_FLAG_OWNER.into(),
                    name: SCHEMA_FLAG.into(),
                    descriptor: "Z".into(),
                },
            }])
            .unwrap();
        state.set_launch_jars(&[]);
        let route = Arc::clone(state.route(0).unwrap());
        assert!(is_schema_flag(&route));
        assert!(state.schema_flag_answer(&route).is_none());
        assert!(!state.schema_flag_store(0, A, false));
        assert!(!state.schema_flag_store(1, A, false));
        assert_eq!(state.backend.host_calls, 0);
        assert!(
            state.schema_flag.initializers.is_none(),
            "scanned for nothing"
        );
    }
}
