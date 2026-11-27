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
type Files<T> = Vec<(&'static str, HashMap<String, Arc<T>>)>;

pub(crate) struct Store<T> {
    live: RwLock<Files<T>>,
    /// Parsed in `prepare`, published by apply. The game bakes item models in the model
    /// manager's prepare, which runs before any apply, so a bake must see these.
    staged: RwLock<Files<T>>,
}

fn put<T>(all: &RwLock<Files<T>>, source: &'static str, files: Option<HashMap<String, Arc<T>>>) {
    let mut all = all.write().unwrap_or_else(|e| e.into_inner());
    all.retain(|(s, _)| *s != source);
    all.extend(files.map(|f| (source, f)));
}

fn find<T>(all: &RwLock<Files<T>>, id: &str) -> Option<Arc<T>> {
    let all = all.read().unwrap_or_else(|e| e.into_inner());
    all.iter()
        .rev()
        .find_map(|(_, files)| files.get(id).cloned())
}

impl<T> Store<T> {
    const fn new() -> Self {
        Self {
            live: RwLock::new(Vec::new()),
            staged: RwLock::new(Vec::new()),
        }
    }

    fn stage(&self, source: &'static str, files: HashMap<String, Arc<T>>) {
        put(&self.staged, source, Some(files));
    }

    fn set(&self, source: &'static str, files: HashMap<String, Arc<T>>) {
        put(&self.staged, source, None);
        put(&self.live, source, Some(files));
    }

    fn get(&self, id: &str) -> Option<Arc<T>> {
        find(&self.live, id)
    }

    /// The model a reload is about to publish if there is one, else the live one.
    fn get_for_bake(&self, id: &str) -> Option<Arc<T>> {
        find(&self.staged, id).or_else(|| self.get(id))
    }

    fn all(&self) -> Vec<Arc<T>> {
        let all = self.live.read().unwrap_or_else(|e| e.into_inner());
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

/// [`model`], but also a model parsed by a reload that has not published yet: what a bake during
/// that reload (an item model) needs.
pub(crate) fn model_for_bake(id: &str) -> Option<Arc<GeoModel>> {
    MODELS.get_for_bake(id)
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
        store.stage(source, files.clone());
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

#[cfg(test)]
mod tests {
    use super::*;

    /// In-game bug: an item model bakes in the model manager's prepare, before any apply, and
    /// found no geo model. A staged (prepared, unpublished) model must be visible to a bake only.
    #[test]
    fn a_bake_sees_models_staged_by_prepare_but_the_live_store_does_not() {
        let store: Store<u8> = Store::new();
        store.stage("a", HashMap::from([("m:x".to_string(), Arc::new(1))]));
        assert!(store.get("m:x").is_none());
        assert_eq!(store.get_for_bake("m:x").as_deref(), Some(&1));
        store.set("a", HashMap::from([("m:x".to_string(), Arc::new(2))]));
        assert_eq!(store.get("m:x").as_deref(), Some(&2));
        assert_eq!(store.get_for_bake("m:x").as_deref(), Some(&2));
        // The stage was consumed: a later reload that drops the file does not resurrect it.
        store.stage("a", HashMap::new());
        store.set("a", HashMap::new());
        assert!(store.get_for_bake("m:x").is_none());
    }
}
