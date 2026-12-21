//! Wave 1220 P9: the host's VoxelShape port against real Minecraft 26.3.
//!
//! `fixtures/voxel_shapes/oracle.txt` is the output of `fixtures/voxel_shapes/ShapeOracle.java`
//! run against the real 26.3 server classes on JDK 25 (see that file for the format; the jar never
//! leaves the machine it ran on, only this output is committed). Every line is replayed here
//! through the host's own entry points (`Host::invoke`, `Host::invoke_instance`,
//! `Host::voxel_shape_or_array`, `Host::get_static`), in order, with the same register numbering,
//! and the host's answer must be the same in every respect the line records: the singleton or
//! fresh object (and which earlier object, by identity), the class, every `forAllBoxes` box in
//! call order and every `toAabbs` box to the bit, and the exception class and message.

use horizon_native_java::{Host, MethodRef, NativeError, StdHost, Value, voxel_shape_view};

const SHAPE: &str = "Lnet/minecraft/world/phys/shapes/VoxelShape;";
const SHAPES: &str = "net/minecraft/world/phys/shapes/Shapes";
const BLOCK: &str = "net/minecraft/world/level/block/Block";
const VOXEL: &str = "net/minecraft/world/phys/shapes/VoxelShape";
const OP: &str = "net/minecraft/world/phys/shapes/BooleanOp";

fn call(owner: &str, name: &str, desc: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
    }
}

fn bits(text: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(text, 16).expect("hex double"))
}

fn doubles(args: &[&str]) -> Vec<Value> {
    args.iter().map(|a| Value::Float(bits(a))).collect()
}

fn hex(v: f64) -> String {
    format!("{:x}", v.to_bits())
}

fn boxes_text(boxes: &[[f64; 6]]) -> String {
    boxes
        .iter()
        .map(|b| {
            format!(
                " {}",
                b.iter().map(|v| hex(*v)).collect::<Vec<_>>().join(",")
            )
        })
        .collect()
}

/// What the line records for an answer, built the same way `ShapeOracle.record` builds it.
fn describe(host: &StdHost, regs: &[Value], answer: &Result<Value, NativeError>) -> String {
    let value = match answer {
        Ok(v) => v.clone(),
        Err(NativeError::UncaughtException { class, message, .. }) => {
            return format!(
                "THROW {} {}",
                class.replace('/', "."),
                message.as_deref().unwrap_or("null")
            );
        }
        Err(other) => return format!("HOST {other:?}"),
    };
    if value == Value::Ref(None) {
        return "NULL".into();
    }
    let Some((class, boxes, aabbs)) = voxel_shape_view(host, &value) else {
        return format!("NOT A SHAPE {value:?}");
    };
    match class.as_str() {
        "EMPTY" | "BLOCK" => class,
        _ => match regs.iter().position(|r| *r == value) {
            Some(k) => format!("SAME {k}"),
            None => format!("NEW {class}{} |{}", boxes_text(&boxes), boxes_text(&aabbs)),
        },
    }
}

