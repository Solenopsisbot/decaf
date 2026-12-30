//! Whether one server player is invisible to another (`Entity.isInvisibleTo(Player)`) on the
//! listener façade, and whether a player spectates at all (`Player.isSpectator()`).
//!
//! JourneyMap's `ServerEventHandler.sendPlayerTrackingData` asks it of every pair of listed
//! players on a server tick (a player and themselves included), right after `isShiftKeyDown()`.
//!
//! **What 26.3 does** (javap -c -p of the 26.3 game jar): `Entity` alone declares it, and answers
//! in this order.
//!
//! 1. `false` when the viewer is a spectator (`Player.isSpectator()`, from `gameMode()`).
//! 2. `false` when both are on one team and `Team.canSeeFriendlyInvisibles()`. `getTeam()` is
//!    `Scoreboard.getPlayersTeam(getScoreboardName())`, a player's name in their game profile, on
//!    the one scoreboard every level of the server shares.
//! 3. Otherwise `isInvisible()`, `getSharedFlag(5)`.
//!
//! `isSpectator()` is a question of its own too: LibWoverStory (WorldWeaver) asks it of the listed
//! players as a server tick ends. `Entity` declares it, and of a server player's classes `Player`
//! alone answers it, as `gameMode() == GameType.SPECTATOR`; `facade_break_mode.rs` says where
//! `ServerPlayer.gameMode()` comes from. It is neither an ability nor the invisible flag.
//!
//! **What the façade does:**
//!
//! - **The facts** are `EventFacade::player_visibility`, read from Sunrise for each online
//!   player's current body as the firing starts (`mod/src/server_facts.rs`). Both the target and
//!   the viewer must be the objects of listed players' current lives.
//! - **No default.** A fact the answer rests on and the game did not settle refuses (counted). A
//!   target who is known to be visible is visible to everybody, so no team is asked about then.
//!   `isSpectator()` rests on that one player's mode alone, and an unread mode refuses rather than
//!   answering `false`.
//! - **A write the game never saw** ends the read until the next listener, as for the shift key
//!   ([`StdHost::note_unanswered_world_call`]), a write to the scoreboard or a team included.
//! - **Mixins.** Decaf weaves none into a game class, so every method the answer rests on is asked
//!   about ([`StdHost::game_method_untouched`]), with the three that write the flag. `isSpectator()`
//!   also asks about the stored mode's fields and writers ([`StdHost::stored_mode_kept`]).

use crate::runtime::events::{EventFacade, FacadeTeam, FacadeVisibility};
use crate::runtime::game_object::{handle_key, listed_player};
use crate::runtime::{MethodRef, StdHost, Value};

/// `ServerPlayer` and its superclasses down to the class that declares the method.
const RECEIVERS: [&str; 5] = [
    "net/minecraft/server/level/ServerPlayer",
    "net/minecraft/world/entity/player/Player",
    "net/minecraft/world/entity/Avatar",
    "net/minecraft/world/entity/LivingEntity",
    "net/minecraft/world/entity/Entity",
];
const READ: (&str, &str) = (
    "isInvisibleTo",
    "(Lnet/minecraft/world/entity/player/Player;)Z",
);

const IS_SPECTATOR: (&str, &str) = ("isSpectator", "()Z");

/// Methods of a player's classes, by what an answer rests on.
const SPECTATOR: [(&str, &str); 3] = [
    READ,
    IS_SPECTATOR,
    ("gameMode", "()Lnet/minecraft/world/level/GameType;"),
];
const FLAG: [(&str, &str); 5] = [
    ("isInvisible", "()Z"),
    ("getSharedFlag", "(I)Z"),
    ("updateInvisibilityStatus", "()V"),
    ("setInvisible", "(Z)V"),
    ("setSharedFlag", "(IZ)V"),
];
const TEAM: [(&str, &str); 3] = [
    ("getTeam", "()Lnet/minecraft/world/scores/PlayerTeam;"),
    ("getScoreboardName", "()Ljava/lang/String;"),
    ("getGameProfile", "()Lcom/mojang/authlib/GameProfile;"),
];

