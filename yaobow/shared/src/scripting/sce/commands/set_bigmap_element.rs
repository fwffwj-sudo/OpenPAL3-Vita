use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandSetBigMapElement {
    id: i32,
    option: i32,
}

impl SceCommand for SceCommandSetBigMapElement {
    fn update(
        &mut self,
        _scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            state.global_state_mut().persistent_state_mut()
                .set_world_destination(self.id, self.option);
        }
        true
    }
}

impl SceCommandSetBigMapElement {
    pub fn new(id: i32, option: i32) -> Self {
        Self { id, option }
    }
}
