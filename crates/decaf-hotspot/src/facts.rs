//! Route IDs are positions among the M/F rows emitted with a particular shim jar.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

/// One referenced member, borrowed from [`Facts`]'s compact interned store.
#[derive(Debug, Clone, Copy)]
pub struct MemberRef<'a> {
    pub field: bool,
    pub is_static: bool,
    pub owner: &'a str,
    pub name: &'a str,
    pub desc: &'a str,
    /// Stable ID of `desc` inside [`Facts`]'s string table (`0..facts.string_count()`).
    pub desc_id: u32,
}

const FLAG_FIELD: u8 = 1 << 0;
const FLAG_STATIC: u8 = 1 << 1;

#[derive(Debug, Clone, Copy)]
struct CompactMember {
    owner: u32,
    name: u32,
    desc: u32,
    flags: u8,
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

/// Compact facts table: all member `owner`, `name`, and `desc` strings are interned into one
/// contiguous buffer (`strings` + `offsets`) and each member row is 16 bytes, avoiding ~500k
/// individual heap `String` allocations on H3's full 169k-row surface.
#[derive(Debug, Default)]
pub struct Facts {
    strings: String,
    /// Byte offsets into `strings`: string `id` is `&strings[offsets[id]..offsets[id + 1]]`.
    offsets: Vec<u32>,
    members: Vec<CompactMember>,
    pub classes: HashMap<String, Shim>,
}

const ACC_STATIC: u32 = 0x0008;
const ACC_INTERFACE: u32 = 0x0200;
const ACC_ABSTRACT: u32 = 0x0400;
const ACC_ENUM: u32 = 0x4000;

fn flags(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap_or(0)
}

/// Ephemeral open-addressed interning table used only while [`Facts::read`] parses `facts.txt`.
struct StringPool {
    strings: String,
    offsets: Vec<u32>,
    buckets: Vec<u32>,
}

impl StringPool {
    const EMPTY: u32 = u32::MAX;

    fn new() -> Self {
        let mut offsets = Vec::with_capacity(65_536);
        offsets.push(0);
        Self {
            strings: String::with_capacity(2 * 1024 * 1024),
            offsets,
            buckets: vec![Self::EMPTY; 1 << 16],
        }
    }

    #[inline]
    fn hash(s: &str) -> u64 {
        // 64-bit FNV-1a: fast, deterministic, zero dependencies.
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in s.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^ (h >> 33)
    }

    #[inline]
    fn get(&self, id: u32) -> &str {
        let idx = id as usize;
        let start = self.offsets[idx] as usize;
        let end = self.offsets[idx + 1] as usize;
        &self.strings[start..end]
    }

    #[inline]
    fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    fn grow(&mut self) {
        let new_cap = self.buckets.len() * 2;
        let mask = new_cap - 1;
        let mut new_buckets = vec![Self::EMPTY; new_cap];
        for id in 0..self.len() as u32 {
            let mut slot = (Self::hash(self.get(id)) as usize) & mask;
            while new_buckets[slot] != Self::EMPTY {
                slot = (slot + 1) & mask;
            }
            new_buckets[slot] = id;
        }
        self.buckets = new_buckets;
    }

    fn intern(&mut self, s: &str) -> Result<u32, String> {
        if self.len() * 2 >= self.buckets.len() {
            self.grow();
        }
        let mask = self.buckets.len() - 1;
        let mut slot = (Self::hash(s) as usize) & mask;
        loop {
            let existing = self.buckets[slot];
            if existing == Self::EMPTY {
                let id = u32::try_from(self.len())
                    .map_err(|_| "facts string count exceeds u32".to_owned())?;
                if id == Self::EMPTY {
                    return Err("facts string count exceeds u32".to_owned());
                }
                self.strings.push_str(s);
                let end = u32::try_from(self.strings.len())
                    .map_err(|_| "facts string table exceeds 4 GiB".to_owned())?;
                self.offsets.push(end);
                self.buckets[slot] = id;
                return Ok(id);
            }
            if self.get(existing) == s {
                return Ok(existing);
            }
            slot = (slot + 1) & mask;
        }
    }

    fn into_compact(mut self) -> (String, Vec<u32>) {
        drop(self.buckets);
        self.strings.shrink_to_fit();
        self.offsets.shrink_to_fit();
        (self.strings, self.offsets)
    }
}

impl Facts {
    pub fn read(path: &str) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut pool = StringPool::new();
        let mut members = Vec::new();
        let mut classes = HashMap::new();
        let mut line = String::with_capacity(256);
        let mut first_line = true;
        let mut full_surface = false;

