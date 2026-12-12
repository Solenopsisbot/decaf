//! `NumberFormat.getInstance`, `getNumberInstance`, `getIntegerInstance` and `getPercentInstance`
//! with a `Locale`, and the calls on the format they make (`number_format_model.rs` is the
//! arithmetic).
//!
//! A format is a handle (`HostKind::NumberFormat`) whose key holds a serial, the factory and the
//! locale family it was made with. A fresh format is the factory's default, so it has no row;
//! the setters (`setMaximumFractionDigits`, `setGroupingUsed`, `setRoundingMode`...) keep their
//! result by serial in a process-wide table, as `regex_matcher.rs` keeps a matcher's position (a
//! handle outlives one invocation, a jar keeps its format in a field). The table holds at most
//! [`MAX_TRACKED`] formats: past that it is emptied and every format made before then is
//! [`Tracked::Changed`], because it may have been changed before the table forgot it.
//!
//! What is answered is Java 25's answer (`tests/fixtures/number_format_locale`); everything else
//! is counted, and a format whose state this module cannot follow is counted from then on:
//!
//! * a locale the model has no symbols for, a `null` locale (Java's helpful `NullPointerException`
//!   text names JDK code), and the four no-argument factories, `getIntegerInstance()` included
//!   (the default locale is the host's: `Locale.getDefault()` is `it_IT` on some hosts, where
//!   `getIntegerInstance().format(1234567)` is `1.234.567`);
//! * a method of the format that is not listed below (`applyPattern`, `setCurrency`,
//!   `setDecimalFormatSymbols`, `clone`...): it may change the format, so the format is
//!   [`Tracked::Changed`] and every later call on it is counted;
//! * a `null` rounding mode, or a setter argument that is not a plain `int`/`boolean`;
//! * a double of 2^53 or more, a double below 2^-23 whose digits `DecimalFormat` may print other
//!   than the shortest ones (a subnormal, or a format keeping fraction digits up to the shortest
//!   ones: `number_format_model.rs`), a `format(Object)` of anything but a boxed primitive, a text
//!   the parse model does not read;
//! * a format handed to a counted call: the callee may be anything, so the format is
//!   [`Tracked::Changed`] ([`note_counted_call`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::runtime::boxed::Boxed;
use crate::runtime::host_ref::{HostKind, HostRef, Methods, instance_of_class};
use crate::runtime::number_format_model::{
    Format, Parsed, ROUNDING_NEEDED, Refusal, Rounding, Style, Symbols,
};
use crate::runtime::{MethodRef, NativeError, StdHost, Value, expect_ref};

/// What `Object` gives a `DecimalFormat`: the text is `DecimalFormat@<hash>` with a hash of its
/// pattern, and `equals` compares settings, so only the same handle (and `null`, a `String`) is
/// answered.
pub(crate) const METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other.kind() == HostKind::NumberFormat => {
                (other.key() == handle.key()).then_some(true)
            }
            Value::Ref(None) => Some(false),
            Value::Ref(Some(marker)) if crate::runtime::value_class::is_plain_string(marker) => Some(false),
            _ => None,
        })
    },
    instance_of: instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// Formats whose settings are kept; at the bound the table is emptied.
const MAX_TRACKED: usize = 4096;

/// What a handle's serial stands for now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tracked {
    /// The format with the settings the setters left.
    Format(Box<Format>),
    /// Something this model did not follow touched it: every call on it is counted.
    Changed,
}

#[derive(Debug)]
struct Table {
    tracked: BTreeMap<u64, Tracked>,
    /// A format with a smaller serial and no row may have been changed before the table was
    /// emptied.
    forgotten_below: u64,
}

static TABLE: Mutex<Table> = Mutex::new(Table {
    tracked: BTreeMap::new(),
    forgotten_below: 0,
});

static NEXT: AtomicU64 = AtomicU64::new(0);

