// Compares `charset_codec.rs` with the JDK's output, line by line. See README.md.
//
//   rustc -O --edition 2024 Check.rs -o check
//   ./check enc.txt   (Gen's `enc` output)
//   ./check dec.txt   (Gen's `dec` output)
//   ./check declong.txt, ./check legal.txt   (the `declong` and `legal` outputs)
#[path = "../../../../src/charset_codec.rs"]
#[allow(dead_code)]
mod codec;
use codec::*;
use std::io::{BufRead, BufReader};

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn action(name: &str) -> Action {
    Action::from_name(name).unwrap()
}

fn simple_name(class: &str) -> &str {
    class.rsplit('/').next().unwrap()
}

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let file = BufReader::new(std::fs::File::open(path).unwrap());
    let (mut checked, mut bad) = (0u64, 0u64);
    for line in file.lines() {
        let line = line.unwrap();
        let p: Vec<&str> = line.splitn(6, '|').collect();
        if p[0] == "L" {
            let got = is_legal_replacement(Charset::from_name(p[1]).unwrap(), &unhex(p[2]));
            checked += 1;
            if got.to_string() != p[3] {
                bad += 1;
                if bad <= 20 {
                    println!("{line}\n   got {got}");
                }
            }
            continue;
        }
        let charset = Charset::from_name(p[1]).unwrap();
        let actions = Actions {
            malformed: action(p[2]),
            unmappable: action(p[3]),
        };
        let got = if p[0] == "E" {
            let units: Vec<u16> = p[5]
                .split('|')
                .next()
                .unwrap()
                .split_whitespace()
                .map(|u| u16::from_str_radix(u, 16).unwrap())
                .collect();
            let replacement = if p[4] == "-" {
                charset.default_replacement()
            } else {
                unhex(p[4])
            };
            let coded = encode(charset, &units, actions, &replacement);
            match coded.failure {
                Some(failure) => format!(
                    "EXC {} {} in={}",
                    simple_name(failure.class()),
                    failure.message(),
                    coded.consumed
                ),
                None => {
                    let total = coded.output.len();
                    let cap = if units.is_empty() {
                        0
                    } else {
                        capacity(units.len(), charset.average_bytes_per_char(), total)
                    };
                    let hex: String = coded.output.iter().map(|b| format!("{b:02X}")).collect();
                    format!(
                        "OK {hex} cap={cap} lim={total} pos=0 arr={cap} in={}",
                        units.len()
                    )
                }
            }
        } else {
            let bytes = unhex(&p[5].split('|').next().unwrap().replace(' ', ""));
            let replacement: Vec<u16> = if p[4] == "-" {
                vec![0xfffd]
            } else {
                vec![u16::from_str_radix(p[4], 16).unwrap()]
            };
            let coded = decode(charset, &bytes, actions, &replacement);
            match coded.failure {
                Some(failure) => format!(
                    "EXC {} {} in={}",
                    simple_name(failure.class()),
                    failure.message(),
                    coded.consumed
                ),
                None => {
                    let total = coded.output.len();
                    let cap = if bytes.is_empty() {
                        0
                    } else {
                        capacity(bytes.len(), charset.average_chars_per_byte(), total)
                    };
                    let hex: String = coded.output.iter().map(|u| format!("{u:04X} ")).collect();
                    format!(
                        "OK {hex}cap={cap} lim={total} pos=0 arr={cap} in={}",
                        bytes.len()
                    )
                }
            }
        };
        let want = p[5].split_once('|').unwrap().1;
        checked += 1;
        if got != want {
            bad += 1;
            if bad <= 20 {
                println!("{line}\n   got {got}");
            }
        }
    }
    println!("{checked} checked, {bad} differ");
    std::process::exit(i32::from(bad != 0));
}
