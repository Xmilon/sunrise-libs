//! oωo: owo-ui's layout tree, components, XML models, screens and HUD, on Sunrise's public mod API.
//! Nothing is drawn or hooked per frame until a mod opens a screen, adds an overlay or a HUD
//! component.
#![deny(unsafe_code)]

mod components;
mod containers;
mod layout;
mod screen;
mod xml;

pub use components::*;
pub use containers::*;
pub use layout::*;
pub use screen::{Hud, OwoScreen, on_screen};
pub use xml::{Model, ModelError, model};

use mod_api::{
    AddClientReloadListenersEvent, ClientHost, ClientReloadListenerContext, Hooks,
    RegisterGuiLayersEvent, RegistrationContext, ScreenInitPostEvent,
};

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn add_client_reload_listeners(
        &self,
        cx: &dyn ClientReloadListenerContext,
        event: &mut AddClientReloadListenersEvent<'_>,
    ) {
        xml::register(cx, event);
    }

    fn register_gui_layers(
        &self,
        _cx: &RegistrationContext,
        event: &mut RegisterGuiLayersEvent<'_>,
    ) {
        screen::register_hud(event.layers);
    }

    fn screen_init_post(&self, _host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
        screen::mount(event.screen, event.widgets);
    }
}
