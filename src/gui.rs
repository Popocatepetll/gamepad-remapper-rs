//! (12.1) The window: draws the merged controller as it moves, shows which devices are
//! plugged in, and lets the user change a button by clicking it and pressing a key. It
//! never touches a device itself; everything goes through the shared View.

use std::cell::RefCell;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Stroke, Vec2};

use crate::remapper::SharedView;
use crate::state::{Axis, Button, ControllerState};

/// (12.2) The window's colours: a button at rest, outlines, a pressed button, and the
/// orange of a button waiting to learn a key.
const IDLE: Color32 = Color32::from_gray(60);
const OUTLINE: Color32 = Color32::from_gray(150);
const LIT: Color32 = Color32::from_rgb(90, 200, 250);
const LEARNING: Color32 = Color32::from_rgb(255, 170, 40);

/// (12.3) Open the window and run it until it is closed. `names` are the short names of the
/// config's devices, for the connection dots.
pub fn show(view: SharedView, names: Vec<String>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("gamepad-remapper")
            .with_inner_size([640.0, 440.0]),
        ..Default::default()
    };
    eframe::run_native(
        "gamepad-remapper",
        options,
        Box::new(|_cc| Ok(Box::new(PadWindow { view, names, gyro: Vec2::ZERO }))),
    )
}

/// (12.4) What the window keeps between frames. `gyro` is where the gyro dot is drawn: it
/// moves with each kick and drifts back to the centre.
struct PadWindow {
    view: SharedView,
    names: Vec<String>,
    gyro: Vec2,
}

impl eframe::App for PadWindow {
    /// (12.5) Draw one frame.
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (state, connected, yaw, pitch, learning, message) = {
            // (12.6) Copy out what this frame needs and let go of the lock at once, so the
            // engine is never kept waiting while we draw.
            let mut view = self.view.lock().unwrap();
            let taken = (
                view.state.clone(),
                view.connected.clone(),
                view.yaw,
                view.pitch,
                view.learning,
                view.message.clone(),
            );
            // (12.7) The window has used up the gyro movement collected since the last
            // frame.
            view.yaw = 0;
            view.pitch = 0;
            taken
        };
        // (12.8) A turn kicks the dot away from the centre, and each frame it loses a tenth
        // of its distance, so it slides back when the gyro is still.
        self.gyro = self.gyro * 0.9 + gyro_kick(yaw, pitch);

        // (14.13) Esc gives up on learning.
        if learning.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.view.lock().unwrap().learning = None;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                // (12.9) A green or red dot per device. Until the engine has published
                // once, every device counts as not connected.
                for (name, up) in self.names.iter().zip(connected.iter().copied().chain(std::iter::repeat(false))) {
                    let dot = if up { Color32::from_rgb(80, 200, 120) } else { Color32::from_rgb(220, 80, 80) };
                    ui.colored_label(dot, "●");
                    ui.label(name);
                    ui.add_space(12.0);
                }
            });

            // (14.14) The line under the dots: what the window is waiting for, the last
            // news, or how to start.
            let hint = match learning {
                Some(button) => format!("Press the key you want for {} ({button:?}), or Esc to cancel", button.label()),
                None if message.is_empty() => "Click a button, then press the key you want for it".to_string(),
                None => message.clone(),
            };
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(hint).color(if learning.is_some() { LEARNING } else { Color32::GRAY }));
                // (15.12) The buttons only raise a flag. The engine sees it on its next
                // tick and does the work, so the file is written by the thread that owns
                // the config.
                if ui.button("Save config").clicked() {
                    self.view.lock().unwrap().save_requested = true;
                }
                if ui.button("Reset").on_hover_text("Forget what you changed and read the config file again").clicked() {
                    self.view.lock().unwrap().reset_requested = true;
                }
            });

            // (12.10) The rest of the window is the pad's drawing.
            let (_, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::hover());
            let hits = draw_pad(&painter, painter.clip_rect(), &state, self.gyro, learning);

            // (14.15) Every button the drawing placed is clickable. A click starts learning
            // for that button, and a second click on the same button cancels it.
            for (button, rect) in hits {
                if ui.interact(rect, ui.scope_id().with(button as usize), egui::Sense::click()).clicked() {
                    let mut view = self.view.lock().unwrap();
                    view.learning = if view.learning == Some(button) { None } else { Some(button) };
                    view.message.clear();
                }
            }
        });

        // (12.11) Draw again at once: the pad changes all the time, and egui would
        // otherwise wait for the mouse to move.
        ui.ctx().request_repaint();
    }
}

/// (12.12) How far to draw a stick's dot from its centre. The value is clamped, so a
/// reading off the scale stays inside the circle.
pub fn stick_offset(x: i32, y: i32, radius: f32) -> Vec2 {
    let scale = |v: i32| (v as f32 / 32767.0).clamp(-1.0, 1.0) * radius;
    Vec2::new(scale(x), scale(y))
}

