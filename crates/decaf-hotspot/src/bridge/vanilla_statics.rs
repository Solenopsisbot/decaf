//! Vanilla 26.3 static records whose identities come from the w1220-p1 offline capture
//! (`hj-scratch/w1220-p1/capture`, JDK 25.0.5 after `Bootstrap.bootStrap`, `unshare -rn`).
//!
//! * The 18 `ColorCollection` statics of `Blocks` (`WOOL`, `BED`, `STAINED_GLASS`, ...). Each is
//!   one JVM record built by the audited shim constructor from the registry's own block
//!   identities, in record order, and pinned for the session, exactly as the two `Items` roots
//!   Fabric transfer uses (`colors.rs`). Every read returns that same record.
//!
//! Only the pinned Fabric surface qualifies, and only for a field the fact table declares. On
//! anything else the read falls through to the ordinary counted static field.
use super::*;

pub(super) const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
const COLOR_DESC: &str = "Lnet/minecraft/world/level/block/ColorCollection;";

impl State {
    pub(super) fn vanilla_static_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if route.kind != RouteKind::StaticField
            || r.owner != BLOCKS
            || r.descriptor != COLOR_DESC
            || StdHost::block_color_ids(&r.name).is_none()
            || !self.supports_transfer_api()
            || !self
                .routes
                .fact_static_field(BLOCKS, &r.name, &r.descriptor)
        {
            return Ok(None);
        }
        if !recv.is_null() || args.is_some_and(|a| !a.is_null()) {
            return Err(Fail::Refuse("malformed Blocks static field read".into()));
        }
        let value = Value::Host(HostRef::new(
            HostKind::ColorCollection,
            format!("Blocks.{}", r.name),
        ));
        // A NeoForge surface or a registration observed at one of the ids: unanswered.
        let Some(blocks) = self.backend.host().block_colors(&value) else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        if let Some(record) = self.existing_dyed_record(env, &value)? {
            return Ok(Some(Produced::GlobalObject(record)));
        }
        Ok(Some(Produced::Transfer(transfer::Call::Colors(
            colors::Call::Dyed(value, blocks, BLOCK_DESC),
        ))))
    }
}
