# PhotoCraft next to Photoshop

The same steps on made-up documents in both apps, and the differences. Findings: `docs/photoshop-side-by-side.md`.

    cargo build -p photocraft-cli
    python3 tools/ps-side-by-side/boards.py      # artboards
    python3 tools/ps-side-by-side/layers.py      # stacking, clipping, merging
    python3 tools/ps-side-by-side/moves.py       # moving, copying, transforming
    python3 tools/ps-side-by-side/selections.py  # drawn selections, pixel by pixel
    python3 tools/ps-side-by-side/modify.py      # Select > Modify
    python3 tools/ps-side-by-side/wand.py        # Magic Wand, Grow, Similar
    python3 tools/ps-side-by-side/grow.py        # the rule Grow and Similar follow

Needs a Mac with Photoshop and Python with Pillow. It opens Photoshop and closes only its own documents. Photoshop's answers
are kept in `target/ps-side-by-side/pscache` (delete that folder after changing `steps.jsx`); the last three take `-pc` to
use Photoshop's earlier pictures.
