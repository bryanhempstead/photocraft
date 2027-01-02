//! Mouse wheel and trackpad navigation over the canvas (#293).
//!
//! - Scrolling pans (Shift scrolls sideways; egui folds that in).
//! - Pinch, or ⌘/Ctrl + scroll, zooms around the pointer (egui's zoom gesture).
//! - ⌥/Alt + scroll zooms around the pointer in gentle steps, about 5% per wheel notch, as in
//!   Photoshop with Preferences › General › Zoom with Scroll Wheel off.
//! - With Zoom with Scroll Wheel on, a plain scroll zooms too.
//!
//! - Preferences › Enhanced Controls: Zoom with Trackpad Pinch off ignores the pinch (⌘ and ⌥
//!   scroll still zoom); Touch Gestures off ignores two-finger pan and zoom on touch screens.
//!
//! egui smooths a wheel notch over several frames, so the Alt state is taken from the wheel
//! events themselves and kept until the next wheel event: releasing Alt while the last notch
//! is still settling must not turn the rest of it into a pan.

use egui::{Context, Event, Id, Vec2};

/// Zoom factor of one wheel notch with ⌥/Alt held.
pub const ALT_NOTCH: f32 = 1.05;

/// What the wheel does to the view this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// Multiply the zoom by this factor around the pointer.
    Zoom(f32),
    /// Move the image by this many screen points (egui's content direction).
    Pan(Vec2),
}

/// Inputs of one frame's wheel gesture.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Smoothed scroll delta (points, content direction).
    pub scroll: Vec2,
    /// egui's pinch / ⌘-scroll zoom factor (1 = none).
    pub zoom_delta: f32,
    /// ⌥/Alt was held for the wheel gesture in progress.
    pub alt: bool,
    /// Preferences › General › Zoom with Scroll Wheel.
    pub zoom_with_wheel: bool,
    /// Points per wheel notch (egui's `line_scroll_speed`).
    pub notch: f32,
}

/// The view change for one frame of wheel input, if any.
pub fn classify(i: Input) -> Option<Wheel> {
    if i.zoom_delta.is_finite() && i.zoom_delta > 0.0 && i.zoom_delta != 1.0 {
        return Some(Wheel::Zoom(i.zoom_delta));
    }
    if !(i.scroll.x.is_finite() && i.scroll.y.is_finite()) || i.scroll == Vec2::ZERO {
        return None;
    }
    if i.alt {
        // egui folds a scroll with Alt held into y. One notch (`notch` points) is 5%.
        let notch = if i.notch.is_finite() && i.notch > 0.0 { i.notch } else { 40.0 };
        let dy = i.scroll.y + i.scroll.x;
        let f = ALT_NOTCH.powf(dy / notch);
        return (f.is_finite() && f > 0.0 && f != 1.0).then_some(Wheel::Zoom(f));
    }
    if i.zoom_with_wheel && i.scroll.y != 0.0 {
        let f = (i.scroll.y / 200.0).exp();
        return f.is_finite().then_some(Wheel::Zoom(f));
    }
    Some(Wheel::Pan(i.scroll))
}

fn alt_id() -> Id {
    Id::new("pc-wheel-alt")
}

/// [`read_with`] every gesture let through (dialog previews).
pub fn read(ctx: &Context, zoom_with_wheel: bool) -> Option<Wheel> {
    read_with(ctx, zoom_with_wheel, Gestures { pinch: true, touch: true })
}

/// Which gestures the preferences let through.
#[derive(Clone, Copy, Debug)]
pub struct Gestures {
    /// Zoom with Trackpad Pinch.
    pub pinch: bool,
    /// Two-finger pan and zoom on a touch screen.
    pub touch: bool,
}

/// How far two fingers moved the canvas this frame (zero with Touch Gestures off).
pub fn touch_pan(ctx: &Context, g: Gestures) -> Vec2 {
    let d = ctx.input(|i| i.multi_touch()).filter(|_| g.touch).map_or(Vec2::ZERO, |t| t.translation_delta);
    if d.x.is_finite() && d.y.is_finite() { d } else { Vec2::ZERO }
}

