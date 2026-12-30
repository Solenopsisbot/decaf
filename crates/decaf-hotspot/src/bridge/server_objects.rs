//! These handles name objects, never snapshots of their contents. In particular,
//! an operator entry cannot be inferred from the player's command permission.
use super::{HostKind, HostRef};

pub(super) const OPS: &str = "net/minecraft/server/players/ServerOpList";
pub(super) const RESOURCE_MANAGER: &str =
    "net/minecraft/server/packs/resources/MultiPackResourceManager";
pub(super) const SCOREBOARD: &str = "net/minecraft/server/ServerScoreboard";
pub(super) const PLAY_LISTENER: &str = "net/minecraft/server/network/ServerGamePacketListenerImpl";
pub(super) const LEVEL_RESOURCE: &str = "net/minecraft/world/level/storage/LevelResource";
/// A player life's `Player.abilities` (`horizon_native_java` `facade_abilities.rs`): 26.3's
/// `private final` field, so one object per `ServerPlayer`.
pub(super) const ABILITIES: &str = "net/minecraft/world/entity/player/Abilities";

pub(super) fn is_root(handle: &HostRef) -> bool {
    handle.kind() == HostKind::GameValue && handle.key() == "level-resource/."
}

pub(super) fn owned_class(key: &str) -> Option<&'static str> {
    match key {
        "game/server-owned/ops" => Some(OPS),
        "game/server-owned/resource-manager" => Some(RESOURCE_MANAGER),
        "game/server-owned/scoreboard" => Some(SCOREBOARD),
        _ if key.starts_with("game/server-owned/abilities/") => abilities_key(key),
        _ => {
            let (uuid, session) = key
                .strip_prefix("game/server-owned/play/")?
                .split_once('/')?;
            let id = u128::from_str_radix(uuid, 16).ok()?;
            let login = session.parse::<u32>().ok()?;
            (login != 0 && uuid == format!("{id:032x}") && session == login.to_string())
                .then_some(PLAY_LISTENER)
        }
    }
}

