use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandGetCombat {
    var: i16,
}

impl SceCommand for SceCommandGetCombat {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        // An absent PAL3 battle result must not count as a victory.
        let result = state.asset_mgr().game() != crate::GameType::PAL3
            || state.global_state().story_battle().last_result();
        state
            .context_mut()
            .current_proc_context_mut()
            .set_local(self.var, i32::from(result));
        true
    }
}

impl SceCommandGetCombat {
    pub fn new(var: i16) -> Self {
        Self { var }
    }
}
