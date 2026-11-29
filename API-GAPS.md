# Library ports: mixins vs originals, and the API gaps they hit (2026-11-27)

All pinned to SDK ba1f24e. Ours count `[[native.mixin]]` entries; originals count their
`*.mixins.json` entries (common/main config).

| Library | Original mixins | Sunrise port mixins | Game module |
|---|---:|---:|---|
| owo-lib (owo-ui) | 101 | 0 | no |
| Trinkets (Ari's port) | 20 | 0 | no |
| playerAnimator | 17 | 0 | no |
| GeckoLib | 17 | 0 | no |
| PlayerAnimationLibrary | 15 | — (not built) | — |
| Curios | 9 | — (spec only) | — |

No mixin was needed. Where an original used a mixin, the port either used an existing hook or
dropped the feature. The dropped ones are the API gaps below, each one a candidate general mod API
PR with its vanilla/NeoForge anchor (Ari's rule).

## Gaps, grouped into possible API additions

### A. Entity / player model rendering (playerAnimator, PAL, GeckoLib)
1. **Held-item parts in the humanoid pose** (`HumanoidPose` has no right/left item transforms).
   Anchor: `ItemInHandLayer` / `ArmedModel.translateToHand`.
2. **Whole-body rotation in the pose** (only per-part offsets). Anchor: `LivingEntityRenderer.setupRotations`.
3. **Main arm in `render_hand`** (side of held item unknown). Anchor: `Player.getMainArm`, `RenderHandEvent.getHand`.
4. **Draw the player model in first person** (animated arms/body in first person). Anchor: NeoForge `RenderHandEvent` + `PlayerRenderer.renderRightHand/LeftHand`.
5. **Mesh bend / deform for model parts** (playerAnimator's bend). Anchor: none in vanilla; may be Extras-only.
6. **Per-layer render type in `model_part`** (translucent, emissive, cutout). Anchor: `RenderType.entityTranslucent`, `eyes`.
7. **Bone/part world matrix out of a draw call** (attach items, particles, passengers to bones). Anchor: `ModelPart.translateAndRotate` + `PoseStack.last()`.
8. **Worn equipment in `EntityRenderState`** (armour renderers). Anchor: `HumanoidRenderState.headEquipment/chestEquipment/...`.
9. **Per-stack state for special item renderers** (`extract_argument` gives the item type only). Anchor: `SpecialModelRenderer.extractArgument(ItemStack)`.

10a. **Vanilla living-renderer behaviour for mod renderers** (death tip-over, hurt/white-flash overlay, head look; a replacement renderer must redo them). Anchor: `LivingEntityRenderer.setupRotations`, `getOverlayCoords`.
10b. **Constructors / `..Default` for `Keyframe` and `PayloadId`** (`check` warns field-by-field construction breaks on a new SDK field).

GeckoLib port confirmed 0 mixins, no game module (9abc8ec; in-game test passed at b4f815d); its gaps are A6, A7, A8, A9, 10a, 10b. Confirmed in game: A9 (item type only), A8 (armour `worn` predicate); A6, A7, 10a from code only.

Dev runs: prepared resources at `~/.local/share/sunrise/launcher/versions/dev-2026-11-26-ba1f24e` (worktree copies are output version 8 and refused).

### B. UI (owo)
10. **Game item tooltip from a draw call** (`renderTooltip(font, stack, x, y)`). Anchor: `GuiGraphics.setTooltipForNextFrame(Font, ItemStack, ...)`.
11. **Item id → item key from a client host** (`item_key` not public). Anchor: `BuiltInRegistries.ITEM.get`.
12. **Blur draw call**. Anchor: `GuiGraphics.blurBeforeThisStratum` / `Screen.renderBlurredBackground`.
13. **Focus navigation for mod widgets** (Tab / controller). Anchor: `ComponentPath`, `FocusNavigationEvent`.
14. **Text-edit selection highlight and caret placement** in `TextEdit`. Anchor: `MultilineTextField` / `EditBox.setHighlightPos`.
15. The vanilla widget set itself (Checkbox, CycleButton, Slider, lists, tabs, layouts): earlier list.

16a. **Extra slots in the player inventory menu** (Trinkets/Curios real slots: shift-click, drag, number keys, recipe viewers) and a server-side setter for a menu's carried stack. Anchor: `InventoryMenu` + `AbstractContainerMenu.addSlot`, `setCarried`.

### C. Animation playback
16. **Client tick for remote players** confirmed or a dedicated per-entity client tick hook (playerAnimator relies on `player_tick_pre` for remote players). Anchor: `ClientLevel.tickEntities`.

## Proposed order
1. B10, B11, A1, A3, A8 (small, unblock the most).
2. A2, A6, A7, A9, B13, B14.
3. A4 first-person model; A5 bend only as an Extra if owners want it.
