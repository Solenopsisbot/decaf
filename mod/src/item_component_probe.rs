//! Measure what the live game answers for the default components of a few fixed items.
//!
//! Diagnostic only: the log reads this, and no Java answer, report row or count does. It asks
//! whether `ItemsHost::item_default_component` gives `minecraft:attribute_modifiers` for vanilla
//! items at server start, and whether the first level load gives the same value.
//!
//! It runs only for a process's first server, and only where the server data probe has just
//! verified the reviewed weapon files ([`wanted`]). Without those exact files and bytes it reads
//! nothing.
//!
//! Logs name only [`CANARIES`] and this file's own words. Ids, amounts and any other text from a
//! component are reduced to counts.

use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use mod_api::serde_json::Value;
use mod_api::{Identifier, ServerHost, Tag};

use crate::LOG;
use crate::server_data_probe::Reading;

/// The only items read. An id the game does not have is a status, so a wrong name here is harmless.
const CANARIES: [&str; 14] = [
    "minecraft:diamond_sword",
    "minecraft:copper_sword",
    "minecraft:iron_axe",
    "minecraft:iron_spear",
    "minecraft:mace",
    "minecraft:trident",
    "minecraft:bow",
    "minecraft:crossbow",
    "minecraft:waxed_copper_block",
    "minecraft:lightning_rod",
    "minecraft:respawn_anchor",
    "minecraft:stick",
    "minecraft:air",
    SKILLET,
];
const SKILLET: &str = "farmersdelight:skillet";

const MODIFIERS: &str = "minecraft:attribute_modifiers";
/// Every item should have this one, so its absence means the item's defaults are not readable.
const CONTROL: &str = "minecraft:max_stack_size";

/// The fields a modifier entry is known to have. The first four are required.
const FIELDS: [&str; 6] = ["type", "id", "amount", "operation", "slot", "display"];
const REQUIRED: usize = 4;

/// The most entries of one list looked at. The rest are only counted.
const ENTRY_LIMIT: usize = 32;

/// No further item is started after this long. One slow host read is not interrupted.
const BUDGET: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Present,
    Absent,
    Unexpected(&'static str),
}

