//! Which registry, and which ids, a counted or refused registry call named.
//!
//! The report's counts name only the member. With decaf-hotspot's `--fabric-epoch-ladder` this
//! module keeps, for the members of [`candidate`], one row for each call the host counted, in the
//! order it counted them, and one for each call the bridge's dispatch refused or that threw with
//! nothing counted.
//!
//! A counted row is made where the count is ([`StdHost::unknown_host_call`]), so its status is
//! exact: the rows of a member are its count in the report. The operands are only known to the
//! bridge, which adds them when the call returns ([`StdHost::note_counted_registry_operands`]). A
//! row no returning call explains keeps none. Nothing is guessed.
//!
//! An operand is written only from text its handle already holds: a registry's id, an
//! `Identifier`, a `ResourceKey`'s two ids, or the member that made a placeholder. Any other value
//! is named by its kind. No Java method runs, and the text of a jar's `String` is never kept.
//!
//! Diagnostic only: no answer, count, registration or mark depends on it. It is absent unless the
//! embedder calls [`StdHost::record_registry_attempts`], and an answered call never asks.

use crate::runtime::{HostKind, MethodRef, StdHost, Value, host_ids, host_registry, registry_contents};

/// Rows kept in order. Later ones only raise the totals.
pub const ROWS: usize = 512;
/// The longest text kept of one operand, in bytes.
const TEXT: usize = 512;

const REGISTRY: &str = "Lnet/minecraft/core/Registry;";
const IDENTIFIER: &str = "Lnet/minecraft/resources/Identifier;";
const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";

/// One operand, as far as its handle names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operand {
    Registry(String),
    Id(String),
    /// A `ResourceKey`. A part is `None` when the host cannot name it.
    Key {
        registry: Option<String>,
        id: Option<String>,
    },
    /// A counted call's placeholder: the `owner#name descriptor` that made it.
    Placeholder(String),
    Null,
    /// Any other value, by its kind. Its contents are not kept.
    Unnamed(String),
    TooLong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operands {
    pub registry: Operand,
    /// The id or key operands in argument order: two for `addAlias`, else one.
    pub ids: Vec<Operand>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The host counted this member.
    Counted,
    /// The dispatch refused the call and nothing was counted.
    Refused,
    /// The model threw a Java exception and nothing was counted.
    Threw,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Attempt number, from 0.
    pub seq: u64,
    pub slot: String,
    /// `owner#name descriptor`, as the report's counts name it.
    pub member: String,
    pub status: Status,
    /// The host's count of every unknown call then, this one included.
    pub host_total: usize,
    /// The count was taken back later (`StdHost::rewind_unknown_calls`).
    pub rewound: bool,
    pub operands: Option<Operands>,
}

#[derive(Clone, Debug, Default)]
pub struct RegistryAttempts {
    slot: String,
    pub counted: u64,
    pub refused: u64,
    pub threw: u64,
    pub rows: Vec<Row>,
}

/// The members recorded: `addAlias`, a registration by `ResourceKey`, `registerForHolder`,
/// `getOptional(Identifier)` and `get(ResourceKey)`.
fn candidate(r: &MethodRef) -> bool {
    let Some(params) = r.descriptor.strip_prefix('(') else {
        return false;
    };
    let entry = params.strip_prefix(REGISTRY).unwrap_or(params);
    registry_contents::is_registry_owner(&r.owner)
        && match r.name.as_str() {
            "addAlias" => {
                params
                    .strip_prefix(IDENTIFIER)
                    .and_then(|rest| rest.strip_prefix(IDENTIFIER))
                    == Some(")V")
            }
            "register" => entry.starts_with(KEY),
            "registerForHolder" => entry.starts_with(KEY) || entry.starts_with(IDENTIFIER),
            "getOptional" => params.strip_prefix(IDENTIFIER) == Some(")Ljava/util/Optional;"),
            "get" => params.strip_prefix(KEY) == Some(")Ljava/util/Optional;"),
            _ => false,
        }
}

fn bounded(text: &str, make: impl FnOnce(String) -> Operand) -> Operand {
    if text.len() > TEXT {
        Operand::TooLong
    } else {
        make(text.to_owned())
    }
}