fn table() -> MutexGuard<'static, Table> {
    TABLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Table {
    fn load(&self, serial: u64, default: &Format) -> Tracked {
        match self.tracked.get(&serial) {
            Some(state) => state.clone(),
            None if serial < self.forgotten_below => Tracked::Changed,
            None => Tracked::Format(Box::new(default.clone())),
        }
    }

    fn store(&mut self, serial: u64, state: Tracked, default: &Format) {
        if state == Tracked::Format(Box::new(default.clone())) {
            self.tracked.remove(&serial);
            return;
        }
        if self.tracked.len() >= MAX_TRACKED && !self.tracked.contains_key(&serial) {
            self.tracked.clear();
            self.forgotten_below = NEXT.load(Ordering::Relaxed);
        }
        self.tracked.insert(serial, state);
    }
}

fn style_code(style: Style) -> char {
    match style {
        Style::Number => 'n',
        Style::Integer => 'i',
        Style::Percent => 'p',
    }
}

fn symbols_code(symbols: Symbols) -> char {
    match symbols {
        Symbols::Root => 'r',
        Symbols::German => 'd',
        Symbols::French => 'f',
        Symbols::Italian => 't',
    }
}

/// A new format of `style` with `symbols`: one object per factory call.
fn new_handle(style: Style, symbols: Symbols) -> Value {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    Value::Host(HostRef::new(
        HostKind::NumberFormat,
        format!("{serial}/{}/{}", style_code(style), symbols_code(symbols)),
    ))
}

/// A handle's serial and the format its factory made.
fn identity(handle: &HostRef) -> Option<(u64, Format)> {
    if handle.kind() != HostKind::NumberFormat {
        return None;
    }
    let mut parts = handle.key().split('/');
    let serial = parts.next()?.parse().ok()?;
    let style = match parts.next()? {
        "n" => Style::Number,
        "i" => Style::Integer,
        "p" => Style::Percent,
        _ => return None,
    };
    let symbols = match parts.next()? {
        "r" => Symbols::Root,
        "d" => Symbols::German,
        "f" => Symbols::French,
        "t" => Symbols::Italian,
        _ => return None,
    };
    Some((serial, Format::new(style, symbols)))
}

/// A format handed to a call the host counted (a call no model answers): the callee may
/// change it, so it is followed no more. Only the arguments themselves are looked at, not what
/// a collection among them holds.
pub(crate) fn note_counted_call(args: &[Value]) {
    for value in args {
        if let Value::Host(handle) = value
            && let Some((serial, default)) = identity(handle)
        {
            table().store(serial, Tracked::Changed, &default);
        }
    }
}

/// The language and country of a `Locale` handle or of a jar's `new Locale(..)`.
fn locale_pair(host: &StdHost, locale: &Value) -> Option<(String, String)> {
    if let Some((language, country)) = crate::runtime::host_jdk_constant::locale_parts(locale) {
        return Some((language.to_owned(), country.to_owned()));
    }
    let marker = expect_ref(locale)?;
    host.locales.get(marker).cloned()
}

/// `NumberFormat.get*Instance(Locale)`; `None` for any other call.
pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != "java/text/NumberFormat"
        || r.descriptor != "(Ljava/util/Locale;)Ljava/text/NumberFormat;"
    {
        return None;
    }
    let style = match r.name.as_str() {
        "getInstance" | "getNumberInstance" => Style::Number,
        "getIntegerInstance" => Style::Integer,
        "getPercentInstance" => Style::Percent,
        _ => return None,
    };
    // A null locale throws, with the text of the JDK's own code: counted. So is a locale the
    // model holds no symbols for.
    let symbols = args
        .first()
        .and_then(|locale| locale_pair(host, locale))
        .and_then(|(language, country)| Symbols::of_locale(&language, &country));
    Some(match symbols {
        Some(symbols) => Ok(new_handle(style, symbols)),
        None => host.unknown_host_call(r),
    })
}

fn thrown(class: &str, message: &str) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message: Some(message.to_owned()),
        frame: None,
    }
}

fn text(value: &str) -> Value {
    Value::Ref(Some(value.to_owned()))
}