/// What a list of modifiers holds, as counts. The counted entries are at most [`ENTRY_LIMIT`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shape {
    entries: usize,
    attack_damage: u8,
    malformed_damage: u8,
    /// Attack damage without its namespace.
    attack_damage_bare: u8,
    /// Attack damage under the old `generic.` name.
    attack_damage_generic: u8,
    attack_speed: u8,
    other_attribute: u8,
    /// Entries that are no compound, or whose `type` is no string.
    no_attribute: u8,
    amount_double: u8,
    amount_float: u8,
    amount_integer: u8,
    amount_other: u8,
    missing_field: u8,
    unknown_field: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modifiers {
    /// The host's `None`: the item has none, or the host could not tell.
    Absent,
    /// Some other kind of tag, by its NBT name.
    NotList(&'static str),
    List(Shape),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    NotRead,
    Unregistered,
    Panicked(&'static str),
    Read {
        control: Control,
        modifiers: Modifiers,
        /// A hash of the whole value, only for telling two readings apart. Never logged.
        fingerprint: u64,
    },
}

/// One reading of every canary, in [`CANARIES`] order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Items([Item; CANARIES.len()]);

/// Whether this moment's reading is wanted: the process's first server, with the reviewed weapon
/// files verified by the same hook call's server data probe.
fn wanted(first_server: bool, server_data: &Reading) -> bool {
    first_server && matches!(server_data, Ok(counts) if counts.reviewed_weapon_bytes)
}

/// The reading at server start, logged. Call it on the game thread with no lock held.
pub(crate) fn at_server_start(
    host: &dyn ServerHost,
    first_server: bool,
    server_data: &Reading,
    declared: impl FnOnce(&str) -> Option<Value>,
) -> Option<Items> {
    if !wanted(first_server, server_data) {
        return None;
    }
    let (items, took, status) = read(host, declared(SKILLET).as_ref());
    log::info!("{LOG}: {SKILLET} modifier comparison at server start: {status}");
    log::info!(
        "{LOG}: item defaults at server start ({} us): {}",
        took.as_micros(),
        describe(&items)
    );
    Some(items)
}

/// The reading at the first server's first level load, logged beside the one at its start.
pub(crate) fn at_first_level(
    host: &dyn ServerHost,
    server_data: &Reading,
    start: Option<&Items>,
    declared: impl FnOnce(&str) -> Option<Value>,
) {
    if !wanted(true, server_data) {
        if start.is_some() {
            log::info!(
                "{LOG}: item defaults at first level load: not read, the weapon files are not verified"
            );
        }
        return;
    }
    let (items, took, status) = read(host, declared(SKILLET).as_ref());
    log::info!("{LOG}: {SKILLET} modifier comparison at first level load: {status}");
    log::info!(
        "{LOG}: item defaults at first level load ({} us): {}",
        took.as_micros(),
        compare(start, &items)
    );
}

/// Compare the SDK's default with the list we actually submitted, never with a table of stats.
/// Differences can also come from another mod, or from a codec normalizing the representation.
fn compare_declaration(
    expected: Option<&Value>,
    control: Control,
    value: Option<&Tag>,
) -> &'static str {
    let Some(Value::Array(entries)) = expected else {
        return "no declared list";
    };
    if control != Control::Present {
        return "no reliable control";
    }
    let Some(Tag::List(live)) = value else {
        return "no live list";
    };
    if live.len() != entries.len() {
        return "different lengths";
    }
    if live.len() > ENTRY_LIMIT {
        return "above comparison limit";
    }
    if live.is_empty() {
        return "both empty";
    }
    for (entry, tag) in entries.iter().zip(live) {
        let (Value::Object(fields), Tag::Compound(compound)) = (entry, tag) else {
            return "unexpected entry";
        };
        if fields.len() != 5 || compound.len() != 5 {
            return "unexpected fields";
        }
        for key in ["type", "id", "operation", "slot"] {
            let Some(Value::String(text)) = fields.get(key) else {
                return "unexpected fields";
            };
            if tag.get(key) != Some(&Tag::String(text.as_str().into())) {
                return "different fields or order";
            }
        }
        let Some(amount) = fields
            .get("amount")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
        else {
            return "invalid declared amount";
        };
        let actual = match tag.get("amount") {
            Some(Tag::Double(bits)) => f64::from_bits(*bits),
            Some(Tag::Float(bits)) => f64::from(f32::from_bits(*bits)),
            Some(Tag::Byte(n)) => f64::from(*n),
            Some(Tag::Short(n)) => f64::from(*n),
            Some(Tag::Int(n)) => f64::from(*n),
            Some(Tag::Long(n)) if n.unsigned_abs() <= 1 << 53 => *n as f64,
            _ => return "uncomparable amount",
        };
        if actual.to_bits() != amount.to_bits() {
            return "different amount";
        }
    }
    "ordered fields and amounts match"
}

fn read(host: &dyn ServerHost, expected: Option<&Value>) -> (Items, Duration, &'static str) {
    let started = Instant::now();
    let mut status = "not measured";
    let items = read_with(
        |id, control, value| {
            if id == SKILLET {
                status = compare_declaration(expected, control, value);
            }
        },
        |id| host.item_key(id),
        |item, component| host.item_default_component(item, component),
        || started.elapsed(),
    );
    (items, started.elapsed(), status)
}

/// At most three host reads for each canary. The first panic ends the reading: a host that lacks
/// these reads would otherwise print one panic message per item.
fn read_with<K: Copy>(
    mut observe: impl FnMut(&str, Control, Option<&Tag>),
    find: impl Fn(&Identifier) -> Option<K>,
    component: impl Fn(K, &str) -> Option<Tag>,
    spent: impl Fn() -> Duration,
) -> Items {
    let mut items = [Item::NotRead; CANARIES.len()];
    for (name, item) in CANARIES.iter().zip(&mut items) {
        if spent() >= BUDGET {
            break;
        }
        let mut stage = "item lookup";
        let one = || {
            let Some(key) = Identifier::parse(name).ok().and_then(|id| find(&id)) else {
                return Item::Unregistered;
            };
            stage = "stack size";
            let control = match component(key, CONTROL) {
                Some(Tag::Byte(1..) | Tag::Short(1..) | Tag::Int(1..) | Tag::Long(1..)) => {
                    Control::Present
                }
                Some(value) => Control::Unexpected(kind(&value)),
                None => Control::Absent,
            };
            stage = "attribute modifiers";
            let value = component(key, MODIFIERS);
            observe(name, control, value.as_ref());
            let mut hasher = DefaultHasher::new();
            value.hash(&mut hasher);
            Item::Read {
                control,
                modifiers: modifiers(value.as_ref()),
                fingerprint: hasher.finish(),
            }
        };
        *item = catch_unwind(AssertUnwindSafe(one)).unwrap_or(Item::Panicked(stage));
        if matches!(*item, Item::Panicked(_)) {
            break;
        }
    }
    Items(items)
}

/// Check the fields used by the fallback diagnostic together on the same entry.
/// This is a structural check only. The game still owns decoding and registry lookup.
fn damage_fields(entry: &Tag) -> bool {
    let Some(Tag::String(id)) = entry.get("id") else {
        return false;
    };
    let Some(Tag::String(operation)) = entry.get("operation") else {
        return false;
    };
    if Identifier::parse(&id.to_string_lossy()).is_err()
        || !matches!(
            operation.to_string_lossy().as_str(),
            "add_value" | "add_multiplied_base" | "add_multiplied_total"
        )
    {
        return false;
    }
    if let Some(slot) = entry.get("slot") {
        let Tag::String(slot) = slot else {
            return false;
        };
        if !matches!(
            slot.to_string_lossy().as_str(),
            "any"
                | "mainhand"
                | "offhand"
                | "hand"
                | "feet"
                | "legs"
                | "chest"
                | "head"
                | "armor"
                | "body"
                | "saddle"
        ) {
            return false;
        }
    }
    match entry.get("amount") {
        Some(Tag::Float(bits)) => f32::from_bits(*bits).is_finite(),
        Some(Tag::Double(bits)) => f64::from_bits(*bits).is_finite(),
        Some(Tag::Byte(_) | Tag::Short(_) | Tag::Int(_) | Tag::Long(_)) => true,
        _ => false,
    }
}

fn modifiers(value: Option<&Tag>) -> Modifiers {
    let entries = match value {
        None => return Modifiers::Absent,
        Some(Tag::List(entries)) => entries,
        Some(other) => return Modifiers::NotList(kind(other)),
    };
    let mut shape = Shape {
        entries: entries.len(),
        ..Shape::default()
    };
    for entry in entries.iter().take(ENTRY_LIMIT) {
        let attribute = match entry.get("type") {
            Some(Tag::String(name)) => match name.to_string_lossy().as_str() {
                "minecraft:attack_damage" | "attack_damage" if !damage_fields(entry) => {
                    &mut shape.malformed_damage
                }
                "minecraft:attack_damage" => &mut shape.attack_damage,
                "attack_damage" => &mut shape.attack_damage_bare,
                "minecraft:generic.attack_damage" | "generic.attack_damage" => {
                    &mut shape.attack_damage_generic
                }
                "minecraft:attack_speed" | "attack_speed" => &mut shape.attack_speed,
                _ => &mut shape.other_attribute,
            },
            _ => &mut shape.no_attribute,
        };
        *attribute += 1;
        let Tag::Compound(fields) = entry else {
            continue;
        };
        match entry.get("amount") {
            None => {}
            Some(Tag::Double(_)) => shape.amount_double += 1,
            Some(Tag::Float(_)) => shape.amount_float += 1,
            Some(Tag::Byte(_) | Tag::Short(_) | Tag::Int(_) | Tag::Long(_)) => {
                shape.amount_integer += 1;
            }
            Some(_) => shape.amount_other += 1,
        }
        let known = |names: &[&str]| {
            names
                .iter()
                .filter(|name| entry.get(name).is_some())
                .count()
        };
        shape.missing_field += u8::from(known(&FIELDS[..REQUIRED]) < REQUIRED);
        shape.unknown_field += u8::from(fields.len() > known(&FIELDS));
    }
    Modifiers::List(shape)
}

fn kind(tag: &Tag) -> &'static str {
    match tag {
        Tag::End => "end",
        Tag::Byte(_) => "byte",
        Tag::Short(_) => "short",
        Tag::Int(_) => "int",
        Tag::Long(_) => "long",
        Tag::Float(_) => "float",
        Tag::Double(_) => "double",
        Tag::ByteArray(_) => "byte array",
        Tag::String(_) => "string",
        Tag::List(_) => "list",
        Tag::Compound(_) => "compound",
        Tag::IntArray(_) => "int array",
        Tag::LongArray(_) => "long array",
    }
}