/// (12.13) How full to draw a trigger's bar, from 0 to 1. Never negative, never over full.
pub fn trigger_fill(value: i32) -> f32 {
    (value as f32 / 32767.0).clamp(0.0, 1.0)
}

/// (12.14) How far one frame's gyro movement pushes the dot, capped so a hard turn cannot
/// throw it out of its box.
fn gyro_kick(yaw: i64, pitch: i64) -> Vec2 {
    let scale = |v: i64| (v as f32 / 800.0).clamp(-40.0, 40.0);
    Vec2::new(scale(yaw), scale(pitch))
}

/// (12.15) Draw the whole pad into `area` from the state, and return where each clickable
/// button was drawn. Everything is placed as a fraction of the area, so the drawing scales
/// with the window.
fn draw_pad(
    p: &egui::Painter,
    area: Rect,
    state: &ControllerState,
    gyro: Vec2,
    learning: Option<Button>,
) -> Vec<(Button, Rect)> {
    // (14.16) The drawing helpers below are closures that all add their button's rectangle
    // here, so it is a RefCell they can share.
    let hits = RefCell::new(Vec::new());
    // (12.16) A point given as fractions of the area's width and height.
    let at = |fx: f32, fy: f32| Pos2::new(area.left() + area.width() * fx, area.top() + area.height() * fy);
    let unit = area.height().min(area.width() * 0.6);

    let pressed = |b: Button| state.is_pressed(b);
    // (14.17) The orange outline marks the button that is waiting to learn a key.
    let outline = |button: Option<Button>, width: f32| match button {
        Some(b) if learning == Some(b) => Stroke::new(3.0, LEARNING),
        _ => Stroke::new(width, OUTLINE),
    };

    // (14.18) A rectangular button. The d-pad's arms pass None, because they are axes and
    // cannot be clicked to learn.
    let key = |button: Option<Button>, center: Pos2, size: Vec2, on: bool, label: &str| {
        let rect = Rect::from_center_size(center, size);
        p.rect_filled(rect, 4.0, if on { LIT } else { IDLE });
        p.rect_stroke(rect, 4.0, outline(button, 1.0), egui::StrokeKind::Inside);
        p.text(center, Align2::CENTER_CENTER, label, FontId::proportional(13.0), Color32::WHITE);
        if let Some(button) = button {
            hits.borrow_mut().push((button, rect));
        }
    };
    // (14.19) A round button, filled with its own colour while pressed.
    let round = |button: Button, center: Pos2, radius: f32, fill: Color32, label: &str| {
        let on = pressed(button);
        p.circle_filled(center, radius, if on { fill } else { IDLE });
        let stroke = if learning == Some(button) { outline(Some(button), 1.5) } else { Stroke::new(1.5, if on { Color32::WHITE } else { OUTLINE }) };
        p.circle_stroke(center, radius, stroke);
        p.text(center, Align2::CENTER_CENTER, label, FontId::proportional(15.0), Color32::WHITE);
        hits.borrow_mut().push((button, Rect::from_center_size(center, Vec2::splat(radius * 2.0))));
    };

    // (12.17) The bumpers, and the triggers as bars that fill up.
    let bumper = Vec2::new(unit * 0.32, unit * 0.07);
    key(Some(Button::LeftBumper), at(0.22, 0.14), bumper, pressed(Button::LeftBumper), "LB");
    key(Some(Button::RightBumper), at(0.78, 0.14), bumper, pressed(Button::RightBumper), "RB");
    for (fx, axis, name) in [(0.08, Axis::Lt, "LT"), (0.92, Axis::Rt, "RT")] {
        let bar = Rect::from_center_size(at(fx, 0.2), Vec2::new(unit * 0.07, unit * 0.28));
        p.rect_filled(bar, 3.0, IDLE);
        let filled = trigger_fill(state.axis(axis)) * bar.height();
        p.rect_filled(Rect::from_min_max(Pos2::new(bar.left(), bar.bottom() - filled), bar.max), 3.0, LIT);
        p.rect_stroke(bar, 3.0, Stroke::new(1.0, OUTLINE), egui::StrokeKind::Inside);
        p.text(Pos2::new(bar.center().x, bar.bottom() + 10.0), Align2::CENTER_CENTER, name, FontId::proportional(12.0), Color32::GRAY);
    }

    // (12.18) A stick: a ring with a dot that follows the two axes. Clicking it learns the
    // stick click.
    let stick = |center: Pos2, x: Axis, y: Axis, click: Button| {
        let radius = unit * 0.12;
        p.circle_filled(center, radius, Color32::from_gray(35));
        let ring = if learning == Some(click) { outline(Some(click), 2.0) } else { Stroke::new(2.0, if pressed(click) { LIT } else { OUTLINE }) };
        p.circle_stroke(center, radius, ring);
        hits.borrow_mut().push((click, Rect::from_center_size(center, Vec2::splat(radius * 2.0))));
        let dot = center + stick_offset(state.axis(x), state.axis(y), radius * 0.8);
        p.circle_filled(dot, radius * 0.38, if pressed(click) { LIT } else { Color32::from_gray(200) });
    };
    stick(at(0.22, 0.42), Axis::LeftThumbX, Axis::LeftThumbY, Button::LeftStick);
    stick(at(0.62, 0.66), Axis::RightThumbX, Axis::RightThumbY, Button::RightStick);

    // (12.19) The d-pad: four arms, lit by the DpadX and DpadY axes.
    let dpad = at(0.38, 0.66);
    let step = unit * 0.075;
    let (dx, dy) = (state.axis(Axis::DpadX), state.axis(Axis::DpadY));
    let arm = Vec2::splat(step * 0.95);
    key(None, dpad + Vec2::new(0.0, -step), arm, dy == -1, "");
    key(None, dpad + Vec2::new(0.0, step), arm, dy == 1, "");
    key(None, dpad + Vec2::new(-step, 0.0), arm, dx == -1, "");
    key(None, dpad + Vec2::new(step, 0.0), arm, dx == 1, "");

    // (12.20) The face buttons in Xbox colours, each where it sits on the pad.
    let faces = at(0.78, 0.42);
    let gap = unit * 0.085;
    round(Button::South, faces + Vec2::new(0.0, gap), unit * 0.05, Color32::from_rgb(70, 170, 80), "A");
    round(Button::East, faces + Vec2::new(gap, 0.0), unit * 0.05, Color32::from_rgb(200, 70, 70), "B");
    round(Button::West, faces + Vec2::new(-gap, 0.0), unit * 0.05, Color32::from_rgb(70, 120, 210), "X");
    round(Button::North, faces + Vec2::new(0.0, -gap), unit * 0.05, Color32::from_rgb(210, 180, 60), "Y");

    // (12.21) Select, start, mode and share in the middle.
    let small = Vec2::new(unit * 0.09, unit * 0.04);
    key(Some(Button::Select), at(0.43, 0.34), small, pressed(Button::Select), "sel");
    key(Some(Button::Start), at(0.57, 0.34), small, pressed(Button::Start), "start");
    round(Button::Mode, at(0.5, 0.25), unit * 0.04, LIT, "");
    key(Some(Button::Share), at(0.5, 0.42), small, pressed(Button::Share), "share");

    // (12.22) The back paddles, at the bottom corners.
    let paddle = Vec2::new(unit * 0.07, unit * 0.06);
    key(Some(Button::L4), at(0.1, 0.84), paddle, pressed(Button::L4), "L4");
    key(Some(Button::L5), at(0.18, 0.84), paddle, pressed(Button::L5), "L5");
    key(Some(Button::R4), at(0.82, 0.84), paddle, pressed(Button::R4), "R4");
    key(Some(Button::R5), at(0.9, 0.84), paddle, pressed(Button::R5), "R5");

    // (12.23) A box with a dot that the gyro pushes around.
    let gyro_box = Rect::from_center_size(at(0.5, 0.88), Vec2::splat(unit * 0.18));
    p.rect_filled(gyro_box, 4.0, Color32::from_gray(35));
    p.rect_stroke(gyro_box, 4.0, Stroke::new(1.0, OUTLINE), egui::StrokeKind::Inside);
    p.circle_filled(gyro_box.center() + gyro, 5.0, LIT);
    p.text(gyro_box.center_top() - Vec2::new(0.0, 8.0), Align2::CENTER_CENTER, "gyro", FontId::proportional(12.0), Color32::GRAY);

    hits.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (12.24) A centred stick draws its dot in the middle.
    #[test]
    fn a_centred_stick_leaves_the_dot_in_the_middle() {
        assert_eq!(stick_offset(0, 0, 50.0), Vec2::ZERO);
    }

    /// (12.25) A full stick reaches the edge of its ring, and a value beyond the scale
    /// stops there.
    #[test]
    fn a_full_stick_reaches_the_edge_and_no_further() {
        assert_eq!(stick_offset(32767, -32767, 50.0), Vec2::new(50.0, -50.0));
        assert_eq!(stick_offset(99999, 0, 50.0).x, 50.0);
    }

    /// (12.26) Triggers fill from empty to full, about half at half pressure, and never go
    /// negative.
    #[test]
    fn triggers_fill_from_nothing_to_all() {
        assert_eq!(trigger_fill(0), 0.0);
        assert_eq!(trigger_fill(32767), 1.0);
        assert!((trigger_fill(16384) - 0.5).abs() < 0.01);
        assert_eq!(trigger_fill(-5), 0.0, "never a negative bar");
    }

    /// (12.27) A small turn moves the dot about a pixel, a huge one is capped.
    #[test]
    fn a_small_gyro_nudge_is_small_and_a_huge_one_is_capped() {
        assert!(gyro_kick(800, 0).x.abs() <= 1.01);
        assert_eq!(gyro_kick(10_000_000, 0).x, 40.0);
    }
}
