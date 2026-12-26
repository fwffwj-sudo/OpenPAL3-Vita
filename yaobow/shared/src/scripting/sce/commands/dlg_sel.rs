use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::{Condition, MouseButton, Ui};
use radiance::{comdef::ISceneManager, input::Key};

const NUMBER_KEYS: [Key; 10] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::Num0,
];
const RELEASE_KEYS: [Key; 2] = [Key::GamePadEast, Key::GamePadSouth];

#[derive(Debug, Clone)]
pub struct SceCommandDlgSel {
    list: Vec<String>,
    highlighted: usize,
    input_ready: bool,
}

impl SceCommand for SceCommandDlgSel {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        let [window_width, window_height] = ui.io().display_size;
        let input = state.input();
        let pressed = |key| input.get_key_state(key).pressed();
        let ready = self.input_ready;
        if !ready {
            self.input_ready = !ui.is_mouse_down(MouseButton::Left)
                && !ui.is_mouse_released(MouseButton::Left)
                && RELEASE_KEYS
                    .iter()
                    .all(|&key| input.get_key_state(key).is_up());
        }
        if ready && pressed(Key::GamePadDPadUp) {
            self.highlighted = self.highlighted.saturating_sub(1);
        } else if ready && pressed(Key::GamePadDPadDown) {
            self.highlighted = (self.highlighted + 1).min(self.list.len().saturating_sub(1));
        }

        let mut clicked = None;
        ui.window("DlgSel")
            .collapsible(false)
            .title_bar(false)
            .resizable(false)
            .always_auto_resize(true)
            .position_pivot([0.5, 0.5])
            .position([window_width / 2., window_height / 2.], Condition::Always)
            .build(|| {
                let _font_token = radiance::imgui::game_font(radiance::imgui::GameFontSize::LARGE)
                    .map(|f| ui.push_font(f));
                let _disabled = ui.begin_disabled(!ready);
                for (index, text) in self.list.iter().enumerate() {
                    let _id = ui.push_id_usize(index);
                    if ui
                        .selectable_config(text)
                        .selected(index == self.highlighted)
                        .size([0., 36.])
                        .build()
                    {
                        clicked = Some(index);
                    }
                }
                #[cfg(target_os = "vita")]
                ui.text("方向键选择，○确定，也可轻点选项");
            });

        let numbered = NUMBER_KEYS
            .iter()
            .take(self.list.len())
            .position(|&key| pressed(key));
        // PAL3 has no generic cancel branch. Never invent a script result for ×.
        let confirm = pressed(Key::GamePadEast)
            || (state.asset_mgr().game() != crate::GameType::PAL3 && pressed(Key::GamePadSouth));
        let confirmed = (ready && confirm && !self.list.is_empty()).then_some(self.highlighted);
        drop(input);
        let selection = clicked
            .or(numbered)
            .or(confirmed)
            // Preserve the agent's existing choice under fast-forward.
            .or_else(|| state.fast_forward().then_some(0));
        let Some(selection) = selection else {
            return false;
        };
        state
            .context_mut()
            .current_proc_context_mut()
            .set_dlgsel(selection as i32);
        #[cfg(target_os = "vita")]
        log::info!(
            "PAL3 selected dialogue option {} of {}",
            selection + 1,
            self.list.len()
        );
        true
    }

    fn initialize(&mut self, _scene_manager: ComRc<ISceneManager>, _state: &mut SceState) {}
}

impl SceCommandDlgSel {
    pub fn new(mut list: Vec<String>) -> Self {
        list.reverse();
        Self {
            list,
            highlighted: 0,
            input_ready: false,
        }
    }
}