#[test]
fn w1220_voxel_shapes_match_real_26_3() {
    let text = include_str!("fixtures/voxel_shapes/oracle.txt");
    let mut host = StdHost::new();
    let mut regs: Vec<Value> = Vec::new();
    let axes = ["X", "Y", "Z"]
        .map(|a| Value::Ref(Some(format!("enum/net/minecraft/core/Direction$Axis/{a}"))));
    let singletons = ["empty", "block"].map(|name| {
        host.invoke(&call(SHAPES, name, &format!("(){SHAPE}")), &[])
            .expect("singleton")
    });
    let mut checked = 0usize;
    for (line_no, line) in text.lines().enumerate() {
        let (step, want) = line.split_once(" => ").expect("step => result");
        let words: Vec<&str> = step.split(' ').collect();
        let reg = |i: &str| match i {
            "null" => Value::Ref(None),
            "EMPTY" => singletons[0].clone(),
            "BLOCK" => singletons[1].clone(),
            _ => regs[i.parse::<usize>().unwrap()].clone(),
        };
        let six = format!("(DDDDDD){SHAPE}");
        let two = format!("({SHAPE}{SHAPE}){SHAPE}");
        let joined = format!("({SHAPE}{SHAPE}L{OP};){SHAPE}");
        let answer: Result<Value, NativeError> = match words[0] {
            "empty" => host.invoke(&call(SHAPES, "empty", &format!("(){SHAPE}")), &[]),
            "block" => host.invoke(&call(SHAPES, "block", &format!("(){SHAPE}")), &[]),
            "box" | "create" => host.invoke(&call(SHAPES, words[0], &six), &doubles(&words[1..])),
            "blockbox" => host.invoke(&call(BLOCK, "box", &six), &doubles(&words[1..])),
            "cube1" => host.invoke(
                &call(BLOCK, "cube", &format!("(D){SHAPE}")),
                &doubles(&words[1..]),
            ),
            "cube3" => host.invoke(
                &call(BLOCK, "cube", &format!("(DDD){SHAPE}")),
                &doubles(&words[1..]),
            ),
            "column3" => host.invoke(
                &call(BLOCK, "column", &format!("(DDD){SHAPE}")),
                &doubles(&words[1..]),
            ),
            "column4" => host.invoke(
                &call(BLOCK, "column", &format!("(DDDD){SHAPE}")),
                &doubles(&words[1..]),
            ),
            "createnull" => host.invoke(
                &call(
                    SHAPES,
                    "create",
                    &format!("(Lnet/minecraft/world/phys/AABB;){SHAPE}"),
                ),
                &[Value::Ref(None)],
            ),
            "or" => host.invoke(&call(SHAPES, "or", &two), &[reg(words[1]), reg(words[2])]),
            "join" | "joinu" => {
                let op = host
                    .get_static(&call(OP, words[3], &format!("L{OP};")))
                    .expect("BooleanOp constant");
                let name = if words[0] == "join" {
                    "join"
                } else {
                    "joinUnoptimized"
                };
                host.invoke(
                    &call(SHAPES, name, &joined),
                    &[reg(words[1]), reg(words[2]), op],
                )
            }
            "orv" => {
                let rest: Vec<Value> = words[2..].iter().map(|w| reg(w)).collect();
                host.voxel_shape_or_array(
                    &call(SHAPES, "or", &format!("({SHAPE}[{SHAPE}){SHAPE}")),
                    &reg(words[1]),
                    &rest,
                )
            }
            "optimize" => host.invoke_instance(
                &call(VOXEL, "optimize", &format!("(){SHAPE}")),
                &reg(words[1]),
                &[],
            ),
            "move" => host.invoke_instance(
                &call(VOXEL, "move", &format!("(DDD){SHAPE}")),
                &reg(words[1]),
                &doubles(&words[2..]),
            ),
            "rotate" => {
                // The mods' loop: for each box of forAllBoxes, acc = Shapes.or(acc, Shapes.box(rotated)).
                let (_, boxes, _) = voxel_shape_view(&host, &reg(words[1])).expect("shape");
                let mut acc = Ok(host
                    .invoke(&call(SHAPES, "empty", &format!("(){SHAPE}")), &[])
                    .unwrap());
                for [x1, y1, z1, x2, y2, z2] in boxes {
                    let part = host.invoke(
                        &call(SHAPES, "box", &six),
                        &[1.0 - z2, y1, x1, 1.0 - z1, y2, x2].map(Value::Float),
                    );
                    acc = match (acc, part) {
                        (Ok(a), Ok(p)) => host.invoke(&call(SHAPES, "or", &two), &[a, p]),
                        (Err(e), _) | (_, Err(e)) => Err(e),
                    };
                }
                acc
            }
            query => {
                let target = reg(words[1]);
                let got = match query {
                    "isEmpty" => {
                        match host.invoke_instance(&call(VOXEL, "isEmpty", "()Z"), &target, &[]) {
                            Ok(Value::Int(b)) => format!("BOOL {}", b != 0),
                            other => format!("{other:?}"),
                        }
                    }
                    "min" | "max" => {
                        let axis = axes[words[2].parse::<usize>().unwrap()].clone();
                        match host.invoke_instance(
                            &call(VOXEL, query, "(Lnet/minecraft/core/Direction$Axis;)D"),
                            &target,
                            &[axis],
                        ) {
                            Ok(Value::Float(v)) => format!("DOUBLE {}", hex(v)),
                            other => format!("{other:?}"),
                        }
                    }
                    "bounds" | "query" => {
                        match host.invoke_instance(
                            &call(VOXEL, "bounds", "()Lnet/minecraft/world/phys/AABB;"),
                            &target,
                            &[],
                        ) {
                            // A host AABB's key is its six fields' bits, comma separated.
                            Ok(Value::Host(aabb)) => format!(
                                "AABB {}",
                                aabb.key()
                                    .split(',')
                                    .map(|b| hex(bits(b)))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ),
                            Ok(other) => format!("{other:?}"),
                            Err(NativeError::UncaughtException { class, message, .. }) => {
                                format!(
                                    "THROW {} {}",
                                    class.replace('/', "."),
                                    message.as_deref().unwrap_or("null")
                                )
                            }
                            Err(e) => format!("{e:?}"),
                        }
                    }
                    "tostring" => match host.invoke_instance(
                        &call(VOXEL, "toString", "()Ljava/lang/String;"),
                        &target,
                        &[],
                    ) {
                        Ok(Value::Ref(Some(s))) => format!("STRING {s}"),
                        other => format!("{other:?}"),
                    },
                    other => panic!("line {}: unknown step {other}", line_no + 1),
                };
                assert_eq!(got, want, "line {}: {step}", line_no + 1);
                checked += 1;
                continue;
            }
        };
        let got = describe(&host, &regs, &answer);
        assert_eq!(got, want, "line {}: {step}", line_no + 1);
        if let Ok(value) = answer {
            regs.push(value);
        }
        checked += 1;
    }
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
    assert!(checked > 1500, "{checked}");
}
