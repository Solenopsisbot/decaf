//! A Fabric pack's commands on HotSpot (H10 in-game round 4).
//!
//! # Registration
//!
//! Vanilla builds one `Commands` per server: a Brigadier `CommandDispatcher` that the
//! constructor fills with vanilla's commands, before Fabric fires `CommandRegistrationCallback`
//! with that dispatcher. On HotSpot the pack's listeners get the session's one real
//! `CommandDispatcher` ([`dispatcher`]): Brigadier is the game's library on the JVM's class path,
//! not a shim. `Commands.literal`/`argument` answer Brigadier's own builders
//! (`bridge::BrigadierBuild`), so every `then`, `executes`, `requires`, `redirect` and
//! `register` a mod chains is Brigadier's own code, and two mods registering the same literal
//! merge exactly as Brigadier merges them (`CommandNode.addChild`).
//!
//! The one difference from vanilla: the dispatcher starts empty, without vanilla's commands.
//! Sunrise merges a usage into a vanilla command on its side (`sunrise_mod_vocab::Command`),
//! but a mod that looks a vanilla node up in the dispatcher (`getRoot().getChild("teleport")`,
//! to redirect to it) finds none. Its listener then fails, or registers without that node;
//! the walk below counts whatever redirect it made.
//!
//! # The walk
//!
//! [`walk`] reads the dispatcher's tree into the [`CommandTree`] the interpreter's model builds
//! (`StdHost::command_tree`), so the mod reads both engines' trees one way:
//!
//! - nodes in Brigadier's own order: the root, then breadth first over each node's children
//!   (`getChildren`, insertion order) and redirect, as `StdHost::command_tree` numbers them;
//! - an argument's type: Brigadier's own (`IntegerArgumentType` and the others, read from the
//!   object), a vanilla factory's (`EntityArgument.player()`, a host value the bridge handed
//!   out, read as the host reads it: `StdHost::command_argument_kind`), or
//!   [`ArgumentKind::Unmodelled`] by its class;
//! - a requirement: none for Brigadier's own `s -> true`, a level for a permission check the
//!   host answered (`brigadier::requirement_of`), and otherwise a predicate the walk counts:
//!   Decaf can't evaluate a mod's own predicate without a `CommandSourceStack` to hand it;
//! - a redirect, its modifier and fork as Brigadier holds them;
//! - a custom `SuggestionProvider`, kept and counted: Sunrise's usages carry no provider.
//!
//! A command's `Command` object is kept ([`JvmCommands::commands`]); the tree names it by its
//! index (`Value::Int`).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use horizon_native_java::Value;
use horizon_native_java::brigadier::{
    ArgumentKind, CommandTree, NodeKind, Requirement, TreeNode, requirement_of,
};
use jni::JNIEnv;
use jni::objects::{GlobalRef, JObject, JObjectArray, JValue};

use crate::bridge;

const DISPATCHER: &str = "com/mojang/brigadier/CommandDispatcher";
const ROOT_NODE: &str = "com/mojang/brigadier/tree/RootCommandNode";
const LITERAL_NODE: &str = "com/mojang/brigadier/tree/LiteralCommandNode";
const ARGUMENT_NODE: &str = "com/mojang/brigadier/tree/ArgumentCommandNode";

/// The session's one dispatcher, made by the first [`dispatcher`] call and dropped by
/// [`forget`] (`Session::close`).
static SESSION_DISPATCHER: Mutex<Option<GlobalRef>> = Mutex::new(None);

/// The session's `CommandDispatcher`, the one every `CommandRegistrationCallback` listener of
/// the pack is handed, as vanilla hands its one `Commands`' dispatcher to all of them.
pub fn dispatcher(env: &mut JNIEnv<'_>) -> Result<GlobalRef, String> {
    let mut slot = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(dispatcher) = slot.as_ref() {
        return Ok(dispatcher.clone());
    }
    let made = env
        .new_object(DISPATCHER, "()V", &[])
        .map_err(|_| java_failure(env, "new CommandDispatcher()"))?;
    let global = env.new_global_ref(&made).map_err(|e| e.to_string())?;
    let _ = env.delete_local_ref(made);
    *slot = Some(global.clone());
    Ok(global)
}

/// The `CommandBuildContext` the session's registration listeners are handed: the first one
/// that crossed, made by the bridge from the host's value, then that same object for every
/// listener after it. Vanilla hands each `CommandRegistrationCallback` listener its one
/// `Commands`' context; the host's model makes a new handle for each listener
/// (`host_brigadier::build_context`, never canonical: a reload makes another), which the bridge
/// can't tell is the object it already handed out.
static SESSION_BUILD_CONTEXT: Mutex<Option<GlobalRef>> = Mutex::new(None);