        loop {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .map_err(|e| format!("{path}: {e}"))?;
            if n == 0 {
                break;
            }
            if first_line {
                first_line = false;
                full_surface = line.starts_with("# decaf-shims 1 ");
            }
            let text = line.trim_end_matches(['\r', '\n']);
            let mut parts = text.split(' ');
            match parts.next() {
                Some("C") => {
                    let (Some(flag_text), Some(owner), Some(super_name)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let f = flags(flag_text);
                    classes.insert(
                        owner.to_owned(),
                        Shim {
                            needs_adapter: f & ACC_INTERFACE != 0
                                || (full_surface && f & ACC_ABSTRACT != 0),
                            is_interface: f & ACC_INTERFACE != 0,
                            is_enum: f & ACC_ENUM != 0 && super_name == "java/lang/Enum",
                            constants: Vec::new(),
                        },
                    );
                }
                Some(kind @ ("M" | "F")) => {
                    let (Some(flag_text), Some(owner), Some(name), Some(desc)) =
                        (parts.next(), parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let mut member_flags = 0u8;
                    if kind == "F" {
                        member_flags |= FLAG_FIELD;
                    }
                    if flags(flag_text) & ACC_STATIC != 0 {
                        member_flags |= FLAG_STATIC;
                    }
                    let owner = pool.intern(owner)?;
                    let name = pool.intern(name)?;
                    let desc = pool.intern(desc)?;
                    members.push(CompactMember {
                        owner,
                        name,
                        desc,
                        flags: member_flags,
                    });
                }
                Some("E") => {
                    let (Some(owner), Some(constant)) = (parts.next(), parts.next()) else {
                        continue;
                    };
                    if let Some(shim) = classes.get_mut(owner) {
                        shim.constants.push(constant.to_owned());
                    }
                }
                _ => {}
            }
        }
        members.shrink_to_fit();
        classes.shrink_to_fit();
        let (strings, offsets) = pool.into_compact();
        Ok(Self {
            strings,
            offsets,
            members,
            classes,
        })
    }

    #[inline]
    pub fn member_count(&self) -> usize {
        self.members.len()
    }

    #[inline]
    pub fn string_count(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    #[inline]
    fn string(&self, id: u32) -> &str {
        let idx = id as usize;
        let start = self.offsets[idx] as usize;
        let end = self.offsets[idx + 1] as usize;
        &self.strings[start..end]
    }

    #[inline]
    pub fn member(&self, index: usize) -> MemberRef<'_> {
        let m = self.members[index];
        MemberRef {
            field: m.flags & FLAG_FIELD != 0,
            is_static: m.flags & FLAG_STATIC != 0,
            owner: self.string(m.owner),
            name: self.string(m.name),
            desc: self.string(m.desc),
            desc_id: m.desc,
        }
    }

    pub fn members(&self) -> impl ExactSizeIterator<Item = MemberRef<'_>> + '_ {
        (0..self.members.len()).map(|i| self.member(i))
    }

    /// Append one member row directly (for unit tests constructing small in-memory tables).
    #[cfg(test)]
    pub fn push_member(
        &mut self,
        field: bool,
        is_static: bool,
        owner: &str,
        name: &str,
        desc: &str,
    ) {
        let mut push_str = |s: &str| -> u32 {
            if self.offsets.is_empty() {
                self.offsets.push(0);
            }
            let id = (self.offsets.len() - 1) as u32;
            self.strings.push_str(s);
            self.offsets
                .push(u32::try_from(self.strings.len()).expect("facts string table overflow"));
            id
        };
        let owner = push_str(owner);
        let name = push_str(name);
        let desc = push_str(desc);
        let mut member_flags = 0u8;
        if field {
            member_flags |= FLAG_FIELD;
        }
        if is_static {
            member_flags |= FLAG_STATIC;
        }
        self.members.push(CompactMember {
            owner,
            name,
            desc,
            flags: member_flags,
        });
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

    #[test]
    fn compact_pool_deduplicates_strings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("facts.txt");
        std::fs::write(
            &file,
            "# decaf-shims 1 0000\n\
             C 0x0001 pkg/Foo java/lang/Object\n\
             M 0x0001 pkg/Foo bar ()V\n\
             M 0x0009 pkg/Foo baz ()V\n\
             F 0x0009 pkg/Foo bar I\n",
        )
        .unwrap();
        let facts = super::Facts::read(file.to_str().unwrap()).unwrap();
        assert_eq!(facts.member_count(), 3);
        // Unique strings across all 3 rows: "pkg/Foo", "bar", "()V", "baz", "I" => 5.
        assert_eq!(facts.string_count(), 5);
        assert_eq!(facts.member(0).desc_id, facts.member(1).desc_id);
        assert_eq!(facts.member(2).owner, "pkg/Foo");
        assert!(facts.member(2).field && facts.member(2).is_static);
    }
}
