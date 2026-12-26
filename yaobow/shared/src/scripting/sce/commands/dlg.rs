use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::{MouseButton, Ui};
use radiance::{comdef::ISceneManager, input::Key};

#[derive(Debug, Clone)]
pub struct SceCommandDlg {
    text: String,
    dlg_end: bool,
    opening: bool,
}

impl SceCommand for SceCommandDlg {
    fn initialize(&mut self, _scene_manager: ComRc<ISceneManager>, state: &mut SceState) {
        state.global_state_mut().set_adv_input_enabled(false);
    }

    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        delta_sec: f32,
    ) -> bool {
        if self.dlg_end {
            state.clear_dialog_avatar();
            return true;
        }

        let pal3 = state.asset_mgr().game() == crate::GameType::PAL3;
        if pal3 && self.opening {
            // 0x4364BD opens with dt=0. Until the first layout, a confirm
            // requests text (0x45170D) and cannot close the new page.
            self.opening = false;
            state.render_dialog(&self.text, 0.);
            self.dlg_end = state.fast_forward();
            return false;
        }

        let advance = state.input().get_key_state(Key::Space).pressed()
            || state.input().get_key_state(Key::GamePadEast).pressed()
            || (!pal3 && state.input().get_key_state(Key::GamePadSouth).pressed());
        if pal3 {
            // PAL3 polls the UI before the wait list. Use the previous
            // layout's page count. The VM defers the next fetch itself.
            let pressed = advance || ui.is_mouse_clicked(MouseButton::Left);
            if state.fast_forward() || (pressed && !state.advance_dialog_page()) {
                state.clear_dialog_avatar();
                return true;
            }
            state.render_dialog(&self.text, delta_sec);
        } else {
            state.render_dialog(&self.text, delta_sec);
            let released = advance || ui.is_mouse_released(MouseButton::Left);
            self.dlg_end = state.fast_forward() || (released && !state.advance_dialog_page());
        }
        false
    }
}

impl SceCommandDlg {
    pub fn new(text: String) -> Self {
        Self {
            text: text.replace("\\n", "\n"),
            dlg_end: false,
            opening: true,
        }
    }
}