/// The session's `CommandBuildContext` (see [`SESSION_BUILD_CONTEXT`]): `value` crossed as `ty`
/// the first time, the same object after.
pub fn build_context(env: &mut JNIEnv<'_>, value: Value, ty: &str) -> Result<GlobalRef, String> {
    let mut slot = SESSION_BUILD_CONTEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(context) = slot.as_ref() {
        return Ok(context.clone());
    }
    let crossed = bridge::java_for_or_why(env, value, ty)?;
    *slot = Some(crossed.clone());
    Ok(crossed)
}

/// Drop the session's dispatcher and context: its tree and every object a mod's commands hold.
pub fn forget() {
    SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    SESSION_BUILD_CONTEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
}

/// The pack's commands, read from the dispatcher (see the module docs).
#[derive(Default)]
pub struct JvmCommands {
    /// The tree, node 0 the root, in Brigadier's order. A node's `command` is
    /// `Value::Int(index)` into [`Self::commands`]; a counted predicate is
    /// `Requirement::Predicate(Value::Ref(Some(class)))`.
    pub tree: CommandTree,
    /// Each node's `Command` object, by the index its node names.
    pub commands: Vec<GlobalRef>,
    /// What the tree holds that Decaf can't carry to Sunrise as vanilla would, by kind: a
    /// predicate it can't evaluate, a custom suggestion provider, a mod's own `CommandNode`
    /// subclass, an argument type it doesn't model.
    pub gaps: BTreeMap<String, usize>,
}

impl JvmCommands {
    fn gap(&mut self, what: String) {
        *self.gaps.entry(what).or_default() += 1;
    }
}

/// Read the session dispatcher's tree (see the module docs). The bridge must be active on this
/// thread: an argument type or requirement the bridge handed out is read as its host value.
/// Empty when no listener asked for the dispatcher.
pub fn walk(env: &mut JNIEnv<'_>) -> Result<JvmCommands, String> {
    let Some(dispatcher) = SESSION_DISPATCHER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    else {
        return Ok(JvmCommands::default());
    };
    let mut walk = Walk::default();
    let root = call_object(
        env,
        dispatcher.as_obj(),
        "getRoot",
        "()Lcom/mojang/brigadier/tree/RootCommandNode;",
    )?;
    walk.id_of(env, &root)?;
    let mut at = 0;
    while at < walk.order.len() {
        let node = walk.order[at].clone();
        // One frame per node: a large tree makes many local references.
        env.push_local_frame(64).map_err(|e| e.to_string())?;
        let read = walk.node(env, node.as_obj());
        // SAFETY: no local reference made inside the frame is used after it is popped.
        unsafe { env.pop_local_frame(&JObject::null()) }.map_err(|e| e.to_string())?;
        walk.out.tree.nodes.push(read?);
        at += 1;
    }
    Ok(walk.out)
}

#[derive(Default)]
struct Walk {
    /// Every node met, in the order they are numbered.
    order: Vec<GlobalRef>,
    /// `System.identityHashCode` → the node ids with that hash, to find a node met before.
    by_hash: HashMap<i32, Vec<usize>>,
    out: JvmCommands,
}