/// Read this frame's wheel input. Call it every frame (hovered or not) so the Alt state of the
/// gesture follows the latest wheel event.
pub fn read_with(ctx: &Context, zoom_with_wheel: bool, g: Gestures) -> Option<Wheel> {
    let notch = ctx.options(|o| o.input_options.line_scroll_speed);
    let (scroll, zoom_delta, latest) = ctx.input(|i| {
        let latest = i.events.iter().rev().find_map(|e| match e {
            Event::MouseWheel { modifiers, .. } => Some(modifiers.alt && !modifiers.command && !modifiers.ctrl),
            _ => None,
        });
        // egui's zoom gesture mixes two fingers on glass, the trackpad pinch (`Event::Zoom`) and
        // ⌘-scroll: take out what is switched off.
        let pinched: f32 = i.events.iter().filter_map(|e| if let Event::Zoom(f) = e { Some(*f) } else { None }).product();
        let zoom = match i.multi_touch() {
            Some(_) if !g.touch => 1.0,
            Some(_) => i.zoom_delta(),
            None if g.pinch => i.zoom_delta(),
            None => {
                let rest = i.zoom_delta() / pinched;
                if (rest - 1.0).abs() < 1e-5 { 1.0 } else { rest }
            }
        };
        (i.smooth_scroll_delta, zoom, latest)
    });
    let alt = match latest {
        Some(a) => {
            ctx.data_mut(|d| d.insert_temp(alt_id(), a));
            a
        }
        None => ctx.data(|d| d.get_temp::<bool>(alt_id())).unwrap_or(false),
    };
    classify(Input { scroll, zoom_delta, alt, zoom_with_wheel, notch })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(scroll: Vec2, alt: bool) -> Input {
        Input { scroll, zoom_delta: 1.0, alt, zoom_with_wheel: false, notch: 40.0 }
    }

    #[test]
    fn plain_scroll_pans() {
        assert_eq!(classify(input(Vec2::new(3.0, -40.0), false)), Some(Wheel::Pan(Vec2::new(3.0, -40.0))));
        assert_eq!(classify(input(Vec2::ZERO, false)), None);
    }

    #[test]
    fn alt_scroll_zooms_five_percent_per_notch() {
        let Some(Wheel::Zoom(f)) = classify(input(Vec2::new(0.0, 40.0), true)) else { panic!("zoom") };
        assert!((f - 1.05).abs() < 1e-5, "{f}");
        let Some(Wheel::Zoom(f)) = classify(input(Vec2::new(0.0, -40.0), true)) else { panic!("zoom") };
        assert!((f - 1.0 / 1.05).abs() < 1e-5, "{f}");
        // Smoothed over frames, the parts multiply back to one notch.
        let parts = [12.0, 16.0, 8.0, 4.0];
        let total: f32 = parts
            .iter()
            .map(|d| match classify(input(Vec2::new(0.0, *d), true)) {
                Some(Wheel::Zoom(f)) => f,
                _ => 1.0,
            })
            .product();
        assert!((total - 1.05).abs() < 1e-4, "{total}");
    }

    #[test]
    fn pinch_and_command_scroll_still_zoom() {
        let i = Input { zoom_delta: 1.2, ..input(Vec2::ZERO, false) };
        assert_eq!(classify(i), Some(Wheel::Zoom(1.2)));
        // The gesture zoom wins over Alt (⌘⌥ + scroll).
        let i = Input { zoom_delta: 0.8, ..input(Vec2::new(0.0, 40.0), true) };
        assert_eq!(classify(i), Some(Wheel::Zoom(0.8)));
    }

    #[test]
    fn zoom_with_scroll_wheel_preference() {
        let i = Input { zoom_with_wheel: true, ..input(Vec2::new(0.0, 200.0), false) };
        let Some(Wheel::Zoom(f)) = classify(i) else { panic!("zoom") };
        assert!((f - std::f32::consts::E).abs() < 1e-4);
    }

    fn frame(events: Vec<Event>, g: Gestures) -> (Option<Wheel>, Vec2) {
        let ctx = Context::default();
        let mut got = (None, Vec2::ZERO);
        for events in [vec![], events] {
            let raw = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(raw, |ui| got = (read_with(ui.ctx(), false, g), touch_pan(ui.ctx(), g))).textures_delta.clear();
        }
        got
    }

    #[test]
    fn trackpad_pinch_preference_keeps_command_scroll() {
        let (on, off) = (Gestures { pinch: true, touch: true }, Gestures { pinch: false, touch: true });
        assert_eq!(frame(vec![Event::Zoom(1.3)], on).0, Some(Wheel::Zoom(1.3)));
        assert_eq!(frame(vec![Event::Zoom(1.3)], off).0, None, "pinch ignored");
        let scroll = || Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, 40.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::COMMAND,
        };
        for g in [on, off] {
            let got = frame(vec![scroll()], g).0;
            assert!(matches!(got, Some(Wheel::Zoom(f)) if f > 1.0), "⌘-scroll still zooms: {got:?}");
        }
    }

    #[test]
    fn touch_gestures_preference_gates_two_finger_pan_and_zoom() {
        let touch = |id: u64, phase, x: f32, y: f32| Event::Touch {
            device_id: egui::TouchDeviceId(0),
            id: egui::TouchId(id),
            phase,
            pos: egui::pos2(x, y),
            force: None,
        };
        for on in [true, false] {
            let g = Gestures { pinch: true, touch: on };
            let ctx = Context::default();
            let mut got = (None, Vec2::ZERO);
            let down = vec![
                Event::PointerMoved(egui::pos2(100.0, 100.0)),
                touch(1, egui::TouchPhase::Start, 100.0, 100.0),
                touch(2, egui::TouchPhase::Start, 200.0, 100.0),
            ];
            // Fingers move apart and down together.
            let moved = vec![touch(1, egui::TouchPhase::Move, 90.0, 130.0), touch(2, egui::TouchPhase::Move, 230.0, 130.0)];
            for (i, events) in [down, vec![], moved].into_iter().enumerate() {
                let raw = egui::RawInput { events, time: Some(i as f64 / 60.0), ..Default::default() };
                ctx.run_ui(raw, |ui| got = (read_with(ui.ctx(), false, g), touch_pan(ui.ctx(), g))).textures_delta.clear();
            }
            if on {
                assert!(matches!(got.0, Some(Wheel::Zoom(f)) if f > 1.2), "{got:?}");
                assert_eq!(got.1, Vec2::new(10.0, 30.0));
            } else {
                assert_eq!(got, (None, Vec2::ZERO));
            }
        }
    }

    #[test]
    fn hostile_numbers_never_produce_a_bad_zoom() {
        for s in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30, -1e30] {
            for alt in [false, true] {
                for notch in [0.0, -1.0, f32::NAN, 40.0] {
                    for zd in [f32::NAN, 0.0, -1.0, f32::INFINITY, 1.0] {
                        let i = Input { scroll: Vec2::new(0.0, s), zoom_delta: zd, alt, zoom_with_wheel: alt, notch };
                        if let Some(Wheel::Zoom(f)) = classify(i) {
                            assert!(f.is_finite() && f > 0.0, "{f} from {i:?}");
                        }
                    }
                }
            }
        }
    }
}
