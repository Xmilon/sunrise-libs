//! Player Animator for Sunrise: keyframe animation layers for player models. See README.md.
#![deny(unsafe_code)]

mod ease;
mod keyframe;
mod layer;

pub use ease::{Curve, Ease};
pub use keyframe::{Axis, Keyframe, KeyframeAnimation, Part, Transform};
pub use layer::{
    Animation, AnimationStack, FadeModifier, FirstPersonConfiguration, FirstPersonMode,
    KeyframeAnimationPlayer, MirrorModifier, Modifier, ModifierLayer, SpeedModifier,
};

use mod_api::{
    AddClientReloadListenersEvent, ClientHost, ClientLevelUnloadEvent, ClientReloadContext,
    ClientReloadListener, ClientReloadListenerContext, ClientTickPostEvent, FileToIdConverter,
    Flow, Hand, Hooks, HumanoidPart, HumanoidSetupAnimEvent, Identifier, PayloadId,
    PayloadSendError, PlayerRef, Registrar, RegistrationContext, ReloadResourceError,
    RenderArmEvent, RenderHandEvent, RenderPlayerPostEvent, RenderPlayerPreEvent, ServerHost,
    ToClient,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

type Factory = Box<dyn Fn(u128) -> ModifierLayer + Send + Sync>;

static FACTORIES: Mutex<Vec<(String, i32, Factory)>> = Mutex::new(Vec::new());
static STACKS: Mutex<BTreeMap<u128, Arc<Mutex<AnimationStack>>>> = Mutex::new(BTreeMap::new());
/// Entity id to player UUID, for the model hook, which only knows the entity id.
static PLAYERS: Mutex<BTreeMap<u32, u128>> = Mutex::new(BTreeMap::new());
static ANIMATIONS: Mutex<BTreeMap<String, Arc<KeyframeAnimation>>> = Mutex::new(BTreeMap::new());
static PLAY: OnceLock<ToClient<PlayMessage>> = OnceLock::new();
/// The player being drawn, plus one (0: none): the posing hook reports players as entity id 0.
static DRAWN_PLAYER: AtomicU32 = AtomicU32::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What mods use to reach animations. Client side only.
pub struct PlayerAnimationAccess;

impl PlayerAnimationAccess {
    /// The player's stack, created with every registered layer on first use. The returned handle
    /// stays valid until the player's world is left.
    pub fn stack(player_uuid: u128) -> Arc<Mutex<AnimationStack>> {
        lock(&STACKS)
            .entry(player_uuid)
            .or_insert_with(|| {
                let mut s = AnimationStack::default();
                for (id, priority, factory) in lock(&FACTORIES).iter() {
                    s.add_layer(id, *priority, factory(player_uuid));
                }
                Arc::new(Mutex::new(s))
            })
            .clone()
    }

    /// Gives every player, now and later, a layer made by `factory` (called with the player's UUID).
    /// Call it during `Hooks::register`.
    pub fn register_layer_factory(
        id: &str,
        priority: i32,
        factory: impl Fn(u128) -> ModifierLayer + Send + Sync + 'static,
    ) {
        for (uuid, stack) in lock(&STACKS).iter() {
            lock(stack).add_layer(id, priority, factory(*uuid));
        }
        lock(&FACTORIES).push((id.into(), priority, Box::new(factory)));
    }

    /// A loaded animation by `<namespace>:<file stem>`.
    pub fn animation(id: &str) -> Option<Arc<KeyframeAnimation>> {
        lock(&ANIMATIONS).get(id).cloned()
    }
}

/// Server to client: start `animation` (empty: stop) on `layer` of `player`.
#[derive(mod_api::Wire)]
struct PlayMessage {
    player: u128,
    layer: String,
    animation: String,
}

/// Starts the loaded animation `animation_id` on `layer_id` for `player`, on every client
/// tracking them and on their own. The client eases in with a 3-tick fade.
pub fn play(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    animation_id: &str,
    layer_id: &str,
) -> Result<u32, PayloadSendError> {
    send(host, player, animation_id, layer_id)
}

/// Stops whatever plays on `layer_id` for `player`.
pub fn stop(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    layer_id: &str,
) -> Result<u32, PayloadSendError> {
    send(host, player, "", layer_id)
}

fn send(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    animation: &str,
    layer: &str,
) -> Result<u32, PayloadSendError> {
    let message = PlayMessage {
        player: player.uuid(),
        layer: layer.into(),
        animation: animation.into(),
    };
    PLAY.get()
        .ok_or(PayloadSendError::Unavailable)?
        .send_tracking_entity(host, player.entity(), true, &message)
}

fn receive(m: PlayMessage) {
    let layers = PlayerAnimationAccess::stack(m.player);
    let mut stack = lock(&layers);
    let Some(layer) = stack.layer(&m.layer) else {
        return log::warn!("playeranimator: no layer {:?} for {}", m.layer, m.animation);
    };
    if m.animation.is_empty() {
        return layer.set_animation(None);
    }
    match PlayerAnimationAccess::animation(&m.animation) {
        Some(a) => layer.replace_with_fade(
            FadeModifier {
                length_ticks: 3,
                ease: Ease::Linear,
            },
            Box::new(KeyframeAnimationPlayer::new(a)),
        ),
        None => log::warn!("playeranimator: unknown animation {:?}", m.animation),
    }
}

/// Whether the vanilla first-person arm (`item` false) or held item of one side is hidden.
fn hides(mode: FirstPersonMode, c: FirstPersonConfiguration, left: bool, item: bool) -> bool {
    match mode {
        FirstPersonMode::None => false,
        FirstPersonMode::ThirdPersonModel | FirstPersonMode::Disabled => true,
        FirstPersonMode::VanillaHands => !match (left, item) {
            (false, false) => c.show_right_arm,
            (true, false) => c.show_left_arm,
            (false, true) => c.show_right_item,
            (true, true) => c.show_left_item,
        },
    }
}

fn hide_first_person(player: u128, left: bool, item: bool) -> Flow {
    let Some(stack) = lock(&STACKS).get(&player).cloned() else {
        return Flow::Continue;
    };
    let stack = lock(&stack);
    if stack.is_active()
        && hides(
            stack.first_person_mode(),
            stack.first_person_configuration(),
            left,
            item,
        )
    {
        Flow::Cancel
    } else {
        Flow::Continue
    }
}

fn humanoid_part(part: Part) -> Option<HumanoidPart> {
    Some(match part {
        Part::Head => HumanoidPart::Head,
        Part::Torso => HumanoidPart::Body,
        Part::RightArm => HumanoidPart::RightArm,
        Part::LeftArm => HumanoidPart::LeftArm,
        Part::RightLeg => HumanoidPart::RightLeg,
        Part::LeftLeg => HumanoidPart::LeftLeg,
        Part::Body | Part::RightItem | Part::LeftItem => return None,
    })
}

/// Reads `assets/<namespace>/player_animation/*.json`.
struct Loader;

impl ClientReloadListener for Loader {
    fn prepare(
        &self,
        context: &ClientReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let mut loaded = BTreeMap::new();
        for id in context.list() {
            let name = id.to_string();
            let parsed = context
                .read(id)
                .ok_or_else(|| format!("{name}: unreadable"))
                .and_then(|b| std::str::from_utf8(b).map_err(|e| format!("{name}: {e}")))
                .and_then(|text| KeyframeAnimation::from_json(&name, text));
            // Like vanilla's JSON listeners: log the bad file, keep the rest.
            match parsed {
                Ok(a) => drop(loaded.insert(name, Arc::new(a))),
                Err(e) => log::warn!("playeranimator: skipped {e}"),
            }
        }
        Ok(Box::new(move || *lock(&ANIMATIONS) = loaded))
    }
}

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let token = r
            .payload_handlers()
            .registrar("1")
            .optional()
            .play_to_client_typed::<PlayMessage>(
                PayloadId("playeranimator:play".into()),
                |m, _| {
                    receive(m);
                    Ok(())
                },
            );
        let _ = PLAY.set(token);
    }

    fn add_client_reload_listeners(
        &self,
        _cx: &dyn ClientReloadListenerContext,
        event: &mut AddClientReloadListenersEvent<'_>,
    ) {
        let (Ok(id), Ok(files)) = (
            Identifier::parse("playeranimator:player_animation"),
            FileToIdConverter::json("player_animation"),
        ) else {
            return;
        };
        if let Err(e) = event.listeners.add_listener(id, files, Arc::new(Loader)) {
            log::warn!("playeranimator: loader not registered: {e:?}");
        }
    }

    /// Once per unpaused client tick: map each animated player's client entity id to its UUID and
    /// advance its stack. `player_tick_pre` does not fire on the client.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        if host.is_paused() {
            return;
        }
        let stacks: Vec<_> = lock(&STACKS).iter().map(|(u, s)| (*u, s.clone())).collect();
        let mut players = lock(&PLAYERS);
        players.clear();
        for (uuid, stack) in stacks {
            if let Some(p) = host.player(uuid) {
                players.insert(p.entity().id(), uuid);
                lock(&stack).tick();
            }
        }
    }

    fn client_level_unload(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut ClientLevelUnloadEvent<'_>,
    ) {
        lock(&PLAYERS).clear();
        lock(&STACKS).clear();
    }

    /// Free when unused: a player without an active layer is not touched.
    fn humanoid_setup_anim(&self, _host: &dyn ClientHost, event: &mut HumanoidSetupAnimEvent<'_>) {
        let id = match event.entity_id {
            0 => DRAWN_PLAYER.load(Ordering::Relaxed).wrapping_sub(1),
            id => id,
        };
        let Some(uuid) = lock(&PLAYERS).get(&id).copied() else {
            return;
        };
        let Some(stack) = lock(&STACKS).get(&uuid).cloned() else {
            return;
        };
        let mut stack = lock(&stack);
        if !stack.is_active() {
            return;
        }
        let td = event.partial_tick;
        stack.setup_frame(td);
        // The whole-model part moves every part; its rotation cannot be drawn.
        let root = stack.transform(Part::Body, Transform::default(), td);
        for part in Part::ALL {
            let Some(hp) = humanoid_part(part) else {
                continue;
            };
            let Some([pos, rot]) = event.parts.get(hp) else {
                continue;
            };
            let base = Transform {
                pitch: rot[0],
                yaw: rot[1],
                roll: rot[2],
                ..Default::default()
            };
            let t = stack.transform(part, base, td);
            event.parts.set_position(
                hp,
                [
                    pos[0] + root.x + t.x,
                    pos[1] + root.y + t.y,
                    pos[2] + root.z + t.z,
                ],
            );
            event.parts.set_rotation(hp, [t.pitch, t.yaw, t.roll]);
        }
    }

    fn render_player_pre(
        &self,
        _host: &dyn ClientHost,
        event: &mut RenderPlayerPreEvent<'_>,
    ) -> Flow {
        DRAWN_PLAYER.store(event.player.id.wrapping_add(1), Ordering::Relaxed);
        Flow::Continue
    }

    fn render_player_post(&self, _host: &dyn ClientHost, _event: &mut RenderPlayerPostEvent<'_>) {
        DRAWN_PLAYER.store(0, Ordering::Relaxed);
    }

    fn render_arm(&self, _host: &dyn ClientHost, event: &mut RenderArmEvent<'_>) -> Flow {
        hide_first_person(event.player, event.left, false)
    }

    /// Held items only; the arm is `render_arm`'s. The API does not say which arm is the main
    /// one, so the main hand is taken as the right.
    fn render_hand(&self, _host: &dyn ClientHost, event: &mut RenderHandEvent<'_, '_>) -> Flow {
        if event.render.stack.is_none() {
            return Flow::Continue;
        }
        hide_first_person(event.render.player, event.render.hand == Hand::Off, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_person_modes_pick_arms_and_items() {
        let c = FirstPersonConfiguration {
            show_right_arm: true,
            show_left_arm: false,
            ..Default::default()
        };
        assert!(!hides(FirstPersonMode::None, c, true, false));
        assert!(hides(FirstPersonMode::Disabled, c, false, true));
        assert!(hides(FirstPersonMode::ThirdPersonModel, c, false, false));
        assert!(!hides(FirstPersonMode::VanillaHands, c, false, false));
        assert!(hides(FirstPersonMode::VanillaHands, c, true, false));
        assert!(!hides(FirstPersonMode::VanillaHands, c, true, true));
    }
}
