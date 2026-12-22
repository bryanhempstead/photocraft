# Progress — Bryan's PhotoCraft (his copy of storytold/photocraft, ~/crafts/photocraft)

Bryan wants PhotoCraft to work like his Photoshop 2026: his shortcuts, actions, brushes, patterns, swatches, guides,
a shortcut editor in settings, and devices (Logi MX Creative Console) that drive it by keystroke.
Rules are in AGENTS.md (never crash, everything is a command, *Fork rules*). Since 2026-10-09 this is his own fork: Adobe SDKs / C deps
and the Adobe colour data on his Mac are allowed at runtime, nothing Adobe committed. This board is for his changes.
Commit on `main`; `origin` = github.com/bryanhempstead/photocraft (his fork), `upstream` = storytold.

## Open
- [x] (plugins agent, 2026-12-22, uncommitted on main) **His Photoshop plug-ins as built-in filters.** `filter.pixelate.dither` (Filter ▸ Pixelate ▸ Dither…, DitherTone-style: Floyd-Steinberg / Atkinson / Sierra / Stucki / Burkes diffusion, Bayer 2/4/8, 45° halftone, noise; tonal duotone with dark/light colors or per-channel grade; scale, levels, black/white/midtones, invert, amount) and `filter.noise.skinSmoothing` (Filter ▸ Noise ▸ Skin Smoothing…, Portraiture-style: surface blur through a soft YCbCr skin mask, keeps a texture share). Code: `crates/algo/src/photo_fx.rs`, wired in algo `lib.rs`, engine `filters_ext.rs`, `menu_catalog.rs`. Tests: algo photo_fx 3, engine `photo_lab_filters_run_change_pixels_and_undo`; clippy + ui-egui lib green; looked at a real-photo render. These are look-alikes, not ports: DitherTone (UXP .ccx, bundled JS) and Portraiture (binary) were not decompiled. Left: his Portraiture/DitherTone saved presets, DitherTone's pre-blur/sharpen/denoise, palette/indexed grade, an action step that calls the new filters; actions interpreter (below).
- [ ] (folds agent, 2026-11-23, branch `agent-folds` in ~/crafts/pc-folds, not merged) **Every list / section folds,
  remembered** (Bryan's rule, SOUL 11-23). One map `Preferences.folds` (engine prefs.rs, section id → open, saved and
  three-way merged with the preferences), mirrored into the egui context each frame (`crate::folds::sync` at the top
  of `ui`); helpers `folds::header(_or)` / `label` / `label_with` / `chevron` / `toggle_on_click(_or)`; commands
  `ui.fold {id, open?}` (no open = toggle) and `ui.folds` (folded, saved, onScreen) in `UI_COMMANDS`. Default open
  (preset folders after the first, Camera Raw sections after Light and action steps keep starting closed). Made
  remembered: Properties sections, Document Properties, preset panel folders, Brushes panel + brush picker groups
  (shared fold; `brushes_panel.collapsed` stays as a session override), action sets, Camera Raw sections. Made
  foldable: Swatches user groups, Preferences › Performance › Graphics, Keyboard Shortcuts editor menus, Export As
  (File Settings, Image Size), Save for Web Image Size, Print groups, New Document presets / details, Measurement Log,
  Notes, Modifier Keys, Timeline and Glyphs panels (title row), Style Options, Check Spelling suggestions, Layer
  Style ▸ Styles groups, Mixer Brush options, Adjustments grid, Liquify option groups, Adaptive Wide Angle
  Correction / Constraints, Fill Blending, Camera Raw sub-groups (white balance, vignetting, grain, sharpening, noise,
  grading wheels). Checked, nothing to fold (no group headings; dock groups already fold): adjust and filter dialogs,
  color range, smart objects, comps, channels, variables, plugins, jobs, gallery. Tests: `folds::tests` (command +
  preferences save/load, folded sections hidden; `PHOTOCRAFT_TEST_SHOTS=<dir>` writes screenshots). Verified:
  ui-egui --lib 818 green, clippy --all-targets -D warnings green, engine `prefs_usage` green, screenshots looked at
  (Export As, Print). Left: merge; not tried in the running app; Swatches/Gradients/Patterns dock panels' own folders
  use preset_panels (covered); Preferences dialog pages are pages, not folds.