fn operand(value: Option<&Value>) -> Operand {
    let Some(value) = value else {
        return Operand::Unnamed("missing".into());
    };
    if let Some(id) = host_registry::registry_id(value) {
        return bounded(id, Operand::Registry);
    }
    if let Some(id) = host_ids::identifier_key(value) {
        return bounded(id, Operand::Id);
    }
    let handle = match value {
        Value::Host(handle) => handle,
        Value::Ref(None) => return Operand::Null,
        Value::Ref(Some(_)) => return Operand::Unnamed("text".into()),
        _ => return Operand::Unnamed("not a reference".into()),
    };
    match handle.kind() {
        HostKind::ResourceKey => {
            let registry = host_ids::resource_key_parts(value).map(|(registry, _)| registry);
            let location = host_ids::key_location(value);
            let id = location
                .as_ref()
                .and_then(host_ids::identifier_key)
                .map(str::to_owned);
            if [&registry, &id]
                .into_iter()
                .flatten()
                .any(|part| part.len() > TEXT)
            {
                return Operand::TooLong;
            }
            Operand::Key { registry, id }
        }
        HostKind::UnknownValue => match serde_json::from_str::<[String; 3]>(handle.key()) {
            Ok([owner, name, descriptor]) => {
                bounded(&format!("{owner}#{name}{descriptor}"), Operand::Placeholder)
            }
            Err(_) => Operand::Unnamed("UnknownValue".into()),
        },
        kind => Operand::Unnamed(format!("{kind:?}")),
    }
}

/// `receiver` is `None` for `Registry`'s static helpers, which take the registry first.
fn operands(r: &MethodRef, receiver: Option<&Value>, args: &[Value]) -> Operands {
    let (registry, rest) = match receiver {
        Some(receiver) => (Some(receiver), args),
        None => (args.first(), args.get(1..).unwrap_or_default()),
    };
    let ids = if r.name == "addAlias" { 2 } else { 1 };
    Operands {
        registry: operand(registry),
        ids: (0..ids).map(|index| operand(rest.get(index))).collect(),
    }
}

impl RegistryAttempts {
    /// Calls recorded, those without a row included.
    pub fn attempts(&self) -> u64 {
        self.counted + self.refused + self.threw
    }

    fn push(
        &mut self,
        r: &MethodRef,
        status: Status,
        host_total: usize,
        operands: impl FnOnce() -> Option<Operands>,
    ) {
        if self.rows.len() < ROWS {
            let row = Row {
                seq: self.attempts(),
                slot: self.slot.clone(),
                member: format!("{}#{}{}", r.owner, r.name, r.descriptor),
                status,
                host_total,
                rewound: false,
                operands: operands(),
            };
            self.rows.push(row);
        }
        match status {
            Status::Counted => self.counted += 1,
            Status::Refused => self.refused += 1,
            Status::Threw => self.threw += 1,
        }
    }

    /// The host counted `r`, its `host_total`th count.
    pub(crate) fn count(&mut self, r: &MethodRef, host_total: usize) {
        if candidate(r) {
            self.push(r, Status::Counted, host_total, || None);
        }
    }

    /// Counts after the first `host_total` were taken back.
    pub(crate) fn rewind(&mut self, host_total: usize) {
        for row in &mut self.rows {
            row.rewound |= row.status == Status::Counted && row.host_total > host_total;
        }
    }

    /// Name the operands of the one row the returning call `r` made. The host may have counted it
    /// under another owner (the interface's), so the owner is not compared. With several such
    /// rows a nested call was counted too, and which is whose is not known: none is named.
    fn explain(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        counted_before: usize,
    ) {
        let member = format!("#{}{}", r.name, r.descriptor);
        let mut made = self
            .rows
            .iter_mut()
            .rev()
            .take_while(|row| row.host_total > counted_before)
            .filter(|row| {
                row.status == Status::Counted
                    && !row.rewound
                    && row.operands.is_none()
                    && row.member.ends_with(&member)
            });
        if let (Some(row), None) = (made.next(), made.next()) {
            row.operands = Some(operands(r, receiver, args));
        }
    }
}

impl StdHost {
    /// Record from now on, under `slot`. Rows already recorded stay.
    pub fn record_registry_attempts(&mut self, slot: &str) {
        self.registry_attempts.get_or_insert_with(Box::default).slot = slot.to_owned();
    }

    /// Name the slot later calls belong to. No effect when recording is off.
    pub fn registry_attempts_slot(&mut self, slot: &str) {
        if let Some(attempts) = &mut self.registry_attempts {
            attempts.slot = slot.to_owned();
        }
    }

    /// Stop recording and hand back what was recorded.
    pub fn take_registry_attempts(&mut self) -> Option<Box<RegistryAttempts>> {
        self.registry_attempts.take()
    }

