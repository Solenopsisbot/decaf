//! A mod pickaxe's own mining speed, read from its `getDestroySpeed` override after the
//! entrypoints ([`measure`], `decaf.rt.MiningSpeeds`).
//!
//! An override like Advanced Netherite's multiplies the item's speed for blocks it is the correct
//! tool for. Its `ToolMaterial` holds 1.0, so the `minecraft:tool` recorded at registration mines
//! at 1.0, and nothing in Sunrise calls the override. It cannot run while the item registers: the
//! mod registers its config afterwards. So it runs here, on the registered Java object, and the
//! number it answers is kept with the item's declaration (`tool_inputs.rs`), which states the
//! same speeds as tool rules when the content is delivered.
//!
//! While it runs, three game methods are answered for the measurement's own blank stack and
//! state only. A measurement that fails, asks anything else or counts anything is dropped, and
//! the reason is counted: the item then keeps the speed it was declared with.
use super::*;
use horizon_native_java::TOOL_BASE_SPEED;
use std::sync::atomic::AtomicI32;

const RUNTIME: &str = "decaf/rt/MiningSpeeds";
/// The only class [`measure`] reads. `MiningSpeeds` checks its bytes, and its config's.
const PICKAXE: &str = "com/autovw/advancednetherite/common/item/AdvancedPickaxeItem";
const ITEM: &str = "net/minecraft/world/item/Item";

/// The game methods a run may ask, by the number `MiningSpeeds` has for each.
const MEMBERS: [(&str, &str, &str); 3] = [
    (
        ITEM,
        "getDestroySpeed",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/block/state/BlockState;)F",
    ),
    (
        "net/minecraft/world/item/ItemStack",
        "getItem",
        "()Lnet/minecraft/world/item/Item;",
    ),
    (
        ITEM,
        "isCorrectToolForDrops",
        "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/block/state/BlockState;)Z",
    ),
];

/// Whether a measurement runs: every other boxed call of the session reads only this.
static OPEN: AtomicBool = AtomicBool::new(false);
/// The routes of [`MEMBERS`] while one runs.
static ROUTES: [AtomicI32; 3] = [const { AtomicI32::new(-1) }; 3];

/// Closes the window on every way out.
struct Window;

impl Window {
    fn open(routes: [i32; 3]) -> Self {
        for (slot, route) in ROUTES.iter().zip(routes) {
            slot.store(route, Ordering::Release);
        }
        OPEN.store(true, Ordering::Release);
        Self
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Release);
        for slot in &ROUTES {
            slot.store(-1, Ordering::Release);
        }
    }
}

pub(super) fn measuring() -> bool {
    OPEN.load(Ordering::Acquire)
}

/// The answer a running measurement gives the boxed call `id`, or `None` when the call takes its
/// route. No bridge state is borrowed.
pub(super) fn answer<'l>(
    env: &mut JNIEnv<'l>,
    id: jint,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Option<jobject> {
    let member = ROUTES
        .iter()
        .position(|route| route.load(Ordering::Acquire) == id)
        .map_or(-1, |member| member as jint);
    decaf_hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        let answer = env
            .call_static_method(
                RUNTIME,
                "answer",
                "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                &[
                    JValue::Int(member),
                    JValue::Object(recv),
                    JValue::Object(args),
                ],
            )
            .and_then(|value| value.l());
        match answer {
            // The runtime hands back the argument array itself for a call it does not answer.
            Ok(answer) => match env.is_same_object(&answer, args) {
                Ok(true) => None,
                Ok(false) => Some(answer.into_raw()),
                Err(e) => Some(compound_tag_thrown(env, &e)),
            },
            Err(e) => Some(compound_tag_thrown(env, &e)),
        }
    })
}

/// Read the mining speed of every registered pickaxe [`MiningSpeeds`](RUNTIME) knows. Call it on
/// the session's thread, outside any Java call, once every entrypoint has returned and before the
/// counts are reported. `Err` is a session that no longer answers.
pub(crate) fn measure(env: &mut JNIEnv<'_>) -> Result<(), String> {
    let items: Vec<(String, Value)> = try_with(|state| {
        let host = state.backend.host();
        host.registrations()
            .iter()
            .filter(|entry| {
                entry.registry == "minecraft:item"
                    && matches!(&entry.value, Value::Host(h) if h.class() == Some(PICKAXE))
            })
            .map(|entry| (entry.id.clone(), entry.value.clone()))
            .collect()
    })
    .map_err(|fail| format!("{fail:?}"))?;
    for (id, value) in items {
        let result = measure_item(env, &id, &value);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        if let Err(why) = result {
            try_with(|state| {
                state
                    .backend
                    .host()
                    .note_unknown_game_hook(&format!("hotspot: mining speed of {id}: {why}"));
            })
            .map_err(|fail| format!("{fail:?}"))?;
        }
    }
    Ok(())
}

