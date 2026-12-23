use crate::scripting::sce::{SceCommand, SceState};
use crosscom::ComRc;
use imgui::Ui;
use radiance::comdef::ISceneExt;
use radiance::comdef::ISceneManager;
use radiance::math::Vec3;

#[derive(Debug, Clone)]
pub struct SceCommandCameraSet {
    radius: f32,
    y_rot: f32,
    x_rot: f32,
    position: Vec3,
}

impl SceCommand for SceCommandCameraSet {
    fn update(
        &mut self,
        scene_manager: ComRc<ISceneManager>,
        _ui: &Ui,
        state: &mut SceState,
        _delta_sec: f32,
    ) -> bool {
        if state.asset_mgr().game() == crate::GameType::PAL3 && self.radius > 0. {
            let pose = super::super::field::CameraPose::from_eye(
                self.position,
                -self.y_rot,
                self.x_rot,
                self.radius,
            );
            pose.apply(&scene_manager);
            state.field.camera = Some(pose);
            return true;
        }
        state.field.camera = None;
        let scene = scene_manager.scene().unwrap();
        let target = Vec3::add(
            &scene.camera().transform().position(),
            &Vec3::new(0., 0., -1.),
        );
        {
            let mut c = scene.camera_mut();
            c.transform_mut()
                .look_at(&target)
                .set_position(&self.position)
                .rotate_axis_angle_local(&Vec3::UP, self.y_rot)
                .rotate_axis_angle_local(&Vec3::new(1., 0., 0.), self.x_rot);
        };

        return true;
    }
}

impl SceCommandCameraSet {
    pub fn new(
        y_rot: f32,
        x_rot: f32,
        radius: f32,
        position_x: f32,
        position_y: f32,
        position_z: f32,
    ) -> Self {
        Self {
            radius,
            y_rot: -y_rot.to_radians(),
            x_rot: x_rot.to_radians(),
            position: Vec3::new(position_x, position_y, position_z),
        }
    }
}