const SCOREBOARD: &str = "()Lnet/minecraft/world/scores/Scoreboard;";
const SERVER_SCOREBOARD: &str = "()Lnet/minecraft/server/ServerScoreboard;";
const PLAYERS_TEAM: (&str, &str) = (
    "getPlayersTeam",
    "(Ljava/lang/String;)Lnet/minecraft/world/scores/PlayerTeam;",
);
/// The methods behind `getTeam()` and the team's option, on their own classes.
const BOARD: [(&str, (&str, &str)); 8] = [
    (
        "net/minecraft/server/level/ServerLevel",
        ("getScoreboard", SERVER_SCOREBOARD),
    ),
    (
        "net/minecraft/server/level/ServerLevel",
        ("getScoreboard", SCOREBOARD),
    ),
    (
        "net/minecraft/world/level/Level",
        ("getScoreboard", SCOREBOARD),
    ),
    (
        "net/minecraft/server/MinecraftServer",
        ("getScoreboard", SERVER_SCOREBOARD),
    ),
    ("net/minecraft/server/ServerScoreboard", PLAYERS_TEAM),
    ("net/minecraft/world/scores/Scoreboard", PLAYERS_TEAM),
    (
        "net/minecraft/world/scores/PlayerTeam",
        ("canSeeFriendlyInvisibles", "()Z"),
    ),
    (
        "net/minecraft/world/scores/Team",
        ("canSeeFriendlyInvisibles", "()Z"),
    ),
];

/// The last fact an answer rests on; each includes the ones before it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rests {
    Spectator,
    Flag,
    Team,
}

/// Whether `r` is `isInvisibleTo(Player)`, through any class a server player's handle can name.
pub(crate) fn is_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == READ && RECEIVERS.contains(&r.owner.as_str())
}

/// Whether `r` is `isSpectator()`, through any class a server player's handle can name.
pub(crate) fn is_spectator_read(r: &MethodRef) -> bool {
    (r.name.as_str(), r.descriptor.as_str()) == IS_SPECTATOR
        && RECEIVERS.contains(&r.owner.as_str())
}

/// 26.3's answer from the facts, or `None` when they do not settle it.
fn invisible_to(target: &FacadeVisibility, viewer: &FacadeVisibility) -> Option<(bool, Rests)> {
    if viewer.spectator == Some(true) {
        return Some((false, Rests::Spectator));
    }
    // A visible target is visible whether or not the viewer spectates or shares a team.
    if !target.invisible? {
        return Some((false, Rests::Flag));
    }
    viewer.spectator?;
    let invisible = match (&target.team, &viewer.team) {
        (FacadeTeam::Unsettled, _) | (_, FacadeTeam::Unsettled) => return None,
        (
            FacadeTeam::On {
                name,
                sees_friendly_invisibles: true,
            },
            FacadeTeam::On { name: other, .. },
        ) => name != other,
        _ => true,
    };
    Some((invisible, Rests::Team))
}

/// The facts of the listed player whose current life `value` is.
fn facts<'a>(facade: &'a EventFacade, value: &Value) -> Option<&'a FacadeVisibility> {
    let key = handle_key(value)?;
    let player = facade
        .players
        .iter()
        .find(|p| p.session != 0 && handle_key(&listed_player(p)) == Some(key))?;
    facade.player_visibility.get(&player.uuid)
}

