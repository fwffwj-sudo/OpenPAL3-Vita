//! Keep ordinary walking, encounters and switches out of the gap between
//! floors. The live layer and the save change together on the last frame.
use super::*;

pub(super) struct Motion {
    id: u16,
    layer: usize,
    from: Vec3,
    mount: Vec3,
    dismount: Vec3,
    landing: Vec3,
    approach: f32,
    climb: f32,
    exit: f32,
    elapsed: f32,
}

impl AdventureDirectorProps {
    pub(super) fn start_ladder(&mut self, id: u16, from: Vec3, entry: Vec3, landing: Vec3, layer: usize) {
        let Some(role) = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1) else { return };
        let Some(controller) = RoleController::get_role_controller(role.clone()) else { return };
        let controller = controller.inner::<RoleController>();
        let mut mount = Vec3::lerp(&entry, &landing, 0.2);
        let mut dismount = Vec3::lerp(&entry, &landing, 0.8);
        mount.y = entry.y;
        dismount.y = landing.y;
        let approach = (Vec3::sub(&mount, &from).norm() / 145.).max(0.12);
        let climb = (Vec3::sub(&dismount, &mount).norm() / 96.).max(0.55);
        let exit = (Vec3::sub(&landing, &dismount).norm() / 145.).max(0.12);
        if (mount.x, mount.z) != (from.x, from.z) {
            role.transform().borrow_mut().look_at(&Vec3::new(mount.x, from.y, mount.z));
        }
        controller.walk();
        self.ladder = Some(Motion {
            id, layer, from, mount, dismount, landing, approach, climb, exit, elapsed: 0.,
        });
        log::info!("PAL3 ladder {id} start {from:?} -> {landing:?} layer={layer}");
    }

    pub(super) fn advance_ladder(&mut self, dt: f32) -> bool {
        let Some(mut m) = self.ladder.take() else { return false };
        let Some(role) = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1) else {
            return false;
        };
        let Some(controller) = RoleController::get_role_controller(role.clone()) else { return false };
        let controller = controller.inner::<RoleController>();
        let prev = m.elapsed;
        if dt.is_finite() {
            m.elapsed += dt.clamp(0., 0.1);
        }
        let exit_at = m.approach + m.climb;
        let done = m.elapsed >= exit_at + m.exit;
        let position = if m.elapsed < m.approach {
            Vec3::lerp(&m.from, &m.mount, m.elapsed / m.approach)
        } else if m.elapsed < exit_at {
            if prev < m.approach {
                // Face the high end in both directions.
                let up = m.dismount.y > m.mount.y;
                if (m.mount.x, m.mount.z) != (m.dismount.x, m.dismount.z) {
                    let mut facing = Vec3::sub(&m.dismount, &m.mount);
                    if !up {
                        facing = Vec3::sub(&m.mount, &m.dismount);
                    }
                    let p = role.transform().borrow().position();
                    role.transform().borrow_mut().look_at(&Vec3::new(p.x + facing.x, p.y, p.z + facing.z));
                }
                let clip = if up { "c05" } else { "c052" };
                if !controller.try_play_anim(clip, RoleAnimationRepeatMode::Loop) {
                    controller.walk();
                }
            }
            Vec3::lerp(&m.mount, &m.dismount, (m.elapsed - m.approach) / m.climb)
        } else if !done {
            if prev < exit_at {
                let p = role.transform().borrow().position();
                if (p.x, p.z) != (m.landing.x, m.landing.z) {
                    role.transform().borrow_mut().look_at(&Vec3::new(m.landing.x, p.y, m.landing.z));
                }
                controller.walk();
            }
            Vec3::lerp(&m.dismount, &m.landing, (m.elapsed - exit_at) / m.exit)
        } else {
            m.landing
        };
        role.transform().borrow_mut().set_position(&position);
        self.track_field_camera(&position);
        if !done {
            self.ladder = Some(m);
            return true;
        }
        controller.set_nav_layer(m.layer);
        controller.idle();
        if let Some(scene) = self.scene_manager.scn_scene() {
            let scene = scene.inner::<ScnScene>();
            scene.set_mechanism_player(Some((role.clone(), m.layer)));
            self.layer_switch_triggered = scene.test_nav_layer_trigger(m.layer, &position);
        }
        let mut saved = self.sce_vm.global_state_mut().persistent_state_mut();
        saved.set_nav_layer(m.layer);
        saved.set_position(position);
        saved.capture_facing(&role.transform().borrow());
        log::info!("PAL3 ladder {} landed {position:?} layer={}", m.id, m.layer);
        true
    }
}
