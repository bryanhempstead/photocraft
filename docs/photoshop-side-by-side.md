# PhotoCraft next to Photoshop 2026

Started 2026-12-25. The same steps run in both apps on made-up documents, and the results are compared: layer order,
nesting, bounds, clipping, selection, canvas size, pixels.

Last run 2026-12-30, with the scripts in `tools/ps-side-by-side`: boards 47 of 50 the same, stacking and merging 35 of 36,
moving and transforming 36 of 41, drawn selections and Select > Modify the same apart from soft edges on curves, Magic Wand
the same. What is left:

- three board cases differ only in the word "copy" in a layer's name (kept, it is clearer), one layer case only in the error text
- a rotated or skewed edge can end one pixel earlier or later (three cases)
- a board moved onto free layers: Photoshop's canvas grows further down than ours
- cut a whole layer, then paste: Photoshop refills the emptied layer, PhotoCraft adds a new one
- Grow and Similar with a tolerance of 0 and many colors selected: Photoshop picks fewer pixels than we do; every other tolerance is the same

How sure each line is:

- **measured**: Photoshop 2026 ran the steps by script and its answer is what PhotoCraft now does
- **known**: Photoshop's documented or remembered behavior, not measured in this round
- the last column says whether PhotoCraft's side is fixed and what checks it

## Artboards

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Layer moved off every board | goes to the top of the whole stack | landed just above its old board | fixed (`nest.rs`) | measured |
| Moving a layer that others are clipped to | the clipped ones change board with it | they stayed behind | fixed | measured |
| Moving a clipped layer away alone | it leaves and is released | stayed clipped to whatever was below | fixed | measured |
| Board moved, resized or added over loose layers | takes them in, any overlap | ignored them | fixed (`settle`) | measured |
| Layers fully outside a shrunk board | leave the board | stayed, invisible | fixed | measured |
| Duplicate, ⌘J or paste of a board | lands 100 px right of the original | landed exactly on top of it | fixed | measured |
| Layer or board moved past the canvas | canvas grows, on every side | only sometimes, right and bottom | fixed (`fit_canvas`) | measured |
| New board | goes just above the active layer's board | went on top | fixed | measured |
| Loose layer grazing a board | joins only with more than a tenth of it on the board | joined at any overlap | fixed | measured (10, 12, 15 px of 100) |
| Several layers copied | the copies go together above the topmost original | each went above its own original | fixed | measured |
| Deleting the bottom board | the next layer up is picked | its board was picked | fixed | measured |
| Name of a copy made inside a board | sometimes no "copy" at the end | always "copy" | left: clearer | measured |

## Selecting and moving

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Move tool, drag from an empty spot (Auto-Select) | draws a box that picks the layers it touches | moved whatever was picked | fixed (`layer.pickIn`) | known |
| Move tool inside a selection; arrow keys | moves only the selected pixels | moved the whole layer | fixed | known |
| Auto-Select: Group on a board | picks the group | picked the whole board | fixed | known |
| Paste | centered on the selection, else the board, else the view | kept the old position | fixed | measured |
| Pasted layers | keep their name | got a new one | fixed | measured |

## Selections

Every shape drawn in both apps on a 200 px canvas, filled, exported and compared pixel by pixel.

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Rectangle add, subtract, intersect; lasso; Inverse | | the same pixels | nothing to fix | measured |
| Contract | corners cut at 45°, rounded down | the same on rectangles, off on curves | fixed | measured |
| Feather | blur as wide as the number typed | half as wide | fixed | measured, within 3 of 255 |
| Border | a soft band fading out on both sides | a hard band, half as wide | fixed | measured, exact at 1, 4, 7, 10, 20 |
| Smooth | crisp, by majority of the square around each pixel | left a blurry rim | fixed | measured, exact |
| Expand | corners cut at 45° | round corners | fixed | measured, exact from 1 to 25 |
| Magic Wand: which colors count | each channel within the tolerance, and also the halved differences between channels | each channel only, so it took too much | fixed (rule below) | measured, exact on 100,000 pixels |
| Magic Wand: soft edge | only pixels just outside, by how close their color is | blurs both sides by shape | fixed | measured, close but not exact |
| Similar, Grow | from the lowest to the highest value selected (channels and their differences), the tolerance beyond both | each channel only | fixed, no pixel off on 10 of 11 tests | measured |
| Ellipse edge | a slightly softer edge | up to 42 of 255 off on edge pixels only | left: not visible | measured |

