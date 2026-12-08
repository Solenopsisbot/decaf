//! The one reader for `fabric.mod.json`: the JSON Fabric Loader 0.20.1 accepts, and nothing
//! else.
//!
//! Fabric reads `fabric.mod.json` with its bundled Gson `JsonReader` in its default
//! (non-lenient) mode (`ModMetadataParser`). That reader is not strict JSON. Each difference
//! below was checked against the real `fabric-loader-0.20.1.jar` with
//! `crates/decaf-hotspot/tests/oracle/RealpackOracle.java json`, which calls
//! `ModMetadataParser.parseMetadata` on each file. The differences Decaf accepts are an
//! allow-list, each one rewritten into the strict JSON `serde_json` reads, with the same
//! value:
//!
//! - a raw U+0000..U+001F inside a string, keys included, becomes its escape;
//! - a leading byte-order mark (U+FEFF) is dropped, but only when Fabric reads the document
//!   once: its first key other than `$schema` is `schemaVersion`. Otherwise
//!   `ModMetadataParser.readModMetadata` rewinds the reader to read it again, and Gson then
//!   fails on the BOM, so Decaf refuses;
//! - the escape `\'` reads as `'`;
//! - a backslash followed by a raw line feed reads as a line feed;
//! - anything after the root object (garbage, whitespace, a second object) is ignored.
//!
//! Five real-pack documents need the first one: BCLib, BetterEnd, BetterNether, and
//! WorldWeaver's nested `wover-story-api` and `wunderlib`, all with raw newlines in
//! `description`. Before this reader, Decaf refused those mods at load. Worse, several sites
//! read the documents with strict `serde_json` and silently got nothing (no nested jars, no
//! `provides`).
//!
//! Some leniencies are not modelled and the document is refused:
//! - Fabric accepts a key twice. For `id` the last one wins, but the V1 parser handles some
//!   keys entry by entry (`depends` lists), so a single last-wins value would not be what
//!   Fabric read. Inside the root's `custom` value a repeated key is modelled (last value,
//!   first position) and accepted.
//! - A document nested deeper than `serde_json`'s limit.
//! - A `\u` escape that is a lone surrogate.
//! - A root that is not an object, which Fabric refuses too.
//! - A `schemaVersion` that is not an integer literal. Fabric refuses a string, and reads a
//!   number with `nextInt`, which takes `1.0` but not `1.5`; Decaf refuses every non-integer.
//!
//! Fabric's V1 parser also refuses a `custom` that is not an object ("Custom values must be in
//! an object"), and so does Decaf. A document with no `schemaVersion` is Fabric's V0 format:
//! Decaf refuses it rather than read it as V1, and refuses any schema version but 1.
//!
//! Invalid UTF-8 never reaches this reader as text: Fabric replaces it with U+FFFD and Decaf
//! does not model that replacement. [`fabric_mod_json`] refuses it.
//!
//! The oracle rejects these, and so does `serde_json`, so they stay refused: comments
//! (`//`, `/* */`, `#`), trailing commas, single-quoted or unquoted strings, `;`, `=` or
//! `=>` separators, `NaN`, leading zeros, form feed or NBSP as whitespace, a missing comma,
//! an unknown escape, a short `\u`, and an empty value.

use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeSet;

/// Read the bytes of a `fabric.mod.json` the way Fabric Loader 0.20.1 does (module docs), or
/// say why Decaf will not.
pub fn fabric_mod_json(bytes: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| {
        format!("not UTF-8 ({e}); Fabric replaces it and Decaf does not model the replacement")
    })?;
    fabric_mod_json_text(text)
}

