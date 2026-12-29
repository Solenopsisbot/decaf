//! The SDK supplies parsed arguments but discards the command line. Only the two
//! verified Kiwi callbacks can run with that information. KiwiEval checks the
//! actual lambda, the pinned class and its transformation before calling it.
use super::*;

/// A command whose only context reads are its source and optional expression.
/// Never manufactured from a player-command observation, only by the executor
/// the server called after checking the translated usage's permission.
#[derive(Clone, Debug)]
pub struct EvalRequest {
    expression: Option<String>,
    level: u8,
}

impl EvalRequest {
    /// Check the exact translated grammar and the values the SDK parsed.
    pub fn checked(
        usage: &str,
        literals: &[String],
        expression: Option<&str>,
        level: u8,
    ) -> Result<Self, String> {
        let valid = match expression {
            None => usage == "kiwi eval",
            Some(text) => usage == "kiwi eval <expression:text>" && !text.is_empty(),
        };
        if !valid || literals != ["kiwi", "eval"] {
            return Err("the command needs input this SDK does not preserve".into());
        }
        if !(2..=4).contains(&level) {
            return Err("the source cannot use this command".into());
        }
        Ok(Self {
            expression: expression.map(str::to_owned),
            level,
        })
    }

    /// A single path of vanilla literal nodes, optionally ending in a greedy
    /// string. Reject changes of permission, redirects, forks and ambiguity.
    fn resolve(&self, tree: &CommandTree) -> Result<(Vec<usize>, usize), String> {
        let mut path = vec![0usize];
        let mut required = 0;
        for (depth, word) in ["kiwi", "eval", "expression"]
            .into_iter()
            .take(if self.expression.is_some() { 3 } else { 2 })
            .enumerate()
        {
            let parent = tree
                .nodes
                .get(*path.last().unwrap())
                .ok_or("no command root")?;
            let mut children = parent
                .children
                .iter()
                .copied()
                .filter(|&id| tree.nodes.get(id).is_some_and(|n| n.kind.name() == word));
            let child = children.next().ok_or("missing command path")?;
            if children.next().is_some() || path.contains(&child) {
                return Err("ambiguous command path".into());
            }
            let node = &tree.nodes[child];
            carried(node)?;
            let shape = match &node.kind {
                NodeKind::Literal(_) => depth < 2,
                NodeKind::Argument {
                    kind: ArgumentKind::Greedy,
                    ..
                } => depth == 2 && parent.children.len() == 1,
                _ => false,
            };
            if !shape {
                return Err("wrong command grammar".into());
            }
            if let Some(Requirement::Level(level)) = node.requirement {
                required = required.max(level);
            }
            path.push(child);
        }
        if required != 2 || required > self.level {
            return Err("the command's required level changed".into());
        }
        let node = &tree.nodes[*path.last().unwrap()];
        let Some(Value::Int(index)) = node.command.as_ref() else {
            return Err("no walked command".into());
        };
        if tree
            .nodes
            .iter()
            .filter(|other| other.command == node.command)
            .count()
            != 1
        {
            return Err("ambiguous command node".into());
        }
        Ok((
            path,
            usize::try_from(*index).map_err(|_| "invalid command index")?,
        ))
    }
}

impl JvmCommands {
    /// Run a verified eval callback on the owner thread without supplying any
    /// line text or range. The command source is live only in its CommandScope.
    pub fn run_eval(
        &self,
        env: &mut JNIEnv<'_>,
        source: &JObject<'_>,
        request: &EvalRequest,
    ) -> CommandRan {
        let refusal = |why| CommandRan {
            end: CommandEnd::NotRun(why),
            counted: 0,
        };
        let (path, index) = match request.resolve(&self.tree) {
            Ok(x) => x,
            Err(why) => return refusal(why),
        };
        env.with_local_frame(48, |env| {
            let handler = match self.eval_handler(env, &path, index) {
                Ok(h) => h,
                Err(why) => return Ok(refusal(why)),
            };
            let expression = match &request.expression {
                None => JObject::null(),
                Some(s) => JObject::from(env.new_string(s)?),
            };
            let before = match run_marks() {
                Ok(mark) => mark,
                Err(why) => return Ok(refusal(why)),
            };
            let result = bridge::mod_call(|| {
                env.call_static_method(
                    "decaf/rt/KiwiEval",
                    "run",
                    "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/String;)I",
                    &[
                        JValue::Object(handler),
                        JValue::Object(source),
                        JValue::Object(&expression),
                    ],
                )
            })
            .and_then(|v| v.i());
            let end = match result {
                Ok(result) => CommandEnd::Returned(result),
                Err(error) => thrown(env, &error, before),
            };
            Ok::<_, jni::errors::Error>(settled(end, before))
        })
        .unwrap_or_else(|e| CommandRan {
            end: CommandEnd::Failed(format!("eval: {e}: {}", crate::hotspot::java_error(env))),
            counted: 0,
        })
    }

    fn eval_handler<'a>(
        &'a self,
        env: &mut JNIEnv<'_>,
        path: &[usize],
        index: usize,
    ) -> Result<&'a JObject<'static>, String> {
        let dispatcher = SESSION_DISPATCHER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let (Some(current), Some(original)) = (dispatcher, self.dispatcher.as_ref()) else {
            return Err("no server dispatcher".into());
        };
        if self.nodes.len() != self.tree.nodes.len()
            || !env
                .is_same_object(current.as_obj(), original.as_obj())
                .map_err(|e| e.to_string())?
        {
            return Err("stale command tree".into());
        }
        // Check each edge against Brigadier's actual current children. Only
        // the standard node classes passed the walk.
        let mut node = call_object(
            env,
            current.as_obj(),
            "getRoot",
            "()Lcom/mojang/brigadier/tree/RootCommandNode;",
        )?;
        for &id in path {
            if id != 0 {
                let key = env
                    .new_string(self.tree.nodes[id].kind.name())
                    .map_err(|e| e.to_string())?;
                node = call_with(
                    env,
                    &node,
                    "getChild",
                    "(Ljava/lang/String;)Lcom/mojang/brigadier/tree/CommandNode;",
                    &[JValue::Object(&key)],
                )?;
            }
            if !env
                .is_same_object(&node, self.nodes[id].as_obj())
                .map_err(|e| e.to_string())?
            {
                return Err("changed command path".into());
            }
        }
        let live = call_object(env, &node, "getCommand", "()Lcom/mojang/brigadier/Command;")?;
        let registered = self
            .commands
            .get(index)
            .ok_or("missing registration")?
            .as_obj();
        if !env
            .is_same_object(&live, registered)
            .map_err(|e| e.to_string())?
        {
            return Err("changed command handler".into());
        }
        Ok(registered)
    }
}
