use crate::{
    openpal3::directors::SceneManagerExtensions,
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::{
    comdef::{IEntityExt, ISceneExt, ISceneManager},
    math::Vec3,
};

#[derive(Debug, Clone)]
pub struct SceCommandCameraDefault {}

impl SceCommand for SceCommandCameraDefault {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 {
            state.field.object = None;
            state.field.tracking = true;
            state.field.pending_yaw = None;
            state.field.camera = None;
            if let Some(role) = scene_manager.get_resolved_role(state, -1) {
                let pose = super::super::field::CameraPose {
                    pivot: role.transform().borrow().position(),
                    yaw: -0.91891587,
                    pitch: -0.53,
                    radius: 1144.,
                };
                // op33 rotates around this pivot even when op28 hides the
                // leader in between (Q17/1006, leaving Zhenjiang). Without
                // the pose it rotates the entire view about the world origin.
                pose.apply(&scene_manager);
                state.field.camera = Some(pose);
                return true;
            }
        }
        let target = Vec3::new(0., 0., 0.);
        let scene = scene_manager.scene().unwrap();
        scene
            .camera_mut()
            .transform_mut()
            .set_position(&Vec3::new(300., 200., 300.))
            .look_at(&target);
        return true;
    }
}

impl SceCommandCameraDefault {
    pub fn new(_unknown: i32) -> Self {
        Self {}
    }
}