/// [`fabric_mod_json`] for a document already decoded as UTF-8.
pub fn fabric_mod_json_text(text: &str) -> Result<Value, String> {
    let bom = text.starts_with('\u{feff}');
    let text = lenient_json_text(text);
    // Fabric reads one root value and ignores whatever follows it: take the first value off
    // the stream and never ask for the end of input.
    let value = serde_json::Deserializer::from_str(&text)
        .into_iter::<Value>()
        .next()
        .ok_or_else(|| "fabric.mod.json is empty".to_owned())?
        .map_err(|e| e.to_string())?;
    let Some(root) = value.as_object() else {
        return Err("the root of fabric.mod.json is not an object".to_owned());
    };
    refuse_duplicate_keys(&text)?;
    // `ModMetadataParser.readModMetadata` (javap): the first key other than `$schema`
    // (`IGNORED_KEYS`) is `schemaVersion`, or Fabric rewinds and reads the document again.
    // Key order is the document's (`serde_json`'s `preserve_order`).
    let read_once = root
        .keys()
        .find(|key| *key != "$schema")
        .map(String::as_str)
        == Some("schemaVersion");
    if bom && !read_once {
        return Err(
            "a byte-order mark before a document Fabric reads twice (`schemaVersion` missing or not the first key); Fabric's reader fails on the rewind"
                .to_owned(),
        );
    }
    // Decaf reads only schema version 1 (review round 2, V0 ruling). A document with no
    // `schemaVersion` is Fabric's V0 format, whose keys mean other things (`requires`,
    // `initializer`, a `side`), and reading it as V1 would launch a different mod; the real
    // pack and the board corpus have no V0 document (0 of 644). A later schema version is
    // one Fabric Loader 0.20.1 refuses.
    let schema = match root.get("schemaVersion") {
        None => {
            return Err(
                "no \"schemaVersion\": Fabric reads this as its V0 format, which Decaf does not read"
                    .to_owned(),
            );
        }
        Some(version) => version.as_u64().ok_or_else(|| {
            format!("\"schemaVersion\" is {version}, not an integer; Decaf reads only an integer")
        })?,
    };
    if schema != 1 {
        return Err(format!(
            "\"schemaVersion\" is {schema}; Decaf reads only schema version 1"
        ));
    }
    if root.get("custom").is_some_and(|custom| !custom.is_object()) {
        return Err("Custom values must be in an object".to_owned());
    }
    Ok(value)
}