Magic Wand rule: with `o(c) = [(r-g)>>1, (g-b)>>1, (b-r)>>1]` taken on the actual colors (not on the difference), a pixel
matches when `max(|c - seed|, 2 * |o(c) - o(seed)|) <= tolerance`. Soft edge: the 8 neighbors outside
the region fade out over twice their average distance past the tolerance, at most 255 levels.

## Pointers

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Lasso, wand, eyedropper, bucket, pen, slice, note, white arrow | the tool itself is the pointer | crosshair | fixed, drawn from our own icons | known |
| Option with a brush | eyedropper | crosshair | fixed | known |
| Inside a selection | arrow with a small box, or scissors when pixels move | four-way arrow | fixed | known |

## Layers panel

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Opacity, fill, blend mode, locks with several layers picked | change all of them | changed one | fixed | known |
| Create Clipping Mask with several picked | clips all | clipped one | fixed | measured |
| Release Clipping Mask | also releases the clipped layers above | released one | fixed | measured |
| Bring Forward and friends with several picked | gathers them, then moves the block | moved one | fixed | measured |
| Delete | picks the layer below in the same group | picked something else | fixed | measured |
| Ungroup | leaves all the children picked | picked one | fixed | measured |
| Merge on a group or board | one layer with its name | refused or renamed | fixed | measured |
| Merge Visible | lands where the active layer was, with its name | went to the bottom | fixed | measured |
| Convert to Smart Object with several picked | one smart object with all of them | converted only one | fixed | measured |
| Moving a layer in the stack past a group's edge | steps out of the group | stopped or jumped | fixed | measured |
| New layer between a base and its clipped layers | becomes clipped too | broke the clipping group | fixed | measured |

## Transform

| What | Photoshop | PhotoCraft before | Now | Basis |
|---|---|---|---|---|
| Free Transform, flips and turns with several picked | all together, about their shared box | only one layer | fixed | measured |
| Scaling a straight-edged layer | lands on whole pixels, crisp edges | a soft 1 px rim | fixed (`snap_box`) | measured |
| Scaling a board | the board and its layers scale | only the layers | fixed | measured |
| Option-scaling about a moved reference point | that point stays put | the box jumped | fixed | known |
| Options bar | reference point grid and skew | missing | added (horizontal skew only) | known |

## Formats

Two documents (layers with clipping, a group and opacity; two artboards with a hidden layer) saved by each app and
opened in the other. Pixels, layer order, names, bounds, opacity, clipping and visibility were compared.

| Format | PhotoCraft file in Photoshop | Photoshop file in PhotoCraft |
|---|---|---|
| PSD, PSB | the same | the same, every pixel |
| TIFF with layers | Photoshop refused it; fixed (an empty mask block and swapped Blend If bytes) | the same, every pixel |
| PNG, WebP | the same | the same; a see-through picture now opens as "Layer 1", not "Background" |
| JPG | the same picture; resolution fixed (see below) | the same, but the resolution was lost; fixed |
| JPEG XL | the same picture | Photoshop doesn't write layers to it; not compared this way |
| PDF | artboard export only | PhotoCraft can't open PDF: not fixed |

- **JPG resolution.** Photoshop keeps it only in the camera data (EXIF) and trusts that first. PhotoCraft ignored it
  when opening (300 became 72) and left the old number there when saving. Both fixed.
- **Blend If in TIFFs from Photoshop** was also read backwards. Fixed; TIFFs PhotoCraft wrote before still open right.
- **WebP and JPEG XL** don't keep the resolution when PhotoCraft saves them. Not fixed.
- **Color profile.** A new PhotoCraft document carries no profile and means standard sRGB; Photoshop tags its own. The
  colors look the same. Left as it is.
- Photoshop author, title, copyright and keywords: read from the file's own data; not compared field by field.
