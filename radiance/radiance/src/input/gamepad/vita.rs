use crate::input::{Axis, AxisState, Key, KeyState};

pub struct VitaGamepadInput;

impl VitaGamepadInput {
    pub fn new() -> Self {
        Self {}
    }

    pub fn process_message(&mut self, states: &mut [KeyState], axis_states: &mut [AxisState]) {
        use vitasdk_sys::psp2::ctrl::*;
        use vitasdk_sys::psp2common::ctrl::SceCtrlButtons::*;
        use vitasdk_sys::psp2common::ctrl::*;
        unsafe {
            let mut ctrl: SceCtrlData = std::mem::zeroed();
            if sceCtrlPeekBufferPositive(0, &mut ctrl, 1) <= 0
                || ctrl.buttons & SCE_CTRL_INTERCEPTED != 0
            {
                ctrl.buttons = 0;
                ctrl.lx = 128;
                ctrl.ly = 128;
                ctrl.rx = 128;
                ctrl.ry = 128;
            }
            set_key_state(
                states,
                Key::GamePadEast,
                ctrl.buttons & SCE_CTRL_CIRCLE != 0,
            );
            set_key_state(
                states,
                Key::GamePadWest,
                ctrl.buttons & SCE_CTRL_SQUARE != 0,
            );
            set_key_state(
                states,
                Key::GamePadSouth,
                ctrl.buttons & SCE_CTRL_CROSS != 0,
            );
            set_key_state(
                states,
                Key::GamePadNorth,
                ctrl.buttons & SCE_CTRL_TRIANGLE != 0,
            );
            set_key_state(states, Key::GamePadDPadUp, ctrl.buttons & SCE_CTRL_UP != 0);
            set_key_state(states, Key::GamePadStart, ctrl.buttons & SCE_CTRL_START != 0);
            set_key_state(
                states,
                Key::GamePadDPadDown,
                ctrl.buttons & SCE_CTRL_DOWN != 0,
            );
            set_key_state(
                states,
                Key::GamePadDPadLeft,
                ctrl.buttons & SCE_CTRL_LEFT != 0,
            );
            set_key_state(
                states,
                Key::GamePadDPadRight,
                ctrl.buttons & SCE_CTRL_RIGHT != 0,
            );

            let (left_x, left_y) = normalize_stick(ctrl.lx, ctrl.ly);
            let (right_x, right_y) = normalize_stick(ctrl.rx, ctrl.ry);
            axis_states[Axis::LeftStickX as usize].set_value(left_x);
            axis_states[Axis::LeftStickY as usize].set_value(left_y);
            axis_states[Axis::RightStickX as usize].set_value(right_x);
            axis_states[Axis::RightStickY as usize].set_value(right_y);
        }
    }
}

fn normalize_stick(raw_x: u8, raw_y: u8) -> (f32, f32) {
    const DEAD_ZONE: f32 = 0.24;
    let x = (f32::from(raw_x) - 128.) / 128.;
    let y = (128. - f32::from(raw_y)) / 128.;
    let length = x.hypot(y);
    if length <= DEAD_ZONE {
        return (0., 0.);
    }
    let scale = (length.min(1.) - DEAD_ZONE) / ((1. - DEAD_ZONE) * length);
    (x * scale, y * scale)
}

fn set_key_state(states: &mut [KeyState], key: Key, down: bool) {
    if !states[key as usize].is_down() && down {
        states[key as usize].set_pressed(true);
    } else if states[key as usize].is_down() && !down {
        states[key as usize].set_released(true);
    }

    states[key as usize].set_down(down);
}