impl StdHost {
    /// The answer to a call [`is_read`] accepts on the player object `receiver`, or `None` when
    /// it must refuse (module docs).
    pub(crate) fn player_invisible_to(
        &self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        let [viewer] = args else {
            return None;
        };
        if !is_read(r) || self.unavailable_server_read(receiver, r) || !self.players_settled() {
            return None;
        }
        let facade = &self.game_event.as_deref()?.facade;
        let (invisible, rests) = invisible_to(facts(facade, receiver)?, facts(facade, viewer)?)?;
        let untouched = |owner: &str, (name, descriptor): (&str, &str)| {
            self.game_method_untouched(owner, name, descriptor, &|_| false)
        };
        let on_player = |methods: &[(&str, &str)]| {
            RECEIVERS
                .iter()
                .all(|owner| methods.iter().all(|method| untouched(owner, *method)))
        };
        let on_board = || {
            BOARD
                .iter()
                .all(|(owner, method)| untouched(owner, *method))
        };
        let exact = on_player(&SPECTATOR)
            && untouched(
                "net/minecraft/server/level/ServerPlayerGameMode",
                (
                    "getGameModeForPlayer",
                    "()Lnet/minecraft/world/level/GameType;",
                ),
            )
            && (rests < Rests::Flag || on_player(&FLAG))
            && (rests < Rests::Team || on_player(&TEAM) && on_board());
        exact.then(|| Value::Int(i32::from(invisible)))
    }

