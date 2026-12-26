use crate::{
    GameType,
    openpal3::directors::SceneManagerExtensions,
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneManager;

#[derive(Debug, Clone)]
pub struct SceCommandLkGhost {
    ghost: i32,
}

impl SceCommandLkGhost {
    pub fn new(ghost: i32) -> Self {
        Self { ghost }
    }
}

impl SceCommand for SceCommandLkGhost {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, scenes: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != GameType::PAL3 {
            return;
        }
        let model = if self.ghost == 0 { "105" } else { "106" };
        if !scenes
            .resolve_role_do(state, 2, |_, role| role.switch_script_model(model))
            .unwrap_or(false)
        {
            // A missing actor or damaged clip cannot be fixed by waiting a frame.
            log::warn!("LK_Ghost: could not switch role 2 to {model}, keeping previous form");
        }
    }

    fn update(&mut self, _: ComRc<ISceneManager>, _: &Ui, _: &mut SceState, _: f32) -> bool {
        true
    }
}