impl Walk {
    /// The id of `node`, numbering it when it is new.
    fn id_of(&mut self, env: &mut JNIEnv<'_>, node: &JObject<'_>) -> Result<usize, String> {
        let hash = env
            .call_static_method(
                "java/lang/System",
                "identityHashCode",
                "(Ljava/lang/Object;)I",
                &[JValue::Object(node)],
            )
            .and_then(|v| v.i())
            .map_err(|_| java_failure(env, "System.identityHashCode"))?;
        for &id in self
            .by_hash
            .get(&hash)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if env
                .is_same_object(self.order[id].as_obj(), node)
                .map_err(|e| e.to_string())?
            {
                return Ok(id);
            }
        }
        let id = self.order.len();
        self.order
            .push(env.new_global_ref(node).map_err(|e| e.to_string())?);
        self.by_hash.entry(hash).or_default().push(id);
        Ok(id)
    }

    /// One node as the tree holds it, numbering its children and redirect.
    fn node(&mut self, env: &mut JNIEnv<'_>, node: &JObject<'_>) -> Result<TreeNode, String> {
        let kind = if is(env, node, ROOT_NODE)? {
            NodeKind::Root
        } else if is(env, node, LITERAL_NODE)? {
            NodeKind::Literal(call_string(env, node, "getLiteral")?)
        } else if is(env, node, ARGUMENT_NODE)? {
            let name = call_string(env, node, "getName")?;
            let ty = call_object(
                env,
                node,
                "getType",
                "()Lcom/mojang/brigadier/arguments/ArgumentType;",
            )?;
            let kind = self.argument_kind(env, &ty)?;
            NodeKind::Argument { name, kind }
        } else {
            // A mod's own `CommandNode` subclass: Sunrise's usages can't hold it. Its name and
            // children are still read, as a literal of its name, and the node is counted.
            let class = class_name(env, node)?;
            self.out
                .gap(format!("a command node of the mod's own class {class}"));
            NodeKind::Literal(call_string(env, node, "getName")?)
        };
        let mut children = Vec::new();
        let collection = call_object(env, node, "getChildren", "()Ljava/util/Collection;")?;
        let array: JObjectArray<'_> =
            call_object(env, &collection, "toArray", "()[Ljava/lang/Object;")?.into();
        let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
        for index in 0..length {
            let child = env
                .get_object_array_element(&array, index)
                .map_err(|e| e.to_string())?;
            children.push(self.id_of(env, &child)?);
            let _ = env.delete_local_ref(child);
        }
        let command = call_object(env, node, "getCommand", "()Lcom/mojang/brigadier/Command;")?;
        let command = if command.is_null() {
            None
        } else {
            let index = self.out.commands.len();
            self.out
                .commands
                .push(env.new_global_ref(&command).map_err(|e| e.to_string())?);
            Some(Value::Int(i32::try_from(index).map_err(|e| e.to_string())?))
        };
        let requirement = self.requirement(env, node)?;
        let target = call_object(
            env,
            node,
            "getRedirect",
            "()Lcom/mojang/brigadier/tree/CommandNode;",
        )?;
        let redirect = if target.is_null() {
            None
        } else {
            Some(self.id_of(env, &target)?)
        };
        // The root's modifier is Brigadier's own (`RootCommandNode`: the source unchanged); a
        // redirect of the mod's has one only through `fork`/`forward`.
        let modifier = !matches!(kind, NodeKind::Root)
            && !call_object(
                env,
                node,
                "getRedirectModifier",
                "()Lcom/mojang/brigadier/RedirectModifier;",
            )?
            .is_null();
        let fork = env
            .call_method(node, "isFork", "()Z", &[])
            .and_then(|v| v.z())
            .map_err(|_| java_failure(env, "CommandNode.isFork"))?;
        let suggests = if matches!(kind, NodeKind::Argument { .. }) {
            let provider = call_object(
                env,
                node,
                "getCustomSuggestions",
                "()Lcom/mojang/brigadier/suggestion/SuggestionProvider;",
            )?;
            if provider.is_null() {
                None
            } else {
                // Sunrise's usages carry no provider: the argument completes as its kind does.
                let class = class_name(env, &provider)?;
                self.out.gap(format!(
                    "a custom SuggestionProvider ({})",
                    lambda_owner(&class)
                ));
                Some(Value::Ref(Some(class)))
            }
        } else {
            None
        };
        Ok(TreeNode {
            kind,
            children,
            command,
            requirement,
            redirect,
            modifier,
            fork,
            suggests,
        })
    }

    /// A node's `requires` predicate (see the module docs).
    fn requirement(
        &mut self,
        env: &mut JNIEnv<'_>,
        node: &JObject<'_>,
    ) -> Result<Option<Requirement>, String> {
        let predicate = call_object(
            env,
            node,
            "getRequirement",
            "()Ljava/util/function/Predicate;",
        )?;
        if predicate.is_null() {
            return Ok(None);
        }
        let class = class_name(env, &predicate)?;
        // Brigadier's own `s -> true` (`ArgumentBuilder`'s default, `RootCommandNode`'s).
        if class.starts_with("com.mojang.brigadier.") {
            return Ok(None);
        }
        if let Some(value) = bridge::linked_value(env, &predicate)?
            && let Requirement::Level(level) = requirement_of(&value)
        {
            return Ok(Some(Requirement::Level(level)));
        }
        self.out.gap(format!(
            "a requires predicate Decaf can't evaluate ({})",
            lambda_owner(&class)
        ));
        Ok(Some(Requirement::Predicate(Value::Ref(Some(class)))))
    }

    /// An argument node's type (see the module docs).
    fn argument_kind(
        &mut self,
        env: &mut JNIEnv<'_>,
        ty: &JObject<'_>,
    ) -> Result<ArgumentKind, String> {
        if ty.is_null() {
            self.out.gap("an argument node with no type".into());
            return Ok(ArgumentKind::Unmodelled("null".into()));
        }
        let class = class_name(env, ty)?;
        let int = |env: &mut JNIEnv<'_>, name: &str| {
            env.call_method(ty, name, "()I", &[])
                .and_then(|v| v.i())
                .map_err(|_| java_failure(env, name))
        };
        let kind = match class.as_str() {
            "com.mojang.brigadier.arguments.BoolArgumentType" => ArgumentKind::Bool,
            "com.mojang.brigadier.arguments.IntegerArgumentType" => ArgumentKind::Integer {
                min: int(env, "getMinimum")?,
                max: int(env, "getMaximum")?,
            },
            "com.mojang.brigadier.arguments.LongArgumentType" => {
                let mut long = |name: &str| {
                    env.call_method(ty, name, "()J", &[])
                        .and_then(|v| v.j())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (long("getMinimum"), long("getMaximum"));
                ArgumentKind::Long {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.FloatArgumentType" => {
                let mut float = |name: &str| {
                    env.call_method(ty, name, "()F", &[])
                        .and_then(|v| v.f())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (float("getMinimum"), float("getMaximum"));
                ArgumentKind::Float {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.DoubleArgumentType" => {
                let mut double = |name: &str| {
                    env.call_method(ty, name, "()D", &[])
                        .and_then(|v| v.d())
                        .map_err(|_| name.to_owned())
                };
                let (min, max) = (double("getMinimum"), double("getMaximum"));
                ArgumentKind::Double {
                    min: min.map_err(|name| java_failure(env, &name))?,
                    max: max.map_err(|name| java_failure(env, &name))?,
                }
            }
            "com.mojang.brigadier.arguments.StringArgumentType" => {
                let string_type = call_object(
                    env,
                    ty,
                    "getType",
                    "()Lcom/mojang/brigadier/arguments/StringArgumentType$StringType;",
                )?;
                match call_string(env, &string_type, "name")?.as_str() {
                    "SINGLE_WORD" => ArgumentKind::Word,
                    "QUOTABLE_PHRASE" => ArgumentKind::Quoted,
                    "GREEDY_PHRASE" => ArgumentKind::Greedy,
                    other => ArgumentKind::Unmodelled(format!("StringArgumentType {other}")),
                }
            }
            _ => match bridge::linked_value(env, ty)? {
                Some(value) => {
                    bridge::try_with(|state| state.backend.host().command_argument_kind(&value))
                        .map_err(|fail| format!("{fail:?}"))?
                }
                None => ArgumentKind::Unmodelled(class.replace('.', "/")),
            },
        };
        if let ArgumentKind::Unmodelled(what) = &kind {
            self.out
                .gap(format!("an argument type Decaf doesn't model ({what})"));
        }
        Ok(kind)
    }
}

/// Whether `object` is an instance of `class`.
fn is(env: &mut JNIEnv<'_>, object: &JObject<'_>, class: &str) -> Result<bool, String> {
    env.is_instance_of(object, class)
        .map_err(|_| java_failure(env, class))
}

/// `object.name()`, a `String` (null reads as empty).
fn call_string(env: &mut JNIEnv<'_>, object: &JObject<'_>, name: &str) -> Result<String, String> {
    let text = call_object(env, object, name, "()Ljava/lang/String;")?;
    if text.is_null() {
        return Ok(String::new());
    }
    let read: String = env
        .get_string((&text).into())
        .map_err(|e| e.to_string())?
        .into();
    let _ = env.delete_local_ref(text);
    Ok(read)
}

/// `object.name()`, an object.
fn call_object<'l>(
    env: &mut JNIEnv<'l>,
    object: &JObject<'_>,
    name: &str,
    descriptor: &str,
) -> Result<JObject<'l>, String> {
    env.call_method(object, name, descriptor, &[])
        .and_then(|v| v.l())
        .map_err(|_| java_failure(env, name))
}

/// `object.getClass().getName()`.
fn class_name(env: &mut JNIEnv<'_>, object: &JObject<'_>) -> Result<String, String> {
    let class = call_object(env, object, "getClass", "()Ljava/lang/Class;")?;
    call_string(env, &class, "getName")
}

/// A lambda's class up to `$$Lambda` (its address changes from run to run), or the whole name.
fn lambda_owner(class: &str) -> &str {
    match class.find("$$Lambda") {
        Some(at) => &class[..at + "$$Lambda".len()],
        None => class,
    }
}

/// The Java exception a call left pending, cleared, as the walk's failure.
fn java_failure(env: &mut JNIEnv<'_>, what: &str) -> String {
    format!("{what}: {}", crate::java_error(env))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lambda_is_named_by_its_owner() {
        assert_eq!(
            lambda_owner("a.B$$Lambda/0x00007f3c1c4a2b10"),
            "a.B$$Lambda"
        );
        assert_eq!(lambda_owner("a.B$Provider"), "a.B$Provider");
    }
}
