use crate::{MAP, entry, with_entry};
use curios::{SlotBackend, register_slot_backend};
use mod_api::{AttachmentKey, Compound, Holder, Host, ItemStack, Registrar, ServerHost};

const WORN: &str = "trinkets:worn";

struct Backend {
    ids: &'static [&'static str],
    key: AttachmentKey<Compound>,
}

impl Backend {
    fn worn(&self, host: &mut dyn Host, player: u128) -> Compound {
        self.key
            .get_existing(host, Holder::Player(player), |c| c.cloned())
            .ok()
            .flatten()
            .unwrap_or_default()
    }
}

impl SlotBackend for Backend {
    fn len(&self, _: &mut dyn Host, _: u128) -> usize {
        self.ids.len()
    }

    fn get(&self, host: &mut dyn Host, player: u128, index: usize) -> Option<ItemStack> {
        let worn = self.worn(host, player);
        ItemStack::from_nbt(&*host, entry(&worn, self.ids.get(index)?)?)
    }

    fn set(
        &self,
        host: &mut dyn ServerHost,
        player: u128,
        index: usize,
        stack: Option<ItemStack>,
    ) -> bool {
        let Some(id) = self.ids.get(index) else {
            return false;
        };
        let worn = self.worn(host, player);
        // A Trinkets stand-in for an item the game can't make: leave its entry alone.
        if entry(&worn, id).is_some_and(|t| ItemStack::from_nbt(&*host, t).is_none()) {
            return false;
        }
        let item = match stack.filter(|s| s.count() > 0) {
            Some(s) => match s.to_nbt(&*host) {
                Some(t) => Some(t),
                None => return false,
            },
            None => None,
        };
        let ok = self
            .key
            .set(host, Holder::Player(player), with_entry(worn, id, item))
            .is_ok();
        let _ = self.key.sync_data(host, Holder::Player(player));
        ok
    }
}

/// Gives each Curios slot type of `MAP` the Trinkets slots behind it.
pub(crate) fn register(r: &mut dyn Registrar) {
    let Ok(key) = r.attachment_key::<Compound>(WORN) else {
        eprintln!("[curios_trinkets_compat] {WORN} not declared; no Trinkets slots in Curios");
        return;
    };
    for (slot, ids) in MAP {
        register_slot_backend(
            slot,
            Box::new(Backend {
                ids,
                key: key.clone(),
            }),
        );
    }
}
