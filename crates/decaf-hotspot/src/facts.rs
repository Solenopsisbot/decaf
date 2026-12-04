//! Route IDs are positions among the M/F rows emitted with a particular shim jar.

use std::collections::HashMap;

/// One referenced member: a method (`M`) or a field (`F`).
#[derive(Debug, Clone)]
pub struct Member {
    pub field: bool,
    pub is_static: bool,
    pub owner: String,
    pub name: String,
    pub desc: String,
}

/// One shim class.
#[derive(Debug, Clone, Default)]
pub struct Shim {
    pub needs_adapter: bool,
    pub is_enum: bool,
    /// Declared with `ACC_INTERFACE`: a method on it is an interface call.
    pub is_interface: bool,
    /// Enum constants in declaration order (real fields of the generated enum).
    pub constants: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Facts {
    pub members: Vec<Member>,
    pub classes: HashMap<String, Shim>,
}

const ACC_STATIC: u32 = 0x0008;
const ACC_INTERFACE: u32 = 0x0200;
const ACC_ABSTRACT: u32 = 0x0400;
const ACC_ENUM: u32 = 0x4000;

fn flags(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or(0)
}

impl Facts {
    pub fn read(path: &str) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let mut facts = Facts::default();
        let full_surface = text.starts_with("# decaf-shims 1 ");
        for line in text.lines() {
            let p: Vec<&str> = line.split(' ').collect();
            match p.first().copied() {
                Some("C") => {
                    let f = flags(p[1]);
                    facts.classes.insert(
                        p[2].to_owned(),
                        Shim {
                            needs_adapter: f & ACC_INTERFACE != 0
                                || (full_surface && f & ACC_ABSTRACT != 0),
                            is_interface: f & ACC_INTERFACE != 0,
                            is_enum: f & ACC_ENUM != 0 && p[3] == "java/lang/Enum",
                            constants: Vec::new(),
                        },
                    );
                }
                Some(kind @ ("M" | "F")) => facts.members.push(Member {
                    field: kind == "F",
                    is_static: flags(p[1]) & ACC_STATIC != 0,
                    owner: p[2].to_owned(),
                    name: p[3].to_owned(),
                    desc: p[4].to_owned(),
                }),
                Some("E") => {
                    if let Some(shim) = facts.classes.get_mut(p[1]) {
                        shim.constants.push(p[2].to_owned());
                    }
                }
                _ => {}
            }
        }
        Ok(facts)
    }
}

/// A method descriptor's parameter types and return type, as descriptor strings.
pub fn split_method(desc: &str) -> (Vec<String>, String) {
    let bytes = desc.as_bytes();
    let mut at = 1;
    let mut params = Vec::new();
    while at < bytes.len() && bytes[at] != b')' {
        let start = at;
        while bytes[at] == b'[' {
            at += 1;
        }
        if bytes[at] == b'L' {
            while bytes[at] != b';' {
                at += 1;
            }
        }
        at += 1;
        params.push(desc[start..at].to_owned());
    }
    (params, desc[at + 1..].to_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_descriptors() {
        let (p, r) = super::split_method("(I[JLjava/lang/String;[[Lx/Y;Z)Lx/Z;");
        assert_eq!(p, ["I", "[J", "Ljava/lang/String;", "[[Lx/Y;", "Z"]);
        assert_eq!(r, "Lx/Z;");
    }
}