/// Rewrite the leniencies [`fabric_mod_json`] accepts into strict JSON with the same value.
///
/// A raw control character inside a string literal becomes its escape, `\'` becomes `'`, a
/// backslash before a raw line feed becomes `\n`, and a leading BOM is dropped. Only text
/// inside a string literal changes, so a valid document comes back unchanged (borrowed).
/// Any other backslash escape is left for `serde_json` to accept or reject.
pub(crate) fn lenient_json_text(text: &str) -> Cow<'_, str> {
    let (text, mut changed) = match text.strip_prefix('\u{feff}') {
        Some(text) => (text, true),
        None => (text, false),
    };
    let mut out = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for value in text.chars() {
        if !in_string {
            if value == '"' {
                in_string = true;
            }
            out.push(value);
            continue;
        }
        if escaped {
            escaped = false;
            match value {
                // Gson's `readEscapeCharacter` returns the quote itself; strict JSON has no
                // such escape, and a bare `'` is the same string.
                '\'' => {
                    changed = true;
                    out.pop();
                    out.push('\'');
                }
                // Gson's `readEscapeCharacter` returns the line feed itself.
                '\n' => {
                    changed = true;
                    out.push('n');
                }
                value => out.push(value),
            }
            continue;
        }
        match value {
            '\\' => {
                escaped = true;
                out.push(value);
            }
            '"' => {
                in_string = false;
                out.push(value);
            }
            value if (value as u32) < 0x20 => {
                changed = true;
                match value {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{0008}' => out.push_str("\\b"),
                    '\u{000C}' => out.push_str("\\f"),
                    value => out.push_str(&format!("\\u{:04x}", value as u32)),
                }
            }
            value => out.push(value),
        }
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

/// One open container while [`refuse_duplicate_keys`] scans.
struct Open {
    /// The keys seen so far, for an object; `None` for an array.
    keys: Option<BTreeSet<String>>,
    /// The last key read in this object (the one whose value is being read).
    last_key: Option<String>,
    /// Whether this container is (inside) the value of the root's `custom` key.
    in_custom: bool,
}

/// Refuse a document that names a key twice in one object, outside the root's `custom`
/// value. Keys compare after their escapes are decoded (`"a"` and `"\u0061"` are the same
/// key).
///
/// Inside `custom`, Fabric builds each object as a map. A repeated key keeps its first
/// position and takes its last value. `serde_json`'s order-preserving map does the same, and
/// a JDK 25 oracle checks it (`tests/fixtures/fabric_custom_value_iterator`). Everywhere
/// else, the V1 parser reads some keys entry by entry (`depends` and the other dependency
/// lists), so one last-wins value would not be what Fabric read.
///
/// Called only on text whose root value `serde_json` already read, so the scan up to the
/// end of that value walks valid JSON; it stops there, as Fabric's reader does. Every byte
/// it matches is ASCII, which never occurs inside a multi-byte UTF-8 sequence.
fn refuse_duplicate_keys(text: &str) -> Result<(), String> {
    let bytes = text.as_bytes();
    let mut open: Vec<Open> = Vec::new();
    let mut expect_key = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            byte @ (b'{' | b'[') => {
                let in_custom = open.last().is_some_and(|parent| {
                    parent.in_custom
                        || (open.len() == 1 && parent.last_key.as_deref() == Some("custom"))
                });
                let object = byte == b'{';
                open.push(Open {
                    keys: object.then(BTreeSet::new),
                    last_key: None,
                    in_custom,
                });
                expect_key = object;
            }
            b'}' | b']' => {
                open.pop();
                if open.is_empty() {
                    return Ok(());
                }
                expect_key = false;
            }
            b',' => expect_key = open.last().is_some_and(|o| o.keys.is_some()),
            b'"' => {
                let start = i;
                i += 1;
                while bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if expect_key {
                    let key: String =
                        serde_json::from_str(&text[start..=i]).map_err(|e| e.to_string())?;
                    if let Some(current) = open.last_mut()
                        && let Some(keys) = current.keys.as_mut()
                    {
                        if !keys.insert(key.clone()) && !current.in_custom {
                            return Err(format!(
                                "key {key:?} appears twice; Fabric reads both and Decaf does not model how"
                            ));
                        }
                        current.last_key = Some(key);
                    }
                    expect_key = false;
                }
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `RealpackOracle json` on the real `fabric-loader-0.20.1.jar` accepted each of these,
    /// with the value shown (`id`, then `description`).
    #[test]
    fn fabric_leniencies_read_as_the_real_loader_reads_them() {
        let accepted: &[(&[u8], &str, &str)] = &[
            (
                b"{\"schemaVersion\":1,\"id\":\"bclib\",\"description\":\"line\nnext\ttab\"}",
                "bclib",
                "line\nnext\ttab",
            ),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"nul\x00bell\x07us\x1f\"}",
                "demo",
                "nul\u{0}bell\u{7}us\u{1f}",
            ),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"del\x7f\"}",
                "demo",
                "del\u{7f}",
            ),
            (
                b"\xef\xbb\xbf{\"schemaVersion\":1,\"id\":\"demo\",\"version\":\"1\",\"description\":\"bom\"}",
                "demo",
                "bom",
            ),
            (
                b"\xef\xbb\xbf{\"$schema\":\"x\",\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"bom\"}",
                "demo",
                "bom",
            ),
            (br#"{"schemaVersion":1,"id":"demo","description":"it\'s"}"#, "demo", "it's"),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"a\\\nb\"}",
                "demo",
                "a\nb",
            ),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"x\"} trailing garbage {",
                "demo",
                "x",
            ),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"x\"}{\"schemaVersion\":1,\"id\":\"other\"}",
                "demo",
                "x",
            ),
            (b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"x\"}\n\n", "demo", "x"),
            (
                b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"\\u0041\\/\"}",
                "demo",
                "A/",
            ),
        ];
        for (bytes, id, description) in accepted {
            let value = fabric_mod_json(bytes)
                .unwrap_or_else(|e| panic!("{}: {e}", String::from_utf8_lossy(bytes)));
            assert_eq!(value["id"], *id, "{}", String::from_utf8_lossy(bytes));
            assert_eq!(
                value["description"],
                *description,
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    /// The oracle rejected each of these; Decaf refuses them too.
    #[test]
    fn what_the_real_loader_rejects_is_refused() {
        let rejected: &[&[u8]] = &[
            b"{\"schemaVersion\":1,\"id\":\"demo\" // comment\n}",
            b"{\"schemaVersion\":1,\"id\":\"demo\" /* comment */}",
            b"{\"schemaVersion\":1,\"id\":\"demo\" # comment\n}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",}",
            b"{'id':'demo'}",
            b"{id:\"demo\"}",
            b"{\"schemaVersion\":1,\"id\":demo}",
            b"{\"schemaVersion\":1,\"id\":\"demo\";\"version\":\"1\"}",
            b"{\"id\"=>\"demo\"}",
            b"{\"id\"=\"demo\"}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\"n\":NaN}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\"n\":01}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\x0c\"n\":1}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\xc2\xa0\"n\":1}",
            b"{\"schemaVersion\":1,\"id\":\"demo\" \"n\":1}",
            b"{\"schemaVersion\":1,\"id\":\"demo\\q\"}",
            b"{\"schemaVersion\":1,\"id\":\"demo\\u12\"}",
            b"{\"schemaVersion\":1,\"id\":}",
            b"{\"schemaVersion\":1,\"id\":\"a\\\rb\"}",
            // A BOM, then a rewind: `schemaVersion` missing, or not the first key.
            b"\xef\xbb\xbf{\"id\":\"demo\",\"description\":\"bom\"}",
            b"\xef\xbb\xbf{\"id\":\"demo\",\"schemaVersion\":1}",
            // A V1 `custom` that is not an object.
            b"{\"schemaVersion\":1,\"id\":\"demo\",\"custom\":[1]}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\"custom\":null}",
            b"{\"id\":\"demo\",\"custom\":\"x\",\"schemaVersion\":1}",
            // A `schemaVersion` that is not a number, or not an integer.
            b"{\"schemaVersion\":\"1\",\"id\":\"demo\"}",
            b"{\"id\":\"demo\",\"schemaVersion\":1.5}",
        ];
        for bytes in rejected {
            assert!(
                fabric_mod_json(bytes).is_err(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    /// Fabric Loader 0.20.1 reads a document with no `schemaVersion` with its V0 parser (other
    /// keys, `custom` ignored). Decaf reads only schema version 1 and refuses V0 rather than
    /// read it as V1; a later version is one Fabric refuses too.
    #[test]
    fn only_schema_version_1_is_read() {
        for bytes in [
            &b"{\"id\":\"demo\",\"version\":\"1\"}"[..],
            b"{\"id\":\"demo\",\"description\":\"v0\",\"custom\":[1]}",
            b"{\"schemaVersion\":0,\"id\":\"demo\",\"version\":\"1\"}",
            b"{\"schemaVersion\":2,\"id\":\"demo\",\"version\":\"1\"}",
        ] {
            assert!(
                fabric_mod_json(bytes).is_err(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert!(
            fabric_mod_json(b"{\"schemaVersion\":1,\"id\":\"demo\",\"version\":\"1\"}").is_ok()
        );
    }

    /// Leniencies Fabric has and Decaf does not model refuse rather than guess.
    #[test]
    fn unmodelled_leniencies_refuse() {
        for bytes in [
            &b"{\"schemaVersion\":1,\"id\":\"a\",\"id\":\"b\"}"[..],
            b"{\"schemaVersion\":1,\"id\":\"a\",\"\\u0069d\":\"b\"}",
            b"{\"schemaVersion\":1,\"id\":\"a\",\"depends\":{\"x\":\"*\",\"x\":\">=2\"}}",
            b"{\"schemaVersion\":1,\"id\":\"demo\",\"description\":\"\xff\"}",
            b"[{\"schemaVersion\":1,\"id\":\"demo\"}]",
        ] {
            assert!(
                fabric_mod_json(bytes).is_err(),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    /// Inside `custom`, Fabric's map keeps a repeated key's first position and last value, as
    /// `serde_json`'s order-preserving map does (JDK 25 oracle:
    /// `tests/fixtures/fabric_custom_value_iterator`).
    #[test]
    fn a_repeated_key_inside_custom_reads_as_fabric_reads_it() {
        let value = fabric_mod_json(
            br#"{"schemaVersion":1,"id":"demo","custom":{"demo:cfg":{"z":1,"alpha":"a","n":{"x":1,"x":2},"alpha":"again"}}}"#,
        )
        .unwrap();
        let cfg = &value["custom"]["demo:cfg"];
        assert_eq!(
            cfg.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["z", "alpha", "n"]
        );
        assert_eq!(cfg["alpha"], "again");
        assert_eq!(cfg["n"]["x"], 2);
        assert!(
            fabric_mod_json(br#"{"schemaVersion":1,"id":"demo","custom":{},"custom":{}}"#).is_err()
        );
        assert!(
            fabric_mod_json(br#"{"schemaVersion":1,"id":"demo","depends":{"a":"*"},"x":{"custom":{"k":1,"k":2}}}"#)
                .is_err()
        );
    }

    #[test]
    fn a_valid_document_is_not_rewritten() {
        assert!(matches!(
            lenient_json_text(r#"{"schemaVersion":1,"id":"demo","description":"a\"b\\c"}"#),
            Cow::Borrowed(_)
        ));
    }
}
