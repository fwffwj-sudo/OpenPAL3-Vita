use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandGetAppr {
    var: i16,
}

impl SceCommand for SceCommandGetAppr {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        // PAL3 0x4370c0 reads the saved win flag even if 104 skipped re-entry.
        let result = i32::from(
            state.asset_mgr().game() != crate::GameType::PAL3
                || state.global_state().persistent_state().appraisal_won(),
        );
        if self.var < 0 {
            state
                .global_state_mut()
                .persistent_state_mut()
                .set_global(self.var, result)
        } else {
            state.context_mut().set_local(self.var, result)
        }

        true
    }
}

impl SceCommandGetAppr {
    pub fn new(var: i16) -> Self {
        Self { var }
    }
}