fn measure_item(env: &mut JNIEnv<'_>, id: &str, value: &Value) -> Result<(), String> {
    let (item, routes) = retrying(env, |state, env| {
        if !state.pinned_fabric_surface() {
            return Err(Fail::Refuse("not the pinned Fabric surface".into()));
        }
        let mut routes = [-1; 3];
        for (slot, (owner, name, descriptor)) in routes.iter_mut().zip(MEMBERS) {
            *slot = state
                .routes
                .declared(owner, name, descriptor)
                .ok_or_else(|| Fail::Refuse(format!("no route for {owner}#{name}")))?;
        }
        // The registered object itself: a handle names one Java object.
        let handle = state
            .handles
            .id(value)
            .ok_or_else(|| Fail::Refuse("its Java object has no handle".into()))?;
        let object = state.object_for(env, handle)?;
        if object.is_null() {
            return Err(Fail::Refuse("its Java object is gone".into()));
        }
        let global = env.new_global_ref(&object)?;
        env.delete_local_ref(object)?;
        // As at every answer path: a selected game Mixin may sit in one of these.
        if !state.backend.answers_for(&MEMBERS) {
            return Err(Fail::Refuse("a selected Mixin may change it".into()));
        }
        Ok((global, routes))
    })
    .map_err(|fail| match fail {
        Fail::Refuse(why) => why,
        fail => format!("{fail:?}"),
    })?;
    let before = calls()?;
    let measured = {
        let _window = Window::open(routes);
        env.call_static_method(
            RUNTIME,
            "measure",
            "(Ljava/lang/Object;F)F",
            &[
                JValue::Object(item.as_obj()),
                JValue::Float(TOOL_BASE_SPEED),
            ],
        )
        .and_then(|speed| speed.f())
    };
    let speed = measured.map_err(|_| crate::java_error(env))?;
    if calls()? != before {
        return Err("it reached the game model".into());
    }
    let recorded = try_with(|state| state.backend.host().record_mining_speed(id, speed))
        .map_err(|fail| format!("{fail:?}"))?;
    if recorded {
        Ok(())
    } else {
        Err("its minecraft:tool is not the two rules the speed can be stated in".into())
    }
}

/// The calls the model answered or refused, and the ones it counted.
fn calls() -> Result<(u64, usize), String> {
    try_with(|state| {
        (
            state.backend.host_calls,
            state.backend.host().unknown_host_call_count(),
        )
    })
    .map_err(|fail| format!("{fail:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The member numbers and the class are the ones `decaf.rt.MiningSpeeds` has.
    #[test]
    fn members_match_the_runtime() {
        let source = include_str!("../../java/decaf/rt/MiningSpeeds.java");
        for (number, (constant, name)) in [
            ("GET_DESTROY_SPEED", "getDestroySpeed"),
            ("GET_ITEM", "getItem"),
            ("IS_CORRECT_TOOL", "isCorrectToolForDrops"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(MEMBERS[number].1, name);
            let line = format!("static final int {constant} = {number};");
            assert!(source.contains(&line), "{line}");
        }
        let class = PICKAXE.replace('/', ".");
        let (package, name) = class.split_at("com.autovw.advancednetherite.".len());
        assert!(source.contains(&format!("MOD = \"{package}\"")));
        assert!(source.contains(&format!("PICKAXE = MOD + \"{name}\"")));
    }

    /// Nothing is answered outside a window, and a window closes whichever way it is left.
    #[test]
    fn the_window_closes_on_unwind() {
        assert!(!measuring());
        let unwound = std::panic::catch_unwind(|| {
            let _window = Window::open([4, 5, 6]);
            assert!(measuring());
            panic!("left early");
        });
        assert!(unwound.is_err());
        assert!(!measuring());
        assert!(ROUTES.iter().all(|r| r.load(Ordering::Acquire) == -1));
    }
}