    /// The answer to a call [`is_spectator_read`] accepts on the player object `receiver`, or
    /// `None` when it must refuse (module docs).
    pub(crate) fn player_spectates(
        &self,
        receiver: &Value,
        r: &MethodRef,
        args: &[Value],
    ) -> Option<Value> {
        if !is_spectator_read(r)
            || !args.is_empty()
            || self.unavailable_server_read(receiver, r)
            || !self.players_settled()
        {
            return None;
        }
        let spectator = facts(&self.game_event.as_deref()?.facade, receiver)?.spectator?;
        let (name, descriptor) = IS_SPECTATOR;
        let exact = RECEIVERS
            .iter()
            .all(|owner| self.game_method_untouched(owner, name, descriptor, &|_| false))
            && self.stored_mode_kept();
        exact.then(|| Value::Int(i32::from(spectator)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFiring, FacadePlayer, GameEvent, GameListener};
    use crate::runtime::{GameMixins, Host, HostKind, HostRef, NativeError, Selection};

    const ALEX: u128 = 0x0123_4567_89ab_cdef_0011_2233_4455_6677;
    const SAM: u128 = 42;
    const PLAYER: &str = RECEIVERS[0];

    fn method(owner: &str, (name, descriptor): (&str, &str)) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn player(uuid: u128, life: &str) -> Value {
        Value::Host(HostRef::new(
            HostKind::GameEntity,
            format!("game/player/{uuid:032x}/{life}/7"),
        ))
    }

    fn alex() -> Value {
        player(ALEX, "2.1")
    }

    fn sam() -> Value {
        player(SAM, "1.0")
    }

    fn listed(uuid: u128, session: u32, life: u32) -> FacadePlayer {
        FacadePlayer {
            uuid,
            name: "Player".into(),
            level: Some("minecraft:overworld".into()),
            entity_id: Some(7),
            session,
            life,
        }
    }

    fn sees(
        spectator: Option<bool>,
        invisible: Option<bool>,
        team: FacadeTeam,
    ) -> FacadeVisibility {
        FacadeVisibility {
            spectator,
            invisible,
            team,
        }
    }

    /// A player in no spectator mode and on no team.
    fn plain(invisible: bool) -> FacadeVisibility {
        sees(Some(false), Some(invisible), FacadeTeam::NoTeam)
    }

    fn on(name: &str, sees_friendly_invisibles: bool) -> FacadeTeam {
        FacadeTeam::On {
            name: name.into(),
            sees_friendly_invisibles,
        }
    }

    /// A server tick with Alex (session 2, life 1) and Sam (session 1, life 0) online.
    fn tick(facts: &[(u128, FacadeVisibility)]) -> EventFiring {
        let facade = EventFacade {
            players: vec![listed(ALEX, 2, 1), listed(SAM, 1, 0)],
            player_visibility: facts.iter().cloned().collect(),
            ..EventFacade::default()
        };
        EventFiring::new(
            GameEvent::ServerTickStart,
            facade.into(),
            EventContext::default(),
        )
    }

    fn host(alex: FacadeVisibility, sam: FacadeVisibility) -> StdHost {
        let mut host = StdHost::new();
        host.set_game_event_firing(Some(tick(&[(ALEX, alex), (SAM, sam)])));
        host
    }

    /// `target.isInvisibleTo(viewer)` as a mod calls it through `owner`, `None` when refused.
    fn ask_as(host: &mut StdHost, owner: &str, target: &Value, viewer: &Value) -> Option<bool> {
        let r = method(owner, READ);
        match host.invoke_instance(&r, target, std::slice::from_ref(viewer)) {
            Ok(Value::Int(answer @ (0 | 1))) => Some(answer == 1),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn ask(host: &mut StdHost, target: &Value, viewer: &Value) -> Option<bool> {
        ask_as(host, PLAYER, target, viewer)
    }

    /// The flag asked about is the target's, never the viewer's, and a player is asked about
    /// themselves too.
    #[test]
    fn each_target_answers_their_own_flag() {
        for owner in RECEIVERS {
            for (a, s) in [(true, false), (false, true), (true, true), (false, false)] {
                let mut host = host(plain(a), plain(s));
                assert_eq!(ask_as(&mut host, owner, &alex(), &sam()), Some(a));
                assert_eq!(ask_as(&mut host, owner, &sam(), &alex()), Some(s));
                assert_eq!(ask_as(&mut host, owner, &alex(), &alex()), Some(a));
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        assert!(!is_read(&method(PLAYER, ("isInvisible", "()Z"))));
        assert!(!is_read(&method(PLAYER, ("isInvisibleTo", "()Z"))));
        assert!(!is_read(&method("demo/Player", READ)));
    }

    #[test]
    fn a_spectator_and_a_seeing_team_mate_see_the_invisible() {
        let hidden = |team| sees(Some(false), Some(true), team);
        let viewer = |team| sees(Some(false), Some(false), team);
        for (target, viewer, expected) in [
            (on("red", true), viewer(on("red", true)), Some(false)),
            (on("red", false), viewer(on("red", false)), Some(true)),
            (on("red", true), viewer(on("blue", true)), Some(true)),
            (on("red", true), viewer(FacadeTeam::NoTeam), Some(true)),
            (FacadeTeam::NoTeam, viewer(on("red", true)), Some(true)),
            (FacadeTeam::NoTeam, viewer(FacadeTeam::NoTeam), Some(true)),
            // A team the game did not settle is not "no team".
            (FacadeTeam::Unsettled, viewer(on("red", true)), None),
            (on("red", true), viewer(FacadeTeam::Unsettled), None),
            // A spectating viewer needs neither the team nor the flag.
            (
                FacadeTeam::Unsettled,
                sees(Some(true), None, FacadeTeam::Unsettled),
                Some(false),
            ),
        ] {
            let mut host = host(hidden(target.clone()), viewer.clone());
            let answer = ask(&mut host, &alex(), &sam());
            assert_eq!(answer, expected, "{target:?} {viewer:?}");
        }
        // The target's own spectating is no such exception.
        let spectating = sees(Some(true), Some(true), FacadeTeam::NoTeam);
        let mut host = host(spectating, plain(false));
        assert_eq!(ask(&mut host, &alex(), &sam()), Some(true));
    }

    #[test]
    fn a_fact_the_game_did_not_give_is_never_visible() {
        let unknown = FacadeVisibility::default;
        // The target's flag, unless the viewer spectates.
        let mut target = host(unknown(), plain(false));
        assert_eq!(ask(&mut target, &alex(), &sam()), None);
        // The viewer's mode decides only about an invisible target.
        let mut hidden = host(plain(true), unknown());
        assert_eq!(ask(&mut hidden, &alex(), &sam()), None);
        let mut visible = host(plain(false), unknown());
        assert_eq!(ask(&mut visible, &alex(), &sam()), Some(false));
        // No entry at all, for either.
        for only in [ALEX, SAM] {
            let mut host = StdHost::new();
            host.set_game_event_firing(Some(tick(&[(only, plain(false))])));
            assert_eq!(ask(&mut host, &alex(), &sam()), None);
        }
        // Another life or login, as the target and as the viewer, and no viewer.
        for life in ["2.0", "1.1", "2.2", "0.0"] {
            let stale = player(ALEX, life);
            let mut first = host(plain(false), plain(false));
            assert_eq!(ask(&mut first, &stale, &sam()), None, "{life}");
            let mut second = host(plain(false), plain(false));
            assert_eq!(ask(&mut second, &sam(), &stale), None, "{life}");
        }
        let mut null = host(plain(false), plain(false));
        assert_eq!(ask(&mut null, &alex(), &Value::Ref(None)), None);
        // Outside a firing, and for a server that failed to start.
        assert_eq!(ask(&mut StdHost::new(), &alex(), &sam()), None);
        let mut failed = StdHost::new();
        failed.begin_failed_server_stopped();
        failed.set_game_event_firing(Some(tick(&[(ALEX, plain(false)), (SAM, plain(false))])));
        let answer = failed.player_invisible_to(&alex(), &method(PLAYER, READ), &[sam()]);
        assert_eq!(answer, None);
    }

    /// The live game never got the write, so the listener that made it reads nothing after it.
    /// The next listener of the same firing does.
    #[test]
    fn an_unanswered_write_ends_that_listeners_reads() {
        const BOARD: &str = "net/minecraft/server/ServerScoreboard";
        const PLAYER_TEAM: &str = "net/minecraft/world/scores/PlayerTeam";
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::ServerTickStart, handler).unwrap();
        let mut firing = tick(&[(ALEX, plain(true)), (SAM, plain(false))]);
        let mut host = StdHost::with_counted_history();
        for (r, receiver, ends) in [
            (method(PLAYER, ("getHealth", "()F")), Some(alex()), false),
            (method(BOARD, PLAYERS_TEAM), None, false),
            (method(PLAYER, ("setInvisible", "(Z)V")), Some(alex()), true),
            (
                method(
                    BOARD,
                    (
                        "addPlayerToTeam",
                        "(Ljava/lang/String;Lnet/minecraft/world/scores/PlayerTeam;)Z",
                    ),
                ),
                None,
                true,
            ),
            (
                method(PLAYER_TEAM, ("setSeeFriendlyInvisibles", "(Z)V")),
                None,
                true,
            ),
            // By the declared type alone.
            (
                method(
                    "demo/Helper",
                    ("leave", "(Lnet/minecraft/world/scores/PlayerTeam;)V"),
                ),
                None,
                true,
            ),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            assert_eq!(ask(&mut host, &alex(), &sam()), Some(true));
            host.note_unanswered_world_call(&r, receiver.as_ref(), &[]);
            let expected = (!ends).then_some(true);
            assert_eq!(ask(&mut host, &alex(), &sam()), expected, "{r:?}");
            listener.leave(call, &mut firing, &mut host);
        }
        // The next firing reads the facts again.
        host.set_game_event_firing(Some(tick(&[(ALEX, plain(false)), (SAM, plain(true))])));
        assert_eq!(ask(&mut host, &alex(), &sam()), Some(false));
        assert_eq!(ask(&mut host, &sam(), &alex()), Some(true));
    }

    fn mode(spectator: Option<bool>) -> FacadeVisibility {
        sees(spectator, None, FacadeTeam::Unsettled)
    }

    /// `player.isSpectator()` as a mod calls it through `owner`, `None` when refused.
    fn spectates_as(host: &mut StdHost, owner: &str, player: &Value) -> Option<bool> {
        let r = method(owner, IS_SPECTATOR);
        match host.invoke_instance(&r, player, &[]) {
            Ok(Value::Int(answer @ (0 | 1))) => Some(answer == 1),
            Err(NativeError::UnknownHostCall(refused)) => {
                assert_eq!(refused, r);
                None
            }
            other => panic!("{other:?}"),
        }
    }

    fn spectates(host: &mut StdHost, player: &Value) -> Option<bool> {
        spectates_as(host, PLAYER, player)
    }

    /// Neither the flag nor the team, unread here, decides a mode.
    #[test]
    fn each_player_answers_their_own_mode() {
        for owner in RECEIVERS {
            for (a, s) in [(true, false), (false, true), (true, true), (false, false)] {
                let mut host = host(mode(Some(a)), mode(Some(s)));
                assert_eq!(spectates_as(&mut host, owner, &alex()), Some(a));
                assert_eq!(spectates_as(&mut host, owner, &sam()), Some(s));
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }
        for other in [
            ("isCreative", "()Z"),
            ("isSpectator", "(I)Z"),
            ("gameMode", "()Lnet/minecraft/world/level/GameType;"),
        ] {
            assert!(!is_spectator_read(&method(PLAYER, other)), "{other:?}");
        }
        assert!(!is_spectator_read(&method("demo/Player", IS_SPECTATOR)));
    }

    #[test]
    fn a_mode_the_game_did_not_give_is_never_an_answer() {
        // Unread, whatever the other facts of that player suggest.
        for invisible in [None, Some(false), Some(true)] {
            let unread = sees(None, invisible, FacadeTeam::NoTeam);
            let mut first = host(unread, mode(Some(true)));
            assert_eq!(spectates(&mut first, &alex()), None);
            let mut other = host(mode(None), mode(Some(true)));
            assert_eq!(spectates(&mut other, &sam()), Some(true));
        }
        // No entry, beside a player who has one.
        let mut absent = StdHost::new();
        absent.set_game_event_firing(Some(tick(&[(SAM, mode(Some(true)))])));
        assert_eq!(spectates(&mut absent, &alex()), None);
        // The object from before a respawn, another login's, a life not lived yet and no login.
        for life in ["2.0", "1.1", "2.2", "0.0"] {
            let mut host = host(mode(Some(true)), mode(Some(true)));
            assert_eq!(spectates(&mut host, &player(ALEX, life)), None, "{life}");
        }
        // Facts left for a player who is not listed, or whose login is not known.
        for (players, life) in [
            (vec![listed(SAM, 1, 0)], "2.1"),
            (vec![listed(ALEX, 0, 0)], "0.0"),
        ] {
            let mut firing = tick(&[]);
            firing.facade = EventFacade {
                players,
                player_visibility: [(ALEX, mode(Some(true)))].into(),
                ..EventFacade::default()
            }
            .into();
            let mut host = StdHost::new();
            host.set_game_event_firing(Some(firing));
            assert_eq!(spectates(&mut host, &player(ALEX, life)), None, "{life}");
        }
        // Outside a firing, and for a server that failed to start.
        assert_eq!(spectates(&mut StdHost::new(), &alex()), None);
        let mut failed = StdHost::new();
        failed.begin_failed_server_stopped();
        failed.set_game_event_firing(Some(tick(&[(ALEX, mode(Some(true)))])));
        let r = method(PLAYER, IS_SPECTATOR);
        assert_eq!(failed.player_spectates(&alex(), &r, &[]), None);
        // An argument makes it another call.
        let host = host(mode(Some(true)), mode(Some(true)));
        assert_eq!(host.player_spectates(&alex(), &r, &[sam()]), None);
    }

    /// The live player never got the write, so the listener that made it reads no mode after it.
    /// The next listener does, and the next firing reads the game again.
    #[test]
    fn an_unanswered_mode_write_ends_that_listeners_spectator_reads() {
        let handler = crate::runtime::game_object::server_value("game/server".into());
        let listener = GameListener::fabric_in_jvm(GameEvent::ServerTickStart, handler).unwrap();
        let mut firing = tick(&[(ALEX, mode(Some(false))), (SAM, mode(Some(true)))]);
        let mut host = StdHost::with_counted_history();
        let set = "(Lnet/minecraft/world/level/GameType;)Z";
        for (owner, name) in [
            (PLAYER, "setGameMode"),
            (
                "net/minecraft/server/level/ServerPlayerGameMode",
                "changeGameModeForPlayer",
            ),
        ] {
            let call = listener.enter(&mut firing, &mut host).unwrap().unwrap();
            // Another read without an answer changes nobody.
            let health = method(PLAYER, ("getHealth", "()F"));
            host.note_unanswered_world_call(&health, Some(&alex()), &[]);
            assert_eq!(spectates(&mut host, &alex()), Some(false));
            assert_eq!(spectates(&mut host, &sam()), Some(true));
            host.note_unanswered_world_call(&method(owner, (name, set)), None, &[]);
            assert_eq!(spectates(&mut host, &alex()), None, "{name}");
            assert_eq!(spectates(&mut host, &sam()), None, "{name}");
            listener.leave(call, &mut firing, &mut host);
            // The firing is over for this listener: a kept player answers nothing.
            assert_eq!(spectates(&mut host, &alex()), None);
        }
        let next = tick(&[(ALEX, mode(Some(true))), (SAM, mode(Some(false)))]);
        host.set_game_event_firing(Some(next));
        assert_eq!(spectates(&mut host, &alex()), Some(true));
        assert_eq!(spectates(&mut host, &sam()), Some(false));
    }

    #[test]
    fn a_mixin_that_may_change_the_mode_refuses_the_spectator_read() {
        let answers = |mixins: &dyn Fn() -> GameMixins| {
            [true, false].map(|spectator| {
                let mut host = host(mode(Some(spectator)), mode(Some(false)));
                host.install_game_mixins(mixins());
                spectates(&mut host, &alex())
            })
        };
        let answered = [Some(true), Some(false)];
        assert_eq!(answers(&|| GameMixins::Absent), answered);
        assert_eq!(answers(&|| GameMixins::Pending), [None, None]);
        let every = RECEIVERS
            .into_iter()
            .chain(["net/minecraft/server/level/ServerPlayerGameMode"])
            .map(|owner| (owner, [None, None]));
        // The scoreboard has no say in a mode.
        let others = BOARD.iter().map(|(owner, _)| (*owner, answered));
        for (target, expected) in every.chain(others) {
            let selected = || {
                let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
                GameMixins::Selected(
                    Selection::build(&rows, vec![], &|_| None)
                        .with_empty_field_stores()
                        .into(),
                )
            };
            assert_eq!(answers(&selected), expected, "{target}");
        }
    }

    /// A Mixin that cannot be read refuses what rests on its class, and only that: nobody's team
    /// decides about a visible target.
    #[test]
    fn a_mixin_that_may_change_the_read_refuses_it() {
        let answers = |mixins: &dyn Fn() -> GameMixins| {
            [false, true].map(|invisible| {
                let mut host = host(plain(invisible), plain(false));
                host.install_game_mixins(mixins());
                ask(&mut host, &alex(), &sam())
            })
        };
        assert_eq!(answers(&|| GameMixins::Absent), [Some(false), Some(true)]);
        assert_eq!(answers(&|| GameMixins::Pending), [None, None]);
        let every = RECEIVERS
            .into_iter()
            .chain(["net/minecraft/server/level/ServerPlayerGameMode"])
            .map(|owner| (owner, [None, None]));
        let team = BOARD.iter().map(|(owner, _)| (*owner, [Some(false), None]));
        let other = [("net/minecraft/world/item/Item", [Some(false), Some(true)])];
        for (target, expected) in every.chain(team).chain(other) {
            let selected = || {
                let rows = [("demo/Unread".to_owned(), [target.to_owned()].into())].into();
                GameMixins::Selected(
                    Selection::build(&rows, vec![], &|_| None)
                        .with_empty_field_stores()
                        .into(),
                )
            };
            assert_eq!(answers(&selected), expected, "{target}");
        }
    }
}
