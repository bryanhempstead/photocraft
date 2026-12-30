//! The shape a line of type takes: along a path, stretched into an outline, with places puffed up
//! or pinched in. Pure data, applied to the glyph outlines by `photocraft_text::form`; the text
//! itself stays as typed.

use serde::{Deserialize, Serialize};

use crate::Path;
use crate::pattern_fill::choices;

choices! {
    /// What the text follows ([`FormKind::is_path`]) or fills ([`FormKind::is_fill`]).
    FormKind {
        #[default]
        Straight = "straight", "Straight";
        Arch = "arch", "Arch";
        Circle = "circle", "Circle";
        Wave = "wave", "Wave";
        SCurve = "sCurve", "S-Curve";
        Spiral = "spiral", "Spiral";
        Slope = "slope", "Slope";
        HeartLine = "heartLine", "Heart Line";
        SquareLine = "squareLine", "Square Line";
        /// Along [`TextForm::line`].
        MyLine = "myLine", "My Line";
        FillCircle = "fillCircle", "Circle";
        FillOval = "fillOval", "Oval";
        FillHeart = "fillHeart", "Heart";
        FillDiamond = "fillDiamond", "Diamond";
        FillShield = "fillShield", "Shield";
        FillHexagon = "fillHexagon", "Hexagon";
        FillBanner = "fillBanner", "Banner";
        FillStar = "fillStar", "Star";
        /// Into [`TextForm::line`].
        MyShape = "myShape", "My Shape";
    }
}

impl FormKind {
    pub fn is_fill(self) -> bool {
        use FormKind::*;
        matches!(self, FillCircle | FillOval | FillHeart | FillDiamond | FillShield | FillHexagon | FillBanner | FillStar | MyShape)
    }
    pub fn is_path(self) -> bool {
        self != FormKind::Straight && !self.is_fill()
    }
    /// Uses the user's own path.
    pub fn is_own(self) -> bool {
        matches!(self, FormKind::MyLine | FormKind::MyShape)
    }
    /// Runs around something: how far round and from where can be set.
    pub fn is_round(self) -> bool {
        use FormKind::*;
        matches!(self, Circle | Spiral | HeartLine | SquareLine)
    }
}

/// A round place on the text that is puffed up (`power` above 0) or pinched in.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FormSpot {
    /// -1..=1 each way of the box the text has without spots.
    pub at: [f64; 2],
    /// Radius in line heights.
    pub size: f64,
    /// -1..=1.
    pub power: f64,
}

impl Default for FormSpot {
    fn default() -> Self {
        FormSpot { at: [0.0; 2], size: 1.0, power: 0.6 }
    }
}

/// Most spots on one text.
pub const MAX_SPOTS: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextForm {
    pub kind: FormKind,
    /// -1..=1: how strongly it bends; for a fill, 0..=1 of the way into the shape.
    pub bend: f64,
    /// Degrees the text takes up of the way round.
    pub round: f64,
    /// Degrees clockwise it is moved along from the top; along an open line, 360 is its length.
    pub start: f64,
    /// Waves along the text.
    pub waves: f64,
    /// Line heights the letters stand off the line.
    pub lift: f64,
    /// Letters on the other side of the line, to read along the bottom.
    pub inside: bool,
    /// Letters bend with the line instead of only turning.
    pub bend_letters: bool,
    /// Letters stay upright, like stairs.
    pub upright: bool,
    /// The user's own line or shape, in text space (before the layer's transform).
    pub line: Option<Path>,
    pub spots: Vec<FormSpot>,
}

impl Default for TextForm {
    fn default() -> Self {
        TextForm {
            kind: FormKind::Straight,
            bend: 0.5,
            round: 300.0,
            start: 0.0,
            waves: 1.0,
            lift: 0.0,
            inside: false,
            bend_letters: false,
            upright: false,
            line: None,
            spots: Vec::new(),
        }
    }
}

impl TextForm {
    /// Leaves the text as it was typed.
    pub fn is_plain(&self) -> bool {
        self.kind == FormKind::Straight && self.spots.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_every_kind_is_one_sort() {
        let f = TextForm { kind: FormKind::Wave, spots: vec![FormSpot::default()], ..Default::default() };
        assert_eq!(serde_json::from_str::<TextForm>(&serde_json::to_string(&f).unwrap()).unwrap(), f);
        assert_eq!(serde_json::from_str::<TextForm>("{}").unwrap(), TextForm::default());
        for k in FormKind::ALL {
            assert_eq!(serde_json::to_value(k).unwrap(), k.key());
            assert_eq!([*k == FormKind::Straight, k.is_path(), k.is_fill()].iter().filter(|v| **v).count(), 1);
        }
    }
}