/// Which way `format(Object)` reads its argument.
enum Number {
    Long(i64),
    Double(f64),
    /// The argument is no `Number`: `IllegalArgumentException`.
    Other,
}

fn classify(value: &Value) -> Option<Number> {
    Some(match value {
        Value::Int(value) => Number::Long(i64::from(*value)),
        Value::Long(value) => Number::Long(*value),
        Value::Float(value) => Number::Double(*value),
        Value::Boxed(Boxed::Integer(value)) => Number::Long(i64::from(*value)),
        Value::Boxed(Boxed::Short(value)) => Number::Long(i64::from(*value)),
        Value::Boxed(Boxed::Byte(value)) => Number::Long(i64::from(*value)),
        Value::Boxed(Boxed::Float(bits)) => Number::Double(f64::from(f32::from_bits(*bits))),
        Value::Boxed(Boxed::Boolean(_) | Boxed::Character(_)) | Value::Ref(None) => Number::Other,
        Value::Ref(Some(marker)) if crate::runtime::value_class::is_plain_string(marker) => Number::Other,
        _ => return None,
    })
}

/// A call on a number format handle; `None` when `receiver` is none.
pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    let (serial, default) = identity(handle)?;
    // What `Object` gives every class is the kind's row (`host_ref.rs`), not a format call.
    if matches!(
        r.name.as_str(),
        "toString" | "hashCode" | "equals" | "getClass"
    ) {
        return None;
    }
    // Load, compute and store are separate lock sections, which is safe: a format is reached only
    // through its handle, a host runs one interpreter thread (`Thread.start` is counted and its
    // body never runs), and a serial is handed out once process-wide, so no second thread can be
    // inside a call on the same format.
    let state = table().load(serial, &default);
    let counted = |host: &mut StdHost| Some(host.unknown_host_call(r));
    let Tracked::Format(mut format) = state else {
        return counted(host);
    };
    if !matches!(
        r.owner.as_str(),
        "java/text/NumberFormat" | "java/text/DecimalFormat" | "java/text/Format"
    ) {
        table().store(serial, Tracked::Changed, &default);
        return counted(host);
    }
    let int = |index: usize| match args.get(index) {
        Some(Value::Int(value)) => Some(*value),
        _ => None,
    };
    let answer = |value: Value| Some(Ok(value));
    // `changed`: the call changed the format and `format` is its new state. `poison`: it may
    // have changed it in a way this model does not follow (a call it does not list, a setter
    // argument `DecimalFormat` caps), so the format is not followed from here on.
    let mut changed = false;
    let mut poison = false;
    let result: Option<Result<Value, NativeError>> = match (r.name.as_str(), r.descriptor.as_str())
    {
        ("format", "(D)Ljava/lang/String;") => {
            let Some(Value::Float(value)) = args.first() else {
                return counted(host);
            };
            format_double(&format, *value)
        }
        ("format", "(J)Ljava/lang/String;") => {
            let Some(Value::Long(value)) = args.first() else {
                return counted(host);
            };
            format_long(&format, *value)
        }
        // Not a Java overload (an `int` widens to `long` at the call): the host's own tests
        // call it so.
        ("format", "(I)Ljava/lang/String;") => {
            let Some(value) = int(0) else {
                return counted(host);
            };
            format_long(&format, i64::from(value))
        }
        ("format", "(Ljava/lang/Object;)Ljava/lang/String;") => {
            match args.first().and_then(classify) {
                Some(Number::Long(value)) => format_long(&format, value),
                Some(Number::Double(value)) => format_double(&format, value),
                Some(Number::Other) => Some(Err(thrown(
                    "java/lang/IllegalArgumentException",
                    "Cannot format given Object as a Number",
                ))),
                None => None,
            }
        }
        ("parse", "(Ljava/lang/String;)Ljava/lang/Number;") => match args.first() {
            Some(Value::Ref(Some(source))) if crate::runtime::value_class::is_plain_string(source) => {
                match format.parse(source) {
                    Some(Some(Parsed::Long(value))) => answer(Value::Long(value)),
                    Some(Some(Parsed::Double(value))) => answer(Value::Float(value)),
                    Some(None) => Some(Err(thrown(
                        "java/text/ParseException",
                        &format!("Unparseable number: \"{source}\""),
                    ))),
                    None => None,
                }
            }
            _ => None,
        },
        ("getMaximumFractionDigits", "()I") => answer(Value::Int(format.max_fraction)),
        ("getMinimumFractionDigits", "()I") => answer(Value::Int(format.min_fraction)),
        ("getMaximumIntegerDigits", "()I") => answer(Value::Int(format.max_integer)),
        ("getMinimumIntegerDigits", "()I") => answer(Value::Int(format.min_integer)),
        ("isGroupingUsed", "()Z") => answer(Value::Int(i32::from(format.grouping))),
        ("isParseIntegerOnly", "()Z") => answer(Value::Int(i32::from(format.parse_integer_only))),
        ("getRoundingMode", "()Ljava/math/RoundingMode;") => answer(
            crate::runtime::host_jdk_constant::rounding_mode(format.rounding.name()),
        ),
        ("setMaximumFractionDigits", "(I)V") => {
            poison = true;
            setter(&mut format, &mut changed, int(0), Format::set_max_fraction)
        }
        ("setMinimumFractionDigits", "(I)V") => {
            poison = true;
            setter(&mut format, &mut changed, int(0), Format::set_min_fraction)
        }
        ("setMaximumIntegerDigits", "(I)V") => {
            poison = true;
            setter(&mut format, &mut changed, int(0), Format::set_max_integer)
        }
        ("setMinimumIntegerDigits", "(I)V") => {
            poison = true;
            setter(&mut format, &mut changed, int(0), Format::set_min_integer)
        }
        ("setGroupingUsed", "(Z)V") => match args.first() {
            Some(Value::Int(value)) => {
                format.grouping = *value != 0;
                changed = true;
                answer(Value::Void)
            }
            _ => {
                poison = true;
                None
            }
        },
        ("setParseIntegerOnly", "(Z)V") => match args.first() {
            Some(Value::Int(value)) => {
                format.parse_integer_only = *value != 0;
                changed = true;
                answer(Value::Void)
            }
            _ => {
                poison = true;
                None
            }
        },
        ("setRoundingMode", "(Ljava/math/RoundingMode;)V") => {
            match args
                .first()
                .and_then(crate::runtime::host_jdk_constant::rounding_mode_name)
                .and_then(Rounding::from_name)
            {
                Some(mode) => {
                    format.rounding = mode;
                    changed = true;
                    answer(Value::Void)
                }
                None => {
                    poison = true;
                    None
                }
            }
        }
        _ => {
            poison = true;
            None
        }
    };
    match result {
        Some(result) => {
            if changed {
                table().store(serial, Tracked::Format(format), &default);
            }
            Some(result)
        }
        None => {
            if poison {
                table().store(serial, Tracked::Changed, &default);
            }
            counted(host)
        }
    }
}

/// A setter of the digit counts.
fn setter(
    format: &mut Format,
    changed: &mut bool,
    count: Option<i32>,
    set: fn(&mut Format, i32),
) -> Option<Result<Value, NativeError>> {
    set(format, count?);
    *changed = true;
    Some(Ok(Value::Void))
}

fn format_double(format: &Format, value: f64) -> Option<Result<Value, NativeError>> {
    match format.format_double(value) {
        Ok(text_value) => Some(Ok(text(&text_value))),
        Err(Refusal::RoundingNeeded) => Some(Err(thrown(
            "java/lang/ArithmeticException",
            ROUNDING_NEEDED,
        ))),
        Err(Refusal::Unmodelled) => None,
    }
}

fn format_long(format: &Format, value: i64) -> Option<Result<Value, NativeError>> {
    match format.format_long(value) {
        Ok(text_value) => Some(Ok(text(&text_value))),
        Err(Refusal::RoundingNeeded) => Some(Err(thrown(
            "java/lang/ArithmeticException",
            ROUNDING_NEEDED,
        ))),
        Err(Refusal::Unmodelled) => None,
    }
}