/// `game/server-owned/abilities/<uuid>/<session>.<life>`, spelled exactly as the host spells it
/// (a lower-case 32-digit UUID, a login of 1 or more, a life): one player life's `Abilities`.
/// Any other spelling names no object.
fn abilities_key(key: &str) -> Option<&'static str> {
    let (uuid, life) = key
        .strip_prefix("game/server-owned/abilities/")?
        .split_once('/')?;
    let id = u128::from_str_radix(uuid, 16).ok()?;
    let (session, generation) = life.split_once('.')?;
    let login = session.parse::<u32>().ok()?;
    let born = generation.parse::<u32>().ok()?;
    (login != 0 && uuid == format!("{id:032x}") && life == format!("{login}.{born}"))
        .then_some(ABILITIES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Facts, State, install, retrying, scope, with};
    use crate::vm::{Vm, VmConfig};
    use horizon_native_java::events::{
        EventContext, EventFacade, EventFiring, FacadeAbilities, FacadePlayer, GameEvent,
    };
    use horizon_native_java::{Host, MethodRef, StdHost, Value};
    use std::process::Command;

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn firing(session: u32, life: u32) -> EventFiring {
        let facade = EventFacade {
            players: vec![FacadePlayer {
                uuid: 42,
                name: "Alex".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session,
                life,
            }],
            ..EventFacade::default()
        };
        EventFiring::new(
            GameEvent::ServerStarted,
            facade.into(),
            EventContext::default(),
        )
    }

    /// [`firing`] with the player's abilities read for it: creative mode's flags as 26.3's
    /// `GameType.updatePlayerAbilities` sets them, flying, and vanilla's default speeds.
    fn firing_with_abilities(session: u32, life: u32, instabuild: bool) -> EventFiring {
        let mut event = firing(session, life);
        std::sync::Arc::make_mut(&mut event.facade)
            .player_abilities
            .insert(
                42,
                FacadeAbilities {
                    invulnerable: instabuild,
                    flying: instabuild,
                    mayfly: instabuild,
                    instabuild,
                    may_build: true,
                    flying_speed: 0.05,
                    walking_speed: 0.1,
                },
            );
        event
    }

    fn get_abilities() -> MethodRef {
        member(
            "net/minecraft/world/entity/player/Player",
            "getAbilities",
            &format!("()L{ABILITIES};"),
        )
    }

    fn player(session: u32, life: u32) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{:032x}/{session}.{life}/7", 42),
        ))
    }

    fn connection() -> MethodRef {
        member(
            "net/minecraft/server/level/ServerPlayer",
            "connection",
            &format!("L{PLAY_LISTENER};"),
        )
    }

    #[test]
    fn listener_follows_respawn_but_never_another_login() {
        let mut host = StdHost::with_counted_history();
        host.start_server_views();
        host.set_game_event_firing(Some(firing(1, 0)));
        let first = host.get_field(&player(1, 0), &connection()).unwrap();
        assert!(
            matches!(&first,Value::Host(h) if h.canonical() && owned_class(h.key()) == Some(PLAY_LISTENER))
        );
        let current = member(
            PLAY_LISTENER,
            "player",
            "Lnet/minecraft/server/level/ServerPlayer;",
        );
        let get_player = member(
            PLAY_LISTENER,
            "getPlayer",
            "()Lnet/minecraft/server/level/ServerPlayer;",
        );
        host.set_game_event_firing(Some(firing(1, 1)));
        assert_eq!(first, host.get_field(&player(1, 1), &connection()).unwrap());
        assert_eq!(host.get_field(&first, &current).unwrap(), player(1, 1));
        assert_eq!(
            host.invoke_instance(&get_player, &first, &[]).unwrap(),
            player(1, 1)
        );
        host.set_game_event_firing(Some(firing(2, 0)));
        let next = host.get_field(&player(2, 0), &connection()).unwrap();
        assert_ne!(first, next);
        assert_ne!(host.get_field(&first, &current).ok(), Some(player(2, 0)));
        assert_ne!(
            host.invoke_instance(&get_player, &first, &[]).ok(),
            Some(player(2, 0))
        );
        assert_ne!(
            host.get_field(&player(1, 1), &connection()).ok(),
            Some(next)
        );
        host.start_server_views();
        assert!(host.stale_server(&first));
    }

    /// 26.3 (javap -c -p): `Player.getAbilities()` is `getfield abilities` of a `private final`
    /// field, and `PlayerList.respawn` builds a new `ServerPlayer`. So one object per player
    /// life, whose public fields read the live values.
    #[test]
    fn abilities_are_one_object_per_life_and_read_each_firing() {
        let mut host = StdHost::with_counted_history();
        host.start_server_views();
        let instabuild = member(ABILITIES, "instabuild", "Z");
        host.set_game_event_firing(Some(firing_with_abilities(1, 0, true)));
        let first = host
            .invoke_instance(&get_abilities(), &player(1, 0), &[])
            .unwrap();
        assert!(
            matches!(&first, Value::Host(h) if h.canonical() && owned_class(h.key()) == Some(ABILITIES))
        );
        assert_eq!(
            host.invoke_instance(&get_abilities(), &player(1, 0), &[])
                .unwrap(),
            first
        );
        assert_eq!(host.get_field(&first, &instabuild).unwrap(), Value::Int(1));
        assert_eq!(
            host.invoke_instance(&member(ABILITIES, "getFlyingSpeed", "()F"), &first, &[])
                .unwrap(),
            Value::Float(f64::from(0.05f32))
        );
        // The next firing reads the same object's new values (a game mode change).
        host.set_game_event_firing(Some(firing_with_abilities(1, 0, false)));
        assert_eq!(host.get_field(&first, &instabuild).unwrap(), Value::Int(0));
        // A firing that read no abilities refuses both the getter and the read (counted), and
        // never answers survival mode's defaults.
        host.set_game_event_firing(Some(firing(1, 0)));
        assert!(
            host.invoke_instance(&get_abilities(), &player(1, 0), &[])
                .is_err()
        );
        assert!(host.get_field(&first, &instabuild).is_err());
        // A respawn: a new object, and the old one no longer reads.
        host.set_game_event_firing(Some(firing_with_abilities(1, 1, true)));
        let next = host
            .invoke_instance(&get_abilities(), &player(1, 1), &[])
            .unwrap();
        assert_ne!(first, next);
        assert!(host.get_field(&first, &instabuild).is_err());
        assert_eq!(host.get_field(&next, &instabuild).unwrap(), Value::Int(1));
        // The old life's player handle never reaches the new life's object.
        assert!(
            host.invoke_instance(&get_abilities(), &player(1, 0), &[])
                .is_err()
        );
        // The next server: the object is stale and its reads refuse.
        host.start_server_views();
        assert!(host.stale_server(&next));
        assert!(host.get_field(&next, &instabuild).is_err());
    }

    #[test]
    fn a_login_requires_its_own_channel_advertisement() {
        let mut host = StdHost::with_counted_history();
        host.start_server_views();
        host.set_game_event_firing(Some(firing(1, 0)));
        let listener = host.get_field(&player(1, 0), &connection()).unwrap();
        let send = member(
            "net/fabricmc/fabric/api/networking/v1/ServerPlayNetworking",
            "canSend",
            "(Lnet/minecraft/server/network/ServerGamePacketListenerImpl;Lnet/minecraft/resources/Identifier;)Z",
        );
        let ask = |host: &mut StdHost, channel| {
            host.invoke(
                &send,
                &[
                    listener.clone(),
                    Value::Host(HostRef::new(HostKind::Identifier, channel)),
                ],
            )
        };
        assert!(ask(&mut host, "test:sync").is_err());
        for session in [1, 2] {
            let mut event = firing(session, 0);
            let facade = std::sync::Arc::make_mut(&mut event.facade);
            std::sync::Arc::make_mut(&mut facade.server)
                .client_channels
                .insert(42, ["test:sync".into()].into());
            host.set_game_event_firing(Some(event));
            if session == 1 {
                assert_eq!(ask(&mut host, "test:sync").unwrap(), Value::Int(1));
                assert_eq!(ask(&mut host, "test:other").unwrap(), Value::Int(0));
            } else {
                assert!(ask(&mut host, "test:sync").is_err());
            }
        }
    }

    /// The call Forge Config API Port's end tick makes: a play listener and a payload type.
    /// Unknown until the game's read of that connection arrives; then the read decides, and a
    /// false for a channel the pack's own client half receives on is counted, once per ask.
    #[test]
    fn can_send_reads_the_connection_and_records_an_unannounced_receiver() {
        const NETWORKING: &str = "net/fabricmc/fabric/api/networking/v1/ServerPlayNetworking";
        let send = member(
            NETWORKING,
            "canSend",
            "(Lnet/minecraft/server/network/ServerGamePacketListenerImpl;Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload$Type;)Z",
        );
        let of = |marker: &str| Value::Ref(Some(marker.into()));
        let mut host = StdHost::with_counted_history()
            .with_packet_type("config-file-type", "forgeconfigapiport:config_file");
        host.start_server_views();
        host.set_game_event_firing(Some(firing(1, 0)));
        let listener = host.get_field(&player(1, 0), &connection()).unwrap();
        let ask =
            |host: &mut StdHost, marker: &str| host.invoke(&send, &[listener.clone(), of(marker)]);
        let announced = |session: u32, channels: &[&str]| {
            let mut event = firing(session, 0);
            let facade = std::sync::Arc::make_mut(&mut event.facade);
            std::sync::Arc::make_mut(&mut facade.server)
                .client_channels
                .insert(42, channels.iter().map(|id| (*id).to_owned()).collect());
            Some(event)
        };
        let recorded = |host: &StdHost| {
            host.unknown_host_calls()
                .into_iter()
                .filter(|(key, _)| key.contains("canSend(forgeconfigapiport:config_file) is false"))
                .map(|(_, count)| count)
                .sum::<usize>()
        };

        // Unknown: the game gave no read of this connection.
        assert!(ask(&mut host, "config-file-type").is_err());

        // Negative: the connection announced nothing. No receiver, so nothing to record.
        host.set_game_event_firing(announced(1, &[]));
        assert_eq!(ask(&mut host, "config-file-type").unwrap(), Value::Int(0));
        assert_eq!(recorded(&host), 0);
        // A type whose id was never recorded names no channel.
        assert!(ask(&mut host, "unrecorded-type").is_err());

        // A server receiver is not what a client announces; a client one is.
        for (owner, records) in [
            (NETWORKING, 0),
            (
                "net/fabricmc/fabric/api/client/networking/v1/ClientPlayNetworking",
                1,
            ),
        ] {
            host.invoke(
                &member(
                    owner,
                    "registerGlobalReceiver",
                    "(Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload$Type;Ljava/lang/Object;)Z",
                ),
                &[of("config-file-type"), of("handler")],
            )
            .unwrap();
            assert_eq!(ask(&mut host, "config-file-type").unwrap(), Value::Int(0));
            assert_eq!(recorded(&host), records, "{owner}");
        }

        // Positive: announced on this connection. A registered receiver alone never says so.
        host.set_game_event_firing(announced(1, &["forgeconfigapiport:config_file"]));
        assert_eq!(ask(&mut host, "config-file-type").unwrap(), Value::Int(1));
        assert_eq!(recorded(&host), 1);

        // The next login's read says nothing about this listener.
        host.set_game_event_firing(announced(2, &[]));
        assert!(ask(&mut host, "config-file-type").is_err());
        assert_eq!(recorded(&host), 1);
    }

    #[test]
    fn server_fields_are_scoped_even_when_stop_is_missed() {
        // javap 26.3. Both getters return a final field constructed once by
        // their receiver. No proof of list membership follows from that.
        for (key, owner, name, class) in [
            (
                "game/player-list",
                "net/minecraft/server/players/PlayerList",
                "getOps",
                OPS,
            ),
            (
                "game/server",
                "net/minecraft/server/MinecraftServer",
                "getScoreboard",
                SCOREBOARD,
            ),
        ] {
            let mut host = StdHost::with_counted_history();
            let r = member(owner, name, &format!("()L{class};"));
            let receiver = Value::Host(HostRef::new(HostKind::GameSingleton, key));
            host.start_server_views();
            let receiver = host.scope_server_level(receiver);
            let result = host.invoke_instance(&r, &receiver, &[]);
            assert!(result.is_ok(), "missing {name}: {result:?}");
            let first = result.unwrap();
            assert!(
                matches!(&first,Value::Host(h) if h.canonical() && owned_class(h.key())==Some(class))
            );
            host.begin_server_stopped(None);
            assert_eq!(host.invoke_instance(&r, &receiver, &[]).unwrap(), first);
            host.start_server_views();
            assert!(host.stale_server(&first));
            assert_ne!(host.invoke_instance(&r, &receiver, &[]).ok(), Some(first));
        }
    }

    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn live_server_objects_keep_java_identity() {
        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            crate::test_skip::skip_missing(
                "live_server_objects_keep_java_identity",
                "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
                &["DECAF_REQUIRE_MODMETA"],
            );
            return;
        };
        if std::env::var_os("DECAF_SERVER_OBJECT_CHILD").is_none() {
            let name = format!(
                "{}::live_server_objects_keep_java_identity",
                module_path!().split_once("::").unwrap().1
            );
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--include-ignored", "--nocapture"])
                .env("DECAF_SERVER_OBJECT_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
        let vm =
            Vm::create(&VmConfig::from_env(&format!("{shims}/shims.jar:{cp}")).unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references remain inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let result = scope(&mut env, |env| {
            crate::sandbox::register(env)?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| s.start_server(false))?;
            let root = with(|state| {
                state.backend.host().get_static(&member(
                    LEVEL_RESOURCE,
                    "ROOT",
                    &format!("L{LEVEL_RESOURCE};"),
                ))
            })
            .unwrap();
            assert!(matches!(&root, Value::Host(h) if is_root(h)));
            let other = HostRef::new(HostKind::GameValue, "level-resource/players/data");
            assert!(with(|s| s.exact_game_class(&other).is_none()));
            assert!(
                owned_class("game/server-owned/play/0000000000000000000000000000002a/0").is_none()
            );
            for (key, class) in [
                ("game/server-owned/ops", OPS),
                ("game/server-owned/scoreboard", SCOREBOARD),
                (
                    "game/server-owned/play/0000000000000000000000000000002a/1",
                    PLAY_LISTENER,
                ),
                (
                    "game/server-owned/abilities/0000000000000000000000000000002a/1.0",
                    ABILITIES,
                ),
                ("level-resource/.", LEVEL_RESOURCE),
            ] {
                let value = if class == LEVEL_RESOURCE {
                    root.clone()
                } else {
                    Value::Host(HostRef::new(HostKind::GameSingleton, key))
                };
                let desc = format!("L{class};");
                let first = retrying(env, |s, e| s.encode_value(e, value.clone(), &desc));
                assert!(first.is_ok(), "missing {class} {first:?}");
                let first = first.unwrap();
                let second = retrying(env, |s, e| s.encode_value(e, value.clone(), &desc)).unwrap();
                assert!(env.is_same_object(&first, &second).unwrap());
                let expected = env.find_class(class).unwrap();
                let actual = env.get_object_class(&first).unwrap();
                assert!(env.is_same_object(expected, actual).unwrap());
                assert!(with(|s| s
                    .handles
                    .id(&value)
                    .is_some_and(|id| s.session_pins.contains_key(&id))));
                if class == ABILITIES {
                    // The shim's own getter crosses to the host and answers the firing's
                    // value, as 26.3's `getfield flyingSpeed; freturn` does; without a firing it
                    // refuses rather than answer 0.
                    with(|s| {
                        s.backend
                            .host()
                            .set_game_event_firing(Some(firing_with_abilities(1, 0, true)))
                    });
                    let speed = env.call_method(&first, "getFlyingSpeed", "()F", &[]);
                    assert_eq!(speed.unwrap().f().unwrap(), 0.05f32);
                    with(|s| s.backend.host().set_game_event_firing(None));
                    assert!(
                        env.call_method(&first, "getFlyingSpeed", "()F", &[])
                            .is_err()
                    );
                    if env.exception_check().unwrap() {
                        env.exception_clear().unwrap();
                    }
                }
                if class == PLAY_LISTENER || class == ABILITIES {
                    crate::embed::server_boundary(
                        env,
                        crate::embed::ServerBoundary::PlayerLeft(42),
                    )?;
                    assert!(with(|s| s
                        .handles
                        .id(&value)
                        .is_none_or(|id| !s.session_pins.contains_key(&id))));
                }
                if class == LEVEL_RESOURCE {
                    let id = env
                        .call_method(&first, "id", "()Ljava/lang/String;", &[])
                        .unwrap()
                        .l()
                        .unwrap();
                    let literal = crate::bridge::intern_string(env, ".").unwrap();
                    assert!(env.is_same_object(id, literal).unwrap());
                    assert_eq!(
                        env.call_method(&first, "hashCode", "()I", &[])
                            .unwrap()
                            .i()
                            .unwrap(),
                        46
                    );
                }
                with(|s| s.start_server(false))?;
                let next = retrying(env, |s, e| s.encode_value(e, value.clone(), &desc)).unwrap();
                assert_eq!(
                    env.is_same_object(&first, &next).unwrap(),
                    class == LEVEL_RESOURCE
                );
            }
            Ok(())
        });
        attachment.detach().unwrap();
        // SAFETY: the test's only attachment is gone.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }
}