- [ ] (labels agent, 2026-11-23, branch `agent-labels` in ~/crafts/pc-labels, not merged) **Whole-word labels +
  color.** Bryan's rule (SOUL 11-23): labels spell every word out, lowercase, periods for spaces, "color" never
  "colour". Prefs sidebar shrt. → shortcuts., mouse row fwd. → forward. (the rest of PhotoCraft mirrors Photoshop's
  Title Case and is left alone); colour → color in every string literal (comments/identifiers untouched).
  Verified: `cargo test --release -p photocraft-ui-egui --lib` 816 green, clippy -D warnings green. Left: merge.
  Not foldable yet (Bryan's other 11-23 rule, every list/section collapsible + remembered): see the labels agent's
  report — Properties sections / Document Properties / preset folders / brush groups / action sets fold but aren't
  remembered; Swatches groups, Shortcuts editor groups, Export/Print/Liquify/Wide Angle/New Document sections can't fold.
- [ ] (colour agent, 2026-10-09) Next colour work, by measured size (tools/ps-compare on corpus/photoshop): Color Balance (rgb8 mean ΔE 6.0: Photoshop's is an exact per-channel LUT — proven, output channel depends only on its input channel — but the slider→LUT formula needs more samples), Vibrance (2.9), Brightness/Contrast legacy (1.5), 32-bit adjustments (levels/exposure/hue-sat 6–8), CMYK/Lab adjustments (8+). **Bryan could help**: save 3–4 small PSDs with Color Balance / Vibrance at different slider settings (Maximize Compatibility on) into the corpus — each one pins the formula.
- [ ] (colour agent) Camera Raw in PhotoCraft (crates/raw/develop.rs) uses the DNG ColorMatrix → linear ProPhoto, no Adobe Standard DCP / ACR tone curve: once LightCraft's dng-sdk-sys + DCP path lands, port it here (fork rules allow).
- [x] (colour agent, 2026-10-09) Photoshop colour match round 1 — 95f75b0 (fork rules), 285b43e (tools/ps-compare + cms-compare), 17f5123 (knockout, colorize, B&W tint), 0fb6117 (Color Settings from Photoshop), 945c273 (corpus floors psd-tools 237, photoshop 135)
- [ ] Run the real migration into his settings once he says so (quit PhotoCraft first):
      `target/release/photocraft-cli migrate-photoshop` (or `cargo run --release -p photocraft-cli -- migrate-photoshop`) — defaults: newest PS settings folder → ~/Library/Application Support/Photocraft
- [x] (actions agent, 2026-12-22, uncommitted) ActionDescriptor interpreter: `photoshop_cmds/atn_play.rs` compiles select/set/make/duplicate/move/delete/show/hide/transform/fill/Levels/Curves/Hue/Balance/Mixer/Gradient Map/canvas size/convert mode/selection add+subtract/Crystallize/Pointillize/Ripple/Plaster/Glass/Blur Gallery (field blur + grain look-alike in `atn_grain.rs`)/Paste/Stop/nested Play at import time into plain commands or the hidden `actions.psStep` (resolves layers by ordinal/name against the live document at play time; recorded layer ids are ignored; Select Forward/Backward wraps like Photoshop). Dry-run on his palette: 427 -> 9 unsupported of 529 steps; 22 of 24 actions import with 0 unsupported and the custom CUTOUT/NOISE/GLASS ones run end to end on a real photo.
- [ ] Actions still unsupported (9 steps): Select smart-filter mask channel (`filterMask`, x4, both GLASS STEAMED actions), Move layer to absolute index (`indx`, x2, Mixer Brush), Save (x1, Save as Photoshop PDF), Set background layer property `Bckg` (x1, Mixer Brush), Transform with rotation/skew (x1, CUTOUT FINAL; plays with skipUnsupported). Needs a layer to play on: Vignette (selection), Cast Shadow / Water Reflection (type layer), GLASS (a shape layer to delete), TEST CUTOUT 2 ends with Ripple on a group (refused, as in Photoshop). Unverified vs Photoshop: Blur Gallery grain is a look-alike, Transform pivot (QCSt) reading, GLASS SHAPE step `Usrs:false` leaves the glass full-canvas, layer-style Scl ignored.
- [ ] Logi MX Creative Console: build a PhotoCraft profile (bundle id ai.storyteller.photocraft) from tools/devices/README.md
- [ ] Missing tools his shortcuts name: Selection Brush (L), Remove (J), Curvature Pen (P), Star (U), Perspective Crop, Frame, Color Sampler, Red Eye…; layer styles (.asl) import
- [x] (ps-migrate agent, 2026-10-08) Photoshop migration: shortcuts (.kys) + keymap.json + shrt. editor, actions (.atn), brushes, patterns, swatches, guides; device commands + keys; app.place bridge — e0b5bf8, 287d3b6, 48f961c

## Notes for the next agent
- (colour agent, 2026-10-09) **Measuring colour vs Photoshop**: `cargo build --release -p photocraft-ps-compare`, then
  `target/release/ps-compare --out DIR [--baseline OLD/report.json] <psd|dir>…` (layers rendered by PhotoCraft vs the merged
  composite Photoshop stored in the file → ΔE2000 per file + per feature, PS|ours|ΔE panels) and
  `target/release/cms-compare SRC.icc DST.icc relative bpc …` (photocraft-cms vs Little CMS). Corpora: `corpus/photoshop`
  and `corpus/psd-tools` (gitignored; fetch at the pins). Bryan's 41-file sample (copies) sat in the colour agent's scratchpad
  `ps-match/files`: 40/41 already matched (mean ≤ 0.5); NastyCopy (knockout + colorize) 3.30 → 0.31.
- (colour agent) photocraft-cms matches Little CMS to ≤ 0.24 mean ΔE on every pair tried (sRGB/AdobeRGB/ProPhoto/P3/Studio
  Display/SWOP/FOGRA39/Dot Gain 20%, rel+BPC and perceptual) — no need to swap CMMs. The real gap was Color Settings:
  PhotoCraft's working CMYK/Gray were synthetic "coated-cmyk"/sGray vs his Photoshop's U.S. Web Coated (SWOP) v2 / Dot Gain 20%
  (Image › Mode › CMYK look ΔE 5.0 mean / 12.9 p95; untagged gray 4.7). `crates/engine/src/photoshop_color.rs` reads
  Photoshop's `Color Settingscsf` at runtime: specs `photoshop-rgb|cmyk|gray`, command `edit.colorSettings.importPhotoshop`,
  and the desktop app adopts them at launch when PhotoCraft's Color Settings are still the defaults (prefs_ui::load).
- Photoshop migration (2026-10-08): engine `crates/engine/src/photoshop_cmds*` (file.migrateFromPhotoshop, edit.keyboardShortcuts.importKys,
  actions.importAtn), presets/swatches.rs (swatches.*, view.guideLayout.presets), psd atn/aco/phry. CLI `migrate-photoshop`.
  Dry run on his real data (scratch config): 8 keys changed + 2 unbound + 5 extra keys, 24 actions, 105 brushes / 17 groups
  (28 stock skipped), 23 patterns (10 stock skipped), 2 swatches, 6 guide layouts. Device key table: tools/devices/README.md.
- file.migrateFromPhotoshop is refused over the control channel (ambient paths) by design; use the CLI or File menu.
