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
            end: CommandEnd::Failed(format!("eval: {e}: {}", crate::java_error(env))),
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

#[cfg(test)]
mod tests {
    use super::*;
    fn node(kind: NodeKind, child: Option<usize>, command: Option<i32>) -> TreeNode {
        TreeNode {
            kind,
            children: child.into_iter().collect(),
            command: command.map(Value::Int),
            requirement: None,
            redirect: None,
            modifier: false,
            fork: false,
            suggests: None,
        }
    }
    #[test]
    fn eval_needs_its_own_grammar_and_permission() {
        let literals = vec!["kiwi".to_string(), "eval".to_string()];
        let text = "kiwi eval <expression:text>";
        let make = |level| EvalRequest::checked(text, &literals, Some(" t  +  1 "), level);
        assert!(make(1).is_err());
        assert!(make(5).is_err());
        assert!(EvalRequest::checked("kiwi eval", &literals, Some("x"), 2).is_err());
        assert!(EvalRequest::checked(text, &literals, None, 2).is_err());
        assert!(EvalRequest::checked(text, &literals, Some(""), 2).is_err());
        assert!(EvalRequest::checked(text, &[], Some("x"), 2).is_err());
        let req = make(2).unwrap();
        let mut tree = CommandTree {
            nodes: vec![
                node(NodeKind::Root, Some(1), None),
                node(NodeKind::Literal("kiwi".into()), Some(2), None),
                node(NodeKind::Literal("eval".into()), Some(3), Some(7)),
                node(
                    NodeKind::Argument {
                        name: "expression".into(),
                        kind: ArgumentKind::Greedy,
                    },
                    None,
                    Some(23),
                ),
            ],
        };
        assert!(req.resolve(&tree).is_err());
        tree.nodes[2].requirement = Some(Requirement::Level(2));
        assert_eq!(req.expression.as_deref(), Some(" t  +  1 "));
        assert_eq!(req.resolve(&tree).unwrap(), (vec![0, 1, 2, 3], 23));
        assert_eq!(
            EvalRequest::checked("kiwi eval", &literals, None, 3)
                .unwrap()
                .resolve(&tree)
                .unwrap()
                .1,
            7
        );
        for change in 0..6 {
            let mut changed = tree.clone();
            match change {
                0 => changed.nodes[2].redirect = Some(1),
                1 => changed.nodes[2].fork = true,
                2 => changed.nodes[1].requirement = Some(Requirement::Predicate(Value::Int(0))),
                3 => changed.nodes[3].command = Some(Value::Int(7)),
                4 => changed.nodes[2].children.push(3),
                _ => {
                    changed.nodes[3].kind = NodeKind::Argument {
                        name: "expression".into(),
                        kind: ArgumentKind::Quoted,
                    }
                }
            }
            assert!(req.resolve(&changed).is_err());
        }
    }
}
