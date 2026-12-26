//! Route a single hardware sample to either gameplay or ImGui. The touchscreen
//! and the pad share one left button, so a drag keeps its owner through release.
use imgui::{Io, MouseButton};

#[derive(Clone, Copy, Default)]
pub(crate) struct Sample {
    pub select: bool,
    pub circle: bool,
    pub cancel: bool,
    pub shortcut: bool,
    pub stick: [f32; 2],
    pub arrows: [i8; 2],
    pub wheel: i8,
}

#[derive(Default)]
pub(crate) struct PadPointer {
    pad: Sample,
    active: bool,
    position: Option<[f32; 2]>,
    previous_step: [f32; 2],
    down: bool,
    visible: bool,
    wait_for_release: bool,
    interrupted: bool,
    wheel: i8,
    repeat: f32,
}

// Keep subpixels in the cursor, even though ImGui rounds the display position.
// Average only consecutive samples in the same direction. Stops, reversals
// and touch handoffs must never spend an old stick sample on the next click.
fn pointer_step(stick: [f32; 2], dt: f32, previous: &mut [f32; 2]) -> [f32; 2] {
    let magnitude = stick[0].hypot(stick[1]).min(1.);
    let gain = (120. + 504. * magnitude) * dt.clamp(0., 0.04);
    std::array::from_fn(|axis| {
        let next = stick[axis] * gain;
        let last = std::mem::replace(&mut previous[axis], next);
        if next * last > 0. { (next + last) * 0.5 } else { next }
    })
}

impl PadPointer {
    /// Return true when the game must not see the pointer controls.
    pub fn sample(&mut self, valid: bool, pad: Sample) -> bool {
        // Back wins over both a held drag and its release frame. Release off
        // screen so a button in the newly exposed window cannot take the click.
        if !valid || (self.active && pad.cancel && (self.down || pad.circle)) {
            self.interrupted = true;
            self.wait_for_release = true;
            self.pad = Sample::default();
            return true;
        }
        if self.wait_for_release {
            self.wait_for_release = pad.circle || pad.select || pad.shortcut
                || pad.arrows != [0; 2] || pad.wheel != 0;
            self.pad = Sample::default();
            return true;
        }
        // Do not turn a held click into a second action when changing modes.
        if pad.select && !self.pad.select && !pad.circle && !pad.shortcut && !self.down
            && pad.arrows == [0; 2] && pad.wheel == 0
        {
            self.active = !self.active;
        }
        self.pad = pad;
        self.active
    }

    // Left stick can take over a field route while the cursor is idle.
    // Keep it neutral during a click, including its release frame.
    pub fn allows_walk(&self) -> bool {
        self.active && self.visible && !self.interrupted && !self.wait_for_release
            && !self.down && !self.pad.circle && !self.pad.select && !self.pad.cancel
            && self.pad.arrows == [0; 2] && self.pad.wheel == 0 && self.pad.stick == [0.; 2]
    }

    #[cfg(vita)]
    pub fn showing_help(&self) -> bool {
        self.visible && self.pad.select
    }

    /// Called before ImGui::NewFrame, including when no touch panel is available.
    pub fn apply(&mut self, io: &mut Io, touching: bool) -> bool {
        let cancel = std::mem::take(&mut self.interrupted);
        let owned = self.down;
        if cancel || !self.active || (touching && !owned) {
            self.previous_step = [0.; 2];
            if self.visible {
                io.mouse_draw_cursor = false;
                if !touching || owned {
                    io.add_mouse_pos_event([-1000., -1000.]);
                }
                self.visible = false;
            }
            if owned {
                io.add_mouse_button_event(MouseButton::Left, false);
                self.down = false;
            }
            self.wheel = 0;
            if self.active && touching && !owned && self.pad.circle {
                self.wait_for_release = true;
            }
            return owned;
        }
        self.visible = true;
        io.mouse_draw_cursor = true;
        let dt = io.delta_time.clamp(0., 0.05);
        let step = pointer_step(self.pad.stick, dt, &mut self.previous_step);
        let pos = self.position.get_or_insert_with(|| io.display_size.map(|v| v * 0.5));
        for (axis, coord) in pos.iter_mut().enumerate() {
            let nudge = f32::from(self.pad.arrows[axis]) * 90. * dt;
            *coord = (*coord + step[axis] + nudge).clamp(0., (io.display_size[axis] - 1.).max(0.));
        }
        io.add_mouse_pos_event(*pos);
        if self.down != self.pad.circle {
            self.down = self.pad.circle;
            io.add_mouse_button_event(MouseButton::Left, self.down);
        }
        self.repeat -= dt;
        if self.pad.wheel != 0 && (self.wheel != self.pad.wheel || self.repeat <= 0.) {
            io.add_mouse_wheel_event([0., f32::from(self.pad.wheel)]);
            self.repeat = if self.wheel == self.pad.wheel { 0.10 } else { 0.35 };
        }
        self.wheel = self.pad.wheel;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::pointer_step;

    #[test]
    fn pointer_distance_and_frame_pacing() {
        let distance = |fps: usize| {
            let mut prev = [0.; 2];
            (0..fps).map(|_| pointer_step([1., 0.], 1. / fps as f32, &mut prev)[0]).sum::<f32>()
        };
        assert!((distance(30) - distance(60)).abs() < 0.01);
        let mut prev = [0.; 2];
        let mut steps = [0.; 10];
        for (i, step) in steps.iter_mut().enumerate() {
            *step = pointer_step([1., 0.], if i % 2 == 0 { 0.02 } else { 0.04 }, &mut prev)[0];
        }
        for step in &steps[1..] {
            assert!((*step - 18.72).abs() < 0.001);
        }
    }

    #[test]
    fn pointer_respects_fine_control_stops_and_reversals() {
        let mut prev = [0.; 2];
        let fine = pointer_step([0.05, 0.], 1. / 30., &mut prev)[0];
        assert!(fine > 0.2 && fine < 1.);
        assert!(pointer_step([1., 0.], 1., &mut prev)[0] <= 25.);
        assert!(pointer_step([-0.2, 0.], 1. / 30., &mut prev)[0] < 0.);
        assert_eq!(pointer_step([0.; 2], 1. / 30., &mut prev), [0.; 2]);
        assert_eq!(prev, [0.; 2]);
    }
}
