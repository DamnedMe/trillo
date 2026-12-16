//! Ctrl + mouse wheel (and Ctrl +, Ctrl −, Ctrl 0) make the whole window
//! larger or smaller, like Teams and Slack: board B «Tutta l'app» of the
//! design canvas, chosen by Damian on 2026-12-16.
//!
//! The window keeps its size on screen; Slint is told that each logical
//! pixel now takes more (or fewer) physical pixels, so every text, button
//! and card grows together and the layouts reflow in the space there is.
//! The value is kept in the settings of this computer.

use slint::platform::WindowEvent;
use slint::winit_030::winit::event::{ElementState, MouseScrollDelta, WindowEvent as WinitEvent};
use slint::winit_030::winit::keyboard::{Key, NamedKey};
use std::cell::RefCell;

/// The sizes, in percent, one step of the wheel moves between.
pub const STEPS: [i32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

/// Pixels of a touchpad's scroll that make one step.
const PIXELS_PER_STEP: f64 = 60.0;

/// A saved value that is not one of the steps becomes the nearest one.
pub fn clamp(pct: i32) -> i32 {
    *STEPS
        .iter()
        .min_by_key(|s| (*s - pct).abs())
        .unwrap_or(&100)
}

/// The size after one step up (`dir` > 0) or down (`dir` < 0) from `pct`;
/// `dir` 0 goes back to 100%.
pub fn next(pct: i32, dir: i32) -> i32 {
    if dir == 0 {
        return 100;
    }
    let at = STEPS.iter().position(|s| *s == clamp(pct)).unwrap_or(2) as i32;
    let to = (at + dir.signum()).clamp(0, STEPS.len() as i32 - 1);
    STEPS[to as usize]
}

#[derive(Default)]
struct State {
    /// Whether Ctrl (Cmd on macOS) is held.
    ctrl: bool,
    /// Touchpad scrolling not yet turned into a step.
    pixels: f64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// The main window's smallest size in logical pixels (`min-width` and
/// `min-height` of `MainWindow` in ui/main.slint). Below it the layouts no
/// longer fit, so the window is never drawn larger than leaves this much.
const MIN_W: f32 = 900.0;
const MIN_H: f32 = 600.0;

/// The largest step at which a window of `physical` pixels still holds the
/// smallest layout, at the system's `scale`.
pub fn fit(physical: slint::PhysicalSize, system: f32) -> i32 {
    STEPS
        .iter()
        .rev()
        .copied()
        .find(|s| {
            let k = system * *s as f32 / 100.0;
            physical.width as f32 + 0.5 >= MIN_W * k && physical.height as f32 + 0.5 >= MIN_H * k
        })
        .unwrap_or(STEPS[0])
}

/// Draws the window at `chosen` percent of the system's size, or at the
/// largest size the window can hold if that is less; returns the size used.
pub fn apply(window: &slint::Window, chosen: i32) -> i32 {
    use slint::winit_030::WinitWindowAccessor;
    // The system's own scale, from the window system: Slint's is ours.
    // No window yet: it is applied when the first size arrives (`Again`).
    let Some(system) = window.with_winit_window(|w| w.scale_factor() as f32) else {
        return clamp(chosen);
    };
    let now = window.scale_factor();
    let physical = window.size();
    let pct = if physical.width > 0 && physical.height > 0 {
        clamp(chosen).min(fit(physical, system))
    } else {
        clamp(chosen)
    };
    let scale = system * pct as f32 / 100.0;
    if (scale - now).abs() < 1e-4 {
        return pct;
    }
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    if physical.width > 0 && physical.height > 0 {
        window.dispatch_event(WindowEvent::Resized {
            size: physical.to_logical(scale),
        });
    }
    // Slint gives the system its smallest size only when the layout's
    // limits change, at the scale of that moment: give it again at this one.
    {
        use slint::winit_030::winit::dpi::PhysicalSize;
        window.with_winit_window(|w| {
            w.set_min_inner_size(Some(PhysicalSize::new(
                (MIN_W * scale).round() as u32,
                (MIN_H * scale).round() as u32,
            )));
        });
    }
    window.request_redraw();
    pct
}

/// What a window event asks of the size.
pub enum Asked {
    /// Nothing: the event goes on to Slint.
    Nothing,
    /// One step up (1), down (-1) or back to 100% (0); the event stops here.
    Step(i32),
    /// Part of a step (a touchpad's scroll with Ctrl held): the event stops
    /// here, so the list under the mouse does not scroll.
    Swallow,
    /// The system's scale changed (another monitor, the display settings),
    /// or the window's size did: once Slint has taken it, the chosen size is
    /// applied again over it (as much of it as the window holds).
    Again,
}

/// Looks at an event before Slint does.
pub fn look(event: &WinitEvent) -> Asked {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match event {
            WinitEvent::ModifiersChanged(m) => {
                let st = m.state();
                s.ctrl = st.control_key() || (cfg!(target_os = "macos") && st.super_key());
                if !s.ctrl {
                    s.pixels = 0.0;
                }
                Asked::Nothing
            }
            WinitEvent::MouseWheel { delta, .. } if s.ctrl => match delta {
                MouseScrollDelta::LineDelta(_, y) if *y != 0.0 => Asked::Step(y.signum() as i32),
                MouseScrollDelta::PixelDelta(p) => {
                    s.pixels += p.y;
                    if s.pixels.abs() >= PIXELS_PER_STEP {
                        let dir = s.pixels.signum() as i32;
                        s.pixels = 0.0;
                        Asked::Step(dir)
                    } else {
                        Asked::Swallow
                    }
                }
                _ => Asked::Swallow,
            },
            WinitEvent::KeyboardInput { event, .. }
                if s.ctrl && event.state == ElementState::Pressed =>
            {
                match &event.logical_key {
                    Key::Character(c) => match c.as_str() {
                        "+" | "=" => Asked::Step(1),
                        "-" => Asked::Step(-1),
                        "0" => Asked::Step(0),
                        _ => Asked::Nothing,
                    },
                    Key::Named(NamedKey::ZoomIn) => Asked::Step(1),
                    Key::Named(NamedKey::ZoomOut) => Asked::Step(-1),
                    _ => Asked::Nothing,
                }
            }
            WinitEvent::ScaleFactorChanged { .. } => Asked::Again,
            WinitEvent::Resized(_) => Asked::Again,
            _ => Asked::Nothing,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_at_the_ends_and_zero_resets() {
        assert_eq!(next(100, 1), 110);
        assert_eq!(next(110, 1), 125);
        assert_eq!(next(100, -1), 90);
        assert_eq!(next(80, -1), 80);
        assert_eq!(next(200, 1), 200);
        assert_eq!(next(175, 0), 100);
    }

    #[test]
    fn a_window_holds_only_what_fits_its_smallest_layout() {
        let size = |w, h| slint::PhysicalSize::new(w, h);
        // 1360 x 860 at scale 1: 600 x 1.25 = 750 fits, 600 x 1.5 = 900 does not.
        assert_eq!(fit(size(1360, 860), 1.0), 125);
        // Maximized on a 1920 x 1080 screen.
        assert_eq!(fit(size(1920, 1050), 1.0), 175);
        assert_eq!(fit(size(1920, 1050), 1.25), 125);
        // Smaller than the smallest layout: the smallest step.
        assert_eq!(fit(size(700, 500), 1.0), 80);
    }

    #[test]
    fn odd_saved_values_snap_to_a_step() {
        assert_eq!(clamp(0), 80);
        assert_eq!(clamp(130), 125);
        assert_eq!(clamp(999), 200);
        assert_eq!(next(130, 1), 150);
    }
}
