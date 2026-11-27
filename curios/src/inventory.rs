//! The worn stacks of one slot type and the rules that move them: resizing (data reloads, slot modifiers) and
//! death. Generic over the stack type so `cargo test` runs the rules without the game.
use crate::data::DropRule;

/// One slot type's stacks, as `curios:inventory` keeps them: `{stacks: [...], cosmetics: [...], renders: [...]}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored<S> {
    pub stacks: Vec<Option<S>>,
    pub cosmetics: Vec<Option<S>>,
    pub renders: Vec<bool>,
}

impl<S> Default for Stored<S> {
    fn default() -> Self {
        Self { stacks: Vec::new(), cosmetics: Vec::new(), renders: Vec::new() }
    }
}

impl<S> Stored<S> {
    /// Resizes to `size` slots (cosmetic slots only with `cosmetic`), keeping every stack that still has a slot in
    /// place; the stacks past the end come back, to be dropped at the wearer.
    pub fn resize(&mut self, size: usize, cosmetic: bool) -> Vec<S> {
        let mut over: Vec<S> = Vec::new();
        if self.stacks.len() > size {
            over.extend(self.stacks.drain(size..).flatten());
        }
        let csize = if cosmetic { size } else { 0 };
        if self.cosmetics.len() > csize {
            over.extend(self.cosmetics.drain(csize..).flatten());
        }
        self.stacks.resize_with(size, || None);
        self.cosmetics.resize_with(csize, || None);
        self.renders.resize(size, true);
        over
    }
}

/// What death does to one worn stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Drop,
    Destroy,
}

/// The fate of a stack in a slot with `rule` (the item's own rule first, when it has one other than DEFAULT),
/// under `keep_inventory`; a vanishing-cursed stack that would drop is destroyed.
pub fn fate(slot: DropRule, item: DropRule, keep_inventory: bool, vanishing: bool) -> Fate {
    let rule = if item == DropRule::Default { slot } else { item };
    let drop = |v| if v { Fate::Destroy } else { Fate::Drop };
    match rule {
        DropRule::Default if keep_inventory => Fate::Keep,
        DropRule::Default | DropRule::AlwaysDrop => drop(vanishing),
        DropRule::AlwaysKeep => Fate::Keep,
        DropRule::Destroy => Fate::Destroy,
    }
}

/// The slots of an entity in GUI order, each with its stacks: from a backend when one owns the slot type, else
/// from what is stored. This is what `CuriosInventory` shows.
pub fn gather<S>(
    order: &[&str],
    mut stored: impl FnMut(&str) -> Vec<Option<S>>,
    mut backend: impl FnMut(&str) -> Option<Vec<Option<S>>>,
) -> Vec<(String, Vec<Option<S>>)> {
    order.iter().map(|id| ((*id).to_owned(), backend(id).unwrap_or_else(|| stored(id)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growing_keeps_every_stack() {
        let mut s = Stored { stacks: vec![Some("a")], cosmetics: vec![], renders: vec![false] };
        assert!(s.resize(3, true).is_empty());
        assert_eq!(s.stacks, [Some("a"), None, None]);
        assert_eq!(s.cosmetics, [None, None, None]);
        assert_eq!(s.renders, [false, true, true]);
    }

    #[test]
    fn shrinking_hands_back_the_overflow() {
        let mut s = Stored { stacks: vec![Some("a"), None, Some("c")], cosmetics: vec![None, Some("x"), Some("y")], renders: vec![true; 3] };
        assert_eq!(s.resize(1, true), ["c", "x", "y"]);
        assert_eq!(s.stacks, [Some("a")]);
        assert_eq!(s.cosmetics, [None]);
        let mut t = Stored { stacks: vec![Some("a")], cosmetics: vec![Some("b")], renders: vec![true] };
        assert_eq!(t.resize(1, false), ["b"], "cosmetics go when the type loses them");
        assert_eq!(t.resize(0, false), ["a"]);
    }

    #[test]
    fn drop_rules_on_death() {
        use DropRule::*;
        assert_eq!(fate(Default, Default, false, false), Fate::Drop);
        assert_eq!(fate(Default, Default, true, false), Fate::Keep);
        assert_eq!(fate(Default, Default, false, true), Fate::Destroy, "curse of vanishing");
        assert_eq!(fate(AlwaysDrop, Default, true, false), Fate::Drop);
        assert_eq!(fate(AlwaysKeep, Default, false, true), Fate::Keep);
        assert_eq!(fate(Destroy, Default, true, false), Fate::Destroy);
        assert_eq!(fate(AlwaysDrop, AlwaysKeep, false, false), Fate::Keep, "the item's rule wins");
    }

    #[test]
    fn a_backend_owns_its_slot_type() {
        let got = gather(&["ring", "back"], |_| vec![Some("stored")], |id| (id == "back").then(|| vec![Some("from backend"), None]));
        assert_eq!(got[0], ("ring".to_owned(), vec![Some("stored")]));
        assert_eq!(got[1], ("back".to_owned(), vec![Some("from backend"), None]));
    }
}
