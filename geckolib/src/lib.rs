//! GeckoLib for Sunrise: Bedrock geo models and animations drawn through the SDK's entity,
//! block entity, special item and entity-layer drawing APIs. A library mod: dependent mods call
//! this crate's public items; see the README.
#![deny(unsafe_code)]

mod anim;
mod controller;
mod geo;
mod molang;
mod render;
mod store;

pub use anim::{
    Animation, AnimationFile, BoneAnimation, BoneTransform, Keyframe, Lerp, LoopMode, local_time,
    parse_animations, parse_animations_open, parse_channel, sample_channel, sample_channel_in,
};
pub use controller::{
    AnimTarget, AnimatableManager, AnimationController, AnimationState, FindAnimation, PlayState,
    RawAnimation, trigger_cached, with_manager,
};
pub use geo::{Bone, Cube, CubeUv, FaceUv, GeoModel, Locator, ParseError, parse_geo};
pub use molang::{Expr, MolangCtx, MolangEnv};
pub use render::{
    GeoArmorRenderer, GeoBlockRenderer, GeoEntityRenderer, GeoLayer, bake, geo_item_factory, pose,
};
pub use store::{find_animation, model};

use mod_api::{
    AddClientReloadListenersEvent, ClientReloadListenerContext, EntityRef, Hooks, ItemKey,
    LevelRef, PayloadId, PayloadSendError, Registrar, RegistrationContext, ServerHost, ToClient,
    Wire,
};
use std::sync::RwLock;

/// The server's order to a client: start triggerable `anim` on `controller` of `target`.
#[derive(Wire)]
struct TriggerAnim {
    target: AnimTarget,
    controller: String,
    anim: String,
}

// Replaced on every registration: a token from an earlier load is stale.
static TRIGGER: RwLock<Option<ToClient<TriggerAnim>>> = RwLock::new(None);

/// Who a server-side [`trigger_anim`] is for.
#[derive(Clone, Copy, Debug)]
pub enum TriggerTarget {
    /// An entity, for the players tracking it (and itself, for a player).
    Entity(EntityRef),
    /// A block entity at `pos` in `level`, for players within 64 blocks.
    Block { level: LevelRef, pos: [i32; 3] },
    /// An item type, for every player.
    Item(ItemKey),
}

/// Start the triggerable animation `anim` (see [`AnimationController::triggerable`]) on
/// `controller` of `target`, on every client that should see it. Returns how many players were sent it.
pub fn trigger_anim(
    host: &mut dyn ServerHost,
    target: TriggerTarget,
    controller: &str,
    anim: &str,
) -> Result<u32, PayloadSendError> {
    let guard = TRIGGER.read().unwrap_or_else(|e| e.into_inner());
    let token = guard.as_ref().ok_or(PayloadSendError::Unavailable)?;
    let msg = |target| TriggerAnim {
        target,
        controller: controller.to_owned(),
        anim: anim.to_owned(),
    };
    match target {
        TriggerTarget::Entity(e) => {
            token.send_tracking_entity(host, e, true, &msg(AnimTarget::Entity(e.id())))
        }
        TriggerTarget::Block { level, pos } => {
            let at = pos.map(|v| f64::from(v) + 0.5);
            token.send_near(host, level, at, 64.0, None, &msg(AnimTarget::Block(pos)))
        }
        TriggerTarget::Item(item) => {
            let id = item
                .registry_id(&*host)
                .ok_or(PayloadSendError::Unavailable)?;
            token.send_to_all(host, &msg(AnimTarget::Item(id)))
        }
    }
}

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let mut payloads = r.payload_handlers();
        // Optional: a server or client without GeckoLib still connects; animations just don't trigger.
        let mut view = payloads.registrar("1").optional();
        let token = view.play_to_client_typed::<TriggerAnim>(
            PayloadId("geckolib:trigger_anim".into()),
            |msg, _| {
                trigger_cached(&msg.target, &msg.controller, &msg.anim);
                Ok(())
            },
        );
        *TRIGGER.write().unwrap_or_else(|e| e.into_inner()) = Some(token);
    }

    fn add_client_reload_listeners(
        &self,
        _: &dyn ClientReloadListenerContext,
        event: &mut AddClientReloadListenersEvent<'_>,
    ) {
        store::register(event.listeners);
    }
}