impl Shape {
    fn counts(&self) -> [(&'static str, usize); 14] {
        [
            ("attack_damage", self.attack_damage.into()),
            ("malformed attack_damage", self.malformed_damage.into()),
            (
                "attack_damage without namespace",
                self.attack_damage_bare.into(),
            ),
            ("generic.attack_damage", self.attack_damage_generic.into()),
            ("attack_speed", self.attack_speed.into()),
            ("other attribute", self.other_attribute.into()),
            ("no attribute", self.no_attribute.into()),
            ("double amount", self.amount_double.into()),
            ("float amount", self.amount_float.into()),
            ("integer amount", self.amount_integer.into()),
            ("other amount", self.amount_other.into()),
            ("missing field", self.missing_field.into()),
            ("unknown field", self.unknown_field.into()),
            ("not examined", self.entries.saturating_sub(ENTRY_LIMIT)),
        ]
    }
}

/// A reading for the log. Counts of zero are left out.
fn describe(items: &Items) -> String {
    let mut text = String::new();
    for (name, item) in CANARIES.iter().zip(&items.0) {
        if !text.is_empty() {
            text.push_str("; ");
        }
        text.push_str(name);
        text.push(' ');
        let (control, modifiers) = match item {
            Item::NotRead => {
                text.push_str("not read");
                continue;
            }
            Item::Unregistered => {
                text.push_str("not registered");
                continue;
            }
            Item::Panicked(stage) => {
                let _ = write!(text, "host panicked during {stage}");
                continue;
            }
            Item::Read {
                control, modifiers, ..
            } => (control, modifiers),
        };
        match modifiers {
            Modifiers::Absent => text.push_str("no value"),
            Modifiers::NotList(kind) => {
                let _ = write!(text, "not a list ({kind})");
            }
            Modifiers::List(shape) => {
                let _ = write!(text, "list of {}", shape.entries);
                for (label, count) in shape.counts() {
                    if count > 0 {
                        let _ = write!(text, ", {label} {count}");
                    }
                }
            }
        }
        match control {
            Control::Present => (),
            Control::Absent => text.push_str(" [control absent]"),
            Control::Unexpected(kind) => {
                let _ = write!(text, " [control unexpected ({kind})]");
            }
        }
    }
    text
}

/// The level's reading for the log, against the start's.
fn compare(start: Option<&Items>, level: &Items) -> String {
    let Some(start) = start else {
        return format!("{}; at server start: not read", describe(level));
    };
    let measured = |item: &Item| {
        matches!(
            item,
            Item::Read {
                control: Control::Present,
                modifiers: Modifiers::List(_),
                ..
            }
        )
    };
    let mut same = 0;
    let mut changed = Vec::new();
    let mut unknown = Vec::new();
    for (id, (before, after)) in CANARIES.iter().zip(start.0.iter().zip(&level.0)) {
        if !measured(before) || !measured(after) {
            unknown.push(*id);
        } else if before == after {
            same += 1;
        } else {
            changed.push(*id);
        }
    }
    format!(
        "matching lists {same}, changed {} [{}], not comparable {} [{}]. Level readings {}",
        changed.len(),
        changed.join(", "),
        unknown.len(),
        unknown.join(", "),
        describe(level)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_data_probe::{Counts, NotProven};
    use std::cell::Cell;
    use std::collections::BTreeMap;

    const AXE: &str = "minecraft:iron_axe";
    const WAXED: &str = "minecraft:waxed_copper_block";

    fn double(value: f64) -> Tag {
        Tag::Double(value.to_bits())
    }

    fn entry(attribute: &str, amount: Tag) -> Tag {
        Tag::compound([
            ("type", Tag::String(attribute.into())),
            ("id", Tag::String("private_pack:secret_id".into())),
            ("amount", amount),
            ("operation", Tag::String("add_value".into())),
            ("slot", Tag::String("mainhand".into())),
        ])
    }

    fn weapon(damage: f64) -> Tag {
        Tag::List(vec![
            entry("minecraft:attack_damage", double(damage)),
            entry("minecraft:attack_speed", double(-3.1)),
        ])
    }

    /// A game with these items' modifiers, and a readable control for each.
    fn game(values: &[(&'static str, Option<Tag>)]) -> Items {
        let values: BTreeMap<_, _> = values.iter().cloned().collect();
        read_with(
            |_, _, _| {},
            |id| {
                values
                    .keys()
                    .copied()
                    .find(|name| Identifier::parse(name).unwrap() == *id)
            },
            |name, component| match component {
                CONTROL => Some(Tag::Int(64)),
                MODIFIERS => values[name].clone(),
                other => panic!("unexpected component {other}"),
            },
            || Duration::ZERO,
        )
    }

    fn item(items: &Items, wanted: &str) -> Item {
        let at = CANARIES.iter().position(|name| *name == wanted).unwrap();
        items.0[at]
    }

    fn part(items: &Items, wanted: &str) -> String {
        let text = describe(items);
        let start = format!("{wanted} ");
        text.split("; ")
            .find_map(|part| part.strip_prefix(&start))
            .unwrap()
            .to_owned()
    }

    fn shape(entries: Vec<Tag>) -> Shape {
        match modifiers(Some(&Tag::List(entries))) {
            Modifiers::List(shape) => shape,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_canaries_are_distinct_identifiers() {
        for (index, name) in CANARIES.iter().enumerate() {
            assert_eq!(Identifier::parse(name).unwrap().as_str(), *name);
            assert!(!CANARIES[..index].contains(name), "{name}");
        }
    }

    #[test]
    fn a_weapon_an_empty_list_no_value_and_no_item_differ() {
        let items = game(&[
            (AXE, Some(weapon(8.0))),
            (WAXED, Some(Tag::List(vec![]))),
            ("minecraft:stick", None),
        ]);
        assert_eq!(
            part(&items, AXE),
            "list of 2, attack_damage 1, attack_speed 1, double amount 2"
        );
        assert_eq!(part(&items, WAXED), "list of 0");
        assert_eq!(part(&items, "minecraft:stick"), "no value");
        assert_eq!(part(&items, "farmersdelight:skillet"), "not registered");
    }

    #[test]
    fn attribute_spellings_and_amount_kinds_are_counted_apart() {
        let counted = shape(vec![
            entry("minecraft:attack_damage", Tag::Int(1)),
            entry("attack_damage", Tag::Float(1.0f32.to_bits())),
            entry("minecraft:generic.attack_damage", double(1.0)),
            entry("generic.attack_damage", Tag::String("1".into())),
            // Only a whole id counts.
            entry("private_pack:attack_damage", Tag::Byte(1)),
        ]);
        assert_eq!(
            counted,
            Shape {
                entries: 5,
                attack_damage: 1,
                attack_damage_bare: 1,
                attack_damage_generic: 2,
                other_attribute: 1,
                amount_double: 1,
                amount_float: 1,
                amount_integer: 2,
                amount_other: 1,
                ..Shape::default()
            }
        );
    }

    #[test]
    fn malformed_entries_are_counted() {
        let mut extra = entry("minecraft:attack_damage", double(1.0));
        let Tag::Compound(fields) = &mut extra else {
            unreachable!()
        };
        fields.insert("secret_field".into(), Tag::Int(1));
        let counted = shape(vec![
            Tag::Int(1),
            Tag::compound([("type", Tag::Int(1))]),
            extra,
        ]);
        assert_eq!(
            counted,
            Shape {
                entries: 3,
                attack_damage: 1,
                no_attribute: 2,
                amount_double: 1,
                missing_field: 1,
                unknown_field: 1,
                ..Shape::default()
            }
        );
    }

    #[test]
    fn a_bad_damage_entry_is_never_credited_for_another_modifiers_fields() {
        for (field, value) in [
            ("operation", Tag::String("unknown".into())),
            ("operation", Tag::Int(7)),
            ("slot", Tag::String("unknown".into())),
            ("amount", double(f64::NAN)),
            ("amount", double(f64::INFINITY)),
            ("id", Tag::Int(42)),
        ] {
            let mut bad = entry("minecraft:attack_damage", double(1.0));
            let Tag::Compound(fields) = &mut bad else {
                unreachable!()
            };
            fields.insert(field.into(), value);
            let result = shape(vec![bad, entry("minecraft:attack_speed", double(3.0))]);
            assert_eq!(result.attack_damage, 0);
            assert_eq!(result.malformed_damage, 1);
        }
    }

    #[test]
    fn a_read_failure_neither_matches_nor_changes_a_list() {
        let good = game(&[(AXE, Some(weapon(8.0)))]);
        for status in [
            Item::Panicked("item lookup"),
            Item::NotRead,
            Item::Unregistered,
        ] {
            let failure = Items([status; CANARIES.len()]);
            for pair in [(&failure, &failure), (&failure, &good), (&good, &failure)] {
                assert!(
                    compare(Some(pair.0), pair.1)
                        .starts_with("matching lists 0, changed 0 [], not comparable 14 ")
                );
            }
        }
    }

    #[test]
    fn a_long_list_is_examined_only_up_to_the_limit() {
        let counted = shape(vec![entry("minecraft:attack_damage", double(1.0)); 1000]);
        assert_eq!(counted.entries, 1000);
        assert_eq!(usize::from(counted.attack_damage), ENTRY_LIMIT);
        assert!(counted.counts().contains(&("not examined", 968)));
    }

    #[test]
    fn no_text_or_amount_of_a_component_is_logged() {
        let secret = Tag::List(vec![
            entry("private_pack:secret_attribute", double(12345.0)),
            Tag::compound([("secret_field", Tag::String("secret_value".into()))]),
        ]);
        let items = game(&[
            (AXE, Some(secret)),
            (WAXED, Some(Tag::String("secret_value".into()))),
        ]);
        let start = game(&[(AXE, None)]);
        for text in [describe(&items), compare(Some(&start), &items)] {
            for hidden in ["secret", "private_pack", "12345", "mainhand"] {
                assert!(!text.contains(hidden), "{text}");
            }
        }
        assert_eq!(part(&items, WAXED), "not a list (string)");
    }

    #[test]
    fn a_missing_or_odd_control_shows() {
        for (control, text) in [
            (None, "no value [control absent]"),
            (Some(Tag::Int(0)), "no value [control unexpected (int)]"),
            (Some(Tag::Byte(64)), "no value"),
            (Some(Tag::Long(1024)), "no value"),
        ] {
            let items = read_with(
                |_, _, _| {},
                |_| Some(()),
                |(), component| (component == CONTROL).then(|| control.clone()).flatten(),
                || Duration::ZERO,
            );
            assert_eq!(part(&items, AXE), text);
        }
    }

    #[test]
    fn the_first_panic_ends_the_reading() {
        let reads = Cell::new(0);
        let items = read_with(
            |_, _, _| {},
            |id| Some(id.as_str() == AXE),
            |is_axe, _| {
                reads.set(reads.get() + 1);
                assert!(!is_axe, "secret panic");
                None
            },
            || Duration::ZERO,
        );
        // Two items before the axe with two reads each, then the axe's first.
        assert_eq!(reads.get(), 5);
        assert_eq!(item(&items, AXE), Item::Panicked("stack size"));
        assert_eq!(item(&items, WAXED), Item::NotRead);
        assert_eq!(part(&items, AXE), "host panicked during stack size");
        assert!(!describe(&items).contains("secret"));
    }

    #[test]
    fn no_item_is_started_past_the_budget() {
        let found = Cell::new(0);
        let items = read_with(
            |_, _, _| {},
            |_| {
                found.set(found.get() + 1);
                None::<()>
            },
            |(), _| None,
            || BUDGET / 2 * found.get(),
        );
        assert_eq!(found.get(), 2);
        assert_eq!(items.0[1], Item::Unregistered);
        assert_eq!(items.0[2], Item::NotRead);
    }

    #[test]
    fn the_level_is_compared_with_the_start() {
        let start = game(&[(AXE, Some(weapon(8.0)))]);
        assert!(
            compare(Some(&start), &start)
                .starts_with("matching lists 1, changed 0 [], not comparable 13 ")
        );
        // The shape is equal and only an amount differs, which the text cannot show by itself.
        let level = game(&[(AXE, Some(weapon(9.0)))]);
        assert_eq!(describe(&start), describe(&level));
        assert!(
            compare(Some(&start), &level).starts_with(
                "matching lists 0, changed 1 [minecraft:iron_axe], not comparable 13 "
            )
        );
        assert!(compare(None, &level).ends_with("; at server start: not read"));
    }

    #[test]
    fn only_a_first_server_with_verified_weapon_files_is_read() {
        let verified = Ok(Counts {
            reviewed_weapon_bytes: true,
            ..Counts::default()
        });
        assert!(wanted(true, &verified));
        assert!(!wanted(false, &verified));
        assert!(!wanted(true, &Ok(Counts::default())));
        assert!(!wanted(true, &Err(NotProven::HostPanicked)));
    }

    /// The SDK's default host panics on both reads.
    struct NoReads;
    impl mod_api::Host for NoReads {}
    mod_api::impl_host_areas!(NoReads);
    impl ServerHost for NoReads {}
    mod_api::impl_server_host_areas!(NoReads);

    #[test]
    fn a_host_without_the_reads_is_a_status_and_a_closed_gate_reads_nothing() {
        let (items, _, status) = read(&NoReads, None);
        assert_eq!(status, "not measured");
        assert_eq!(items.0[0], Item::Panicked("item lookup"));
        assert!(items.0[1..].iter().all(|item| *item == Item::NotRead));
        assert_eq!(
            at_server_start(&NoReads, true, &Ok(Counts::default()), |_| panic!(
                "closed gate consulted declaration"
            )),
            None
        );
    }

    fn declared_weapon() -> Value {
        mod_api::serde_json::json!([
            {"type":"minecraft:attack_damage","id":"private_pack:secret_id","amount":8.0,
             "operation":"add_value","slot":"mainhand"},
            {"type":"minecraft:attack_speed","id":"private_pack:secret_id","amount":-3.1,
             "operation":"add_value","slot":"mainhand"}
        ])
    }

    #[test]
    fn declaration_comparison_checks_order_control_and_exact_amounts() {
        let declared = declared_weapon();
        let compare =
            |live: &Tag| compare_declaration(Some(&declared), Control::Present, Some(live));
        assert_eq!(compare(&weapon(8.0)), "ordered fields and amounts match");
        assert_eq!(compare(&weapon(8.0_f64.next_up())), "different amount");
        let Tag::List(mut rows) = weapon(8.0) else {
            unreachable!()
        };
        rows.reverse();
        assert_eq!(
            compare(&Tag::List(rows.clone())),
            "different fields or order"
        );
        rows.pop();
        assert_eq!(compare(&Tag::List(rows)), "different lengths");
        assert_eq!(
            compare_declaration(None, Control::Present, Some(&weapon(8.0))),
            "no declared list"
        );
        assert_eq!(
            compare_declaration(Some(&declared), Control::Absent, Some(&weapon(8.0))),
            "no reliable control"
        );
        assert_eq!(
            compare_declaration(Some(&declared), Control::Present, None),
            "no live list"
        );
        let mut wrong = declared.clone();
        wrong[0]["id"] = Value::from("private_pack:other");
        assert_eq!(
            compare_declaration(Some(&wrong), Control::Present, Some(&weapon(8.0))),
            "different fields or order"
        );
        let empty = Value::Array(vec![]);
        assert_eq!(
            compare_declaration(Some(&empty), Control::Present, Some(&Tag::List(vec![]))),
            "both empty"
        );
    }

    /// The same path through the SDK's own fake host and item table.
    #[test]
    fn the_public_reads_are_used() {
        let mut host = mod_api::testing::FakeHost::new();
        host.registries
            .resolve_items([AXE, WAXED, SKILLET].map(|id| Identifier::parse(id).unwrap()))
            .expect("resolve test items");
        host.registries
            .item_component(AXE, MODIFIERS, weapon(8.0))
            .item_component(WAXED, MODIFIERS, Tag::List(vec![]))
            .item_component(SKILLET, MODIFIERS, weapon(8.0));
        let (items, _, status) = read(&host, Some(&declared_weapon()));
        assert_eq!(status, "ordered fields and amounts match");
        assert_eq!(
            items,
            game(&[
                (AXE, Some(weapon(8.0))),
                (WAXED, Some(Tag::List(vec![]))),
                (SKILLET, Some(weapon(8.0)))
            ])
        );
    }
}
