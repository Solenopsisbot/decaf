//! Which login each logout ends, for `ServerPlayerEvents.LEAVE` on HotSpot.
//!
//! Sunrise reports the UUID at logout. Require a single open login and the same listed player.
//! The engine counts each listener skipped when the available observations are ambiguous.
//! This assumes Sunrise reports the lifecycle transitions for every login.
use crate::runtime::events::FacadePlayer;
use std::collections::BTreeMap;

pub(crate) const NO_LOGIN: &str = "no login was told for this logout";
pub(crate) const OVERLAP: &str = "another login of this player was told before their logout";
pub(crate) const CONFIGURED: &str = "the player's connection was configured during this login";
pub(crate) const UNLISTED: &str = "the leaver is not on the server's player list";
pub(crate) const CHANGED: &str = "the listed ServerPlayer is not the one the login placed";

struct Open {
    session: u32,
    /// The entity id of the `ServerPlayer` it placed. A respawn keeps it; a login takes a new one.
    entity: Option<i32>,
    /// Logins told for this UUID and not yet logged out.
    logins: usize,
    doubt: Option<&'static str>,
}

/// The logins of this server whose logout was not told yet, by UUID.
#[derive(Default)]
pub(crate) struct Logins(BTreeMap<u128, Open>);

impl Logins {
    /// A login was told, and the list was read again: `player` is its row, if it has one. One
    /// that finds the UUID open makes every logout ambiguous until as many were told: which of
    /// them comes first is not promised.
    pub(crate) fn login(&mut self, uuid: u128, session: u32, player: Option<&FacadePlayer>) {
        let open = self.0.entry(uuid).or_insert_with(|| Open {
            session,
            entity: player.and_then(|player| player.entity_id),
            logins: 0,
            doubt: None,
        });
        open.logins += 1;
        if open.logins > 1 {
            open.doubt = Some(OVERLAP);
        }
    }

    /// A connection of `uuid` is being configured. Vanilla removes the player first, on a relog
    /// and on a return from play to configuration (`switchToConfig`), so a login still open here
    /// missed its logout or is about to overlap: its `ServerPlayer` may already be a dead one.
    pub(crate) fn configured(&mut self, uuid: u128) {
        if let Some(open) = self.0.get_mut(&uuid) {
            open.doubt.get_or_insert(CONFIGURED);
        }
    }

    /// A logout was told, and the list was read again: `player` is the leaver's row. Sunrise
    /// still lists a real leaver then; a kicked fake player has left the list. Answers the
    /// `(session, entity id)` of the login it ends.
    pub(crate) fn logout(
        &mut self,
        uuid: u128,
        player: Option<&FacadePlayer>,
    ) -> Result<(u32, i32), &'static str> {
        let open = self.0.get_mut(&uuid).ok_or(NO_LOGIN)?;
        open.logins -= 1;
        let (session, entity, doubt) = (open.session, open.entity, open.doubt);
        if open.logins == 0 {
            self.0.remove(&uuid);
        }
        if let Some(why) = doubt {
            return Err(why);
        }
        let player = player.ok_or(UNLISTED)?;
        match entity {
            Some(id) if player.entity_id == Some(id) && player.session == session => {
                Ok((session, id))
            }
            _ => Err(CHANGED),
        }
    }

    /// The server is gone: forgets every login, and answers how many never had a logout.
    pub(crate) fn close(&mut self) -> usize {
        (std::mem::take(&mut self.0).values())
            .map(|open| open.logins)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(session: u32, id: i32) -> FacadePlayer {
        FacadePlayer {
            uuid: 1,
            entity_id: Some(id),
            session,
            ..FacadePlayer::default()
        }
    }

    #[test]
    fn one_open_login_is_the_logouts() {
        let mut logins = Logins::default();
        for (session, id) in [(1, 11), (2, 12)] {
            let mut player = row(session, id);
            logins.login(1, session, Some(&player));
            // A respawn and another level keep the login.
            player.life = 3;
            player.level = Some("minecraft:the_end".into());
            assert_eq!(logins.logout(1, Some(&player)), Ok((session, id)));
            assert_eq!(logins.logout(1, Some(&player)), Err(NO_LOGIN), "told twice");
        }
        assert_eq!(logins.close(), 0);
    }

    #[test]
    fn overlapping_logins_end_unproven_until_a_clean_one() {
        let mut logins = Logins::default();
        logins.login(1, 1, Some(&row(1, 11)));
        logins.login(1, 2, Some(&row(2, 12)));
        logins.login(2, 1, Some(&row(1, 20)));
        // The late logout of login 1 finds login 2's row.
        assert_eq!(logins.logout(1, Some(&row(2, 12))), Err(OVERLAP));
        assert_eq!(logins.logout(1, Some(&row(2, 12))), Err(OVERLAP));
        assert_eq!(logins.logout(1, Some(&row(2, 12))), Err(NO_LOGIN));
        assert_eq!(
            logins.logout(2, Some(&row(1, 20))),
            Ok((1, 20)),
            "another player"
        );
        logins.login(1, 3, Some(&row(3, 13)));
        assert_eq!(logins.logout(1, Some(&row(3, 13))), Ok((3, 13)));
        // One of two logouts never told: still withheld, and the other is lost.
        logins.login(1, 4, Some(&row(4, 14)));
        logins.login(1, 5, Some(&row(5, 15)));
        assert_eq!(logins.logout(1, Some(&row(5, 15))), Err(OVERLAP));
        assert_eq!(logins.close(), 1);
        assert_eq!(logins.close(), 0);
    }

    #[test]
    fn a_configuration_during_a_login_makes_its_logout_unproven() {
        let mut logins = Logins::default();
        // The first connection, and a return to configuration whose logout was told.
        logins.configured(1);
        logins.login(1, 1, Some(&row(1, 11)));
        assert_eq!(logins.logout(1, Some(&row(1, 11))), Ok((1, 11)));
        logins.configured(1);
        logins.login(1, 2, Some(&row(2, 12)));
        // One whose logout was not.
        logins.configured(1);
        assert_eq!(logins.logout(1, Some(&row(2, 12))), Err(CONFIGURED));
        assert_eq!(logins.close(), 0);
    }

    #[test]
    fn the_leaver_must_be_listed_as_the_player_the_login_placed() {
        for (placed, listed, why) in [
            (Some(row(1, 11)), None, UNLISTED),
            (Some(row(1, 11)), Some(row(1, 12)), CHANGED),
            (Some(row(1, 11)), Some(row(2, 11)), CHANGED),
            (None, Some(row(1, 11)), CHANGED),
        ] {
            let mut logins = Logins::default();
            logins.login(1, 1, placed.as_ref());
            assert_eq!(logins.logout(1, listed.as_ref()), Err(why));
            assert_eq!(logins.close(), 0, "it was told");
        }
    }
}