    /// The bridge's call `r` returned and something was counted since `counted_before`.
    #[cold]
    #[inline(never)]
    pub fn note_counted_registry_operands(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        counted_before: usize,
    ) {
        if let Some(attempts) = &mut self.registry_attempts
            && candidate(r)
        {
            attempts.explain(r, receiver, args, counted_before);
        }
    }

    /// The bridge's call `r` was refused, or `threw`, and nothing was counted.
    #[cold]
    #[inline(never)]
    pub fn note_refused_registry_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        threw: bool,
    ) {
        let total = self.unknown_host_call_count();
        if let Some(attempts) = &mut self.registry_attempts
            && candidate(r)
        {
            let status = if threw {
                Status::Threw
            } else {
                Status::Refused
            };
            attempts.push(r, status, total, || Some(operands(r, receiver, args)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::HostRef;

    const OWNER: &str = "net/minecraft/core/Registry";
    const ALIAS: &str =
        "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)V";
    const OPTIONAL: &str = "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;";
    const REGISTER: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn id(text: &str) -> Value {
        host_ids::identifier_of_text(text)
    }

    #[test]
    fn only_the_named_registry_members_are_candidates() {
        let by_id = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;";
        let get = "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;";
        let info = "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;";
        for (name, descriptor, wanted) in [
            ("addAlias", ALIAS, true),
            ("register", REGISTER, true),
            ("register", info, true),
            ("register", by_id, false),
            ("registerForHolder", REGISTER, true),
            ("registerForHolder", by_id, true),
            ("getOptional", OPTIONAL, true),
            ("getOptional", get, false),
            ("get", get, true),
            ("get", OPTIONAL, false),
            ("containsKey", OPTIONAL, false),
            ("get", "Ljava/util/Optional;", false),
        ] {
            let r = member("net/minecraft/core/MappedRegistry", name, descriptor);
            assert_eq!(candidate(&r), wanted, "{name}{descriptor}");
            assert!(!candidate(&member("demo/Registry", name, descriptor)));
        }
    }

    /// Off, nothing is kept. On, the counts are the same, and each has its row.
    #[test]
    fn a_counted_call_has_one_row_with_its_slot_order_and_operands() {
        let alias = member(OWNER, "addAlias", ALIAS);
        let get = member(OWNER, "getOptional", OPTIONAL);
        let other = member("demo/Other", "call", "()V");
        let blocks = host_registry::registry("minecraft:block");
        let run = |host: &mut StdHost| {
            for (slot, r, args) in [
                ("3", &alias, vec![id("demo:old"), id("demo:new")]),
                ("3", &other, Vec::new()),
                ("4", &get, vec![id("demo:absent")]),
            ] {
                host.registry_attempts_slot(slot);
                let before = host.unknown_host_call_count();
                host.unknown_host_call(r).unwrap();
                host.note_counted_registry_operands(r, Some(&blocks), &args, before);
            }
            host.unknown_host_calls()
        };
        let mut off = StdHost::new();
        let counts = run(&mut off);
        assert!(off.take_registry_attempts().is_none());

        let mut host = StdHost::new();
        host.record_registry_attempts("open");
        assert_eq!(run(&mut host), counts);
        let attempts = host.take_registry_attempts().unwrap();
        assert!(host.take_registry_attempts().is_none(), "take stops it");
        assert_eq!((attempts.counted, attempts.attempts()), (2, 2));
        let [first, second] = attempts.rows.as_slice() else {
            panic!("{attempts:?}");
        };
        assert_eq!(
            (first.seq, first.slot.as_str(), first.host_total),
            (0, "3", 1)
        );
        assert_eq!(
            (second.seq, second.slot.as_str(), second.host_total),
            (1, "4", 3)
        );
        assert_eq!(first.member, format!("{OWNER}#addAlias{ALIAS}"));
        assert_eq!(
            first.operands,
            Some(Operands {
                registry: Operand::Registry("minecraft:block".into()),
                ids: vec![
                    Operand::Id("demo:old".into()),
                    Operand::Id("demo:new".into())
                ],
            })
        );
        assert_eq!(
            second.operands.as_ref().unwrap().ids,
            [Operand::Id("demo:absent".into())]
        );
    }

    /// A row that no returning call explains, or that could be one of two calls, stays unnamed.
    #[test]
    fn operands_are_never_given_to_another_calls_row() {
        let get = member(OWNER, "getOptional", OPTIONAL);
        let blocks = host_registry::registry("minecraft:block");
        let args = [id("demo:a")];
        let mut host = StdHost::new();
        host.record_registry_attempts("open");
        host.unknown_host_call(&get).unwrap();
        // A later call that counted something else.
        let before = host.unknown_host_call_count();
        host.unknown_host_call(&member("demo/Other", "call", "()V"))
            .unwrap();
        host.note_counted_registry_operands(&get, Some(&blocks), &args, before);
        // Two counts of the member inside one call.
        let before = host.unknown_host_call_count();
        host.unknown_host_call(&get).unwrap();
        host.unknown_host_call(&get).unwrap();
        host.note_counted_registry_operands(&get, Some(&blocks), &args, before);
        let attempts = host.take_registry_attempts().unwrap();
        assert_eq!(attempts.rows.len(), 3);
        assert!(attempts.rows.iter().all(|row| row.operands.is_none()));
    }

    #[test]
    fn an_operand_is_named_only_from_its_own_handle() {
        let named = |value: Value| operand(Some(&value));
        assert_eq!(
            named(host_ids::resource_key_named("minecraft:block", "demo:a")),
            Operand::Key {
                registry: Some("minecraft:block".into()),
                id: Some("demo:a".into()),
            }
        );
        assert_eq!(
            named(host_registry::root_registry()),
            Operand::Registry("minecraft:root".into())
        );
        assert_eq!(
            named(crate::runtime::unknown_value(&member("demo/A", "a", "()Ldemo/B;"))),
            Operand::Placeholder("demo/A#a()Ldemo/B;".into())
        );
        assert_eq!(named(Value::Ref(None)), Operand::Null);
        // A jar's text is not kept, whatever it spells.
        assert_eq!(
            named(Value::Ref(Some("secret:text".into()))),
            Operand::Unnamed("text".into())
        );
        assert_eq!(
            named(Value::Host(HostRef::new(
                HostKind::JarObject,
                "demo/Secret#7"
            ))),
            Operand::Unnamed("JarObject".into())
        );
        assert_eq!(
            named(id(&format!("demo:{}", "a".repeat(TEXT)))),
            Operand::TooLong
        );
        assert_eq!(operand(None), Operand::Unnamed("missing".into()));
    }

    #[test]
    fn a_static_registration_names_its_registry_and_key_but_not_its_value() {
        let r = member(OWNER, "register", REGISTER);
        let args = [
            host_registry::registry("minecraft:item"),
            host_ids::resource_key_named("minecraft:item", "demo:a"),
            Value::Ref(Some("secret".into())),
        ];
        let mut host = StdHost::new();
        host.record_registry_attempts("open");
        host.note_refused_registry_call(&r, None, &args, false);
        host.note_refused_registry_call(&r, None, &args[..1], true);
        assert_eq!(host.unknown_host_call_count(), 0);
        let attempts = host.take_registry_attempts().unwrap();
        assert_eq!((attempts.refused, attempts.threw), (1, 1));
        assert_eq!(attempts.rows[0].status, Status::Refused);
        let operands = attempts.rows[0].operands.as_ref().unwrap();
        assert_eq!(
            operands.registry,
            Operand::Registry("minecraft:item".into())
        );
        assert_eq!(operands.ids.len(), 1);
        assert!(!format!("{attempts:?}").contains("secret"));
        assert_eq!(attempts.rows[1].status, Status::Threw);
        assert_eq!(
            attempts.rows[1].operands.as_ref().unwrap().ids,
            [Operand::Unnamed("missing".into())]
        );
    }

    #[test]
    fn rows_are_bounded_and_a_rewound_count_is_marked() {
        let alias = member(OWNER, "addAlias", ALIAS);
        let mut host = StdHost::new();
        host.record_registry_attempts("open");
        host.unknown_host_call(&alias).unwrap();
        let mark = host.unknown_calls_mark();
        host.unknown_host_call(&alias).unwrap();
        host.rewind_unknown_calls(mark);
        for _ in 0..ROWS {
            host.unknown_host_call(&alias).unwrap();
        }
        let attempts = host.take_registry_attempts().unwrap();
        assert_eq!(attempts.rows.len(), ROWS);
        assert_eq!(attempts.counted, ROWS as u64 + 2);
        let rewound: Vec<_> = attempts.rows.iter().map(|row| row.rewound).collect();
        assert_eq!(rewound[..3], [false, true, false]);
        assert!(!rewound[3..].contains(&true));
    }
}
