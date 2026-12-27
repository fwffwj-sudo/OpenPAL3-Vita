use crate::scripting::sce::{
    SceCommand, SceState,
    field::{CameraMotion, CameraPose},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneExt;
use radiance::comdef::ISceneManager;
use radiance::math::Vec3;

#[derive(Debug, Clone)]
pub struct SceCommandCameraMove {
    position: Vec3,
    motion: CameraMotion,
}

impl SceCommand for SceCommandCameraMove {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        dt: f32,
    ) -> bool {
        let fast = state.fast_forward();
        if let Some(pose) = &mut state.field.camera {
            return self.motion.update(pose, dt, fast, |pose, start, t| {
                let eye = Vec3::lerp(&start.eye(), &self.position, t);
                *pose = CameraPose::from_eye(eye, pose.yaw, pose.pitch, pose.radius);
                pose.apply(&scene_manager);
            });
        }
        let scene = scene_manager.scene().unwrap();
        {
            let mut c = scene.camera_mut();
            c.transform_mut().set_position(&self.position);
        };

        return true;
    }
}

impl SceCommandCameraMove {
    pub fn new(
        position_x: f32,
        position_y: f32,
        position_z: f32,
        duration: f32,
        easing: i32,
    ) -> Self {
        Self {
            position: Vec3::new(position_x, position_y, position_z),
            motion: CameraMotion::new(duration, easing),
        }
    }
}
