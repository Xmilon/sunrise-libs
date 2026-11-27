//! The loaded models and animations, published by client reload listeners, and a log-once helper.
use crate::{
    anim::{Animation, AnimationFile, parse_animations},
    geo::{GeoModel, ParseError, parse_geo},
};
use mod_api::{
    ClientReloadContext, ClientReloadListener, ClientReloadListeners, FileToIdConverter,
    Identifier, ReloadResourceError,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, RwLock},
};

/// One map per source folder, so a reload replaces only what its folder held.
pub(crate) struct Store<T>(RwLock<Vec<(&'static str, HashMap<String, Arc<T>>)>>);

impl<T> Store<T> {
    const fn new() -> Self {
        Self(RwLock::new(Vec::new()))
    }

    fn set(&self, source: &'static str, files: HashMap<String, Arc<T>>) {
        let mut all = self.0.write().unwrap_or_else(|e| e.into_inner());
        all.retain(|(s, _)| *s != source);
        all.push((source, files));
    }

    fn get(&self, id: &str) -> Option<Arc<T>> {
        let all = self.0.read().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .rev()
            .find_map(|(_, files)| files.get(id).cloned())
    }

    fn all(&self) -> Vec<Arc<T>> {
        let all = self.0.read().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .flat_map(|(_, files)| files.values().cloned())
            .collect()
    }
}

static MODELS: Store<GeoModel> = Store::new();
static ANIMATIONS: Store<AnimationFile> = Store::new();

/// A loaded model by file id: `<namespace>:<path>` of `assets/<ns>/geckolib/models/<path>.geo.json`
/// (or `assets/<ns>/geo/<path>.geo.json`).
pub fn model(id: &str) -> Option<Arc<GeoModel>> {
    MODELS.get(id)
}

/// A loaded animation by its name (`animation.gecko.walk`), from any loaded animation file.
pub fn find_animation(name: &str) -> Option<Arc<Animation>> {
    ANIMATIONS
        .all()
        .iter()
        .find_map(|f| f.animations.get(name).cloned())
}

struct Loader<T: 'static> {
    source: &'static str,
    store: &'static Store<T>,
    parse: fn(&str, &[u8]) -> Result<T, ParseError>,
}

impl<T: Send + Sync + 'static> ClientReloadListener for Loader<T> {
    fn prepare(
        &self,
        context: &ClientReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let mut files = HashMap::new();
        for id in context.list() {
            let Some(bytes) = context.read(id) else {
                continue;
            };
            // A file that won't parse is logged and skipped; the rest still load.
            match (self.parse)(&id.to_string(), bytes) {
                Ok(parsed) => {
                    files.insert(id.to_string(), Arc::new(parsed));
                }
                Err(error) => log::error!("geckolib: refused {error}"),
            }
        }
        let (store, source) = (self.store, self.source);
        Ok(Box::new(move || store.set(source, files)))
    }
}

fn add<T: Send + Sync + 'static>(
    listeners: &mut dyn ClientReloadListeners,
    name: &str,
    directory: &str,
    extension: &str,
    loader: Loader<T>,
) {
    let (Ok(id), Ok(converter)) = (
        Identifier::parse(name),
        FileToIdConverter::new(directory, extension),
    ) else {
        return;
    };
    let model_manager = listeners.get_last_vanilla_listener().clone();
    if let Err(e) = listeners.add_listener(id.clone(), converter, Arc::new(loader)) {
        log::warn!("geckolib: listener {name}: {e:?}");
    // Models and animations load before the model manager bakes, so item models can find them.
    } else if let Err(e) = listeners.add_dependency(id, model_manager) {
        log::warn!("geckolib: ordering {name}: {e:?}");
    }
}

pub(crate) fn register(listeners: &mut dyn ClientReloadListeners) {
    let models = |source| Loader {
        source,
        store: &MODELS,
        parse: parse_geo,
    };
    let anims = |source| Loader {
        source,
        store: &ANIMATIONS,
        parse: parse_animations,
    };
    add(
        listeners,
        "geckolib:models",
        "geckolib/models",
        ".geo.json",
        models("geckolib/models"),
    );
    add(listeners, "geckolib:geo", "geo", ".geo.json", models("geo"));
    add(
        listeners,
        "geckolib:animations",
        "geckolib/animations",
        ".animation.json",
        anims("geckolib/animations"),
    );
    add(
        listeners,
        "geckolib:animations_root",
        "animations",
        ".animation.json",
        anims("animations"),
    );
}

/// Log `message` the first time `key` is seen: a draw path runs every frame.
pub(crate) fn warn_once(key: &str, message: impl FnOnce() -> String) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get_or_insert_with(HashSet::new).insert(key.to_owned()) {
        log::warn!("geckolib: {}", message());
    }
}
