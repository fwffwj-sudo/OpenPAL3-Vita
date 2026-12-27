use super::*;
use crate::openpal3::scene::ClickTarget;
use imgui::MouseButton;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct FieldPointer {
    press: Option<([f32; 2], ClickTarget)>,
    route: Option<Route>,
    context: Option<(usize, usize, i32)>,
}

struct Route {
    target: ClickTarget,
    anchor: Vec3,
    path: VecDeque<Vec3>,
    last: Option<Vec3>,
}

impl AdventureDirectorProps {
    pub(super) fn field_pointer_enabled(&self) -> bool {
        let state = self.sce_vm.state();
        state.asset_mgr().game() == crate::GameType::PAL3
            && !self.sce_vm.is_busy() && !self.sce_vm.is_loading()
            && !state.status_renderer().is_menu_open()
            && state.curtain().abs() <= f32::EPSILON && !state.fast_forward()
    }

    pub(super) fn field_pointer_step(
        &mut self, pointer: &mut FieldPointer, direction: &mut Vec3,
    ) -> (Option<Vec3>, Option<ClickTarget>) {
        let scene_rc = self.scene_manager.scn_scene().unwrap();
        let scene = scene_rc.inner::<ScnScene>();
        let input = self.input_engine.borrow();
        let ui = self.ui.ui();
        if scene.treasure_mouse_active() || ui.is_mouse_clicked(MouseButton::Right)
            || [Key::GamePadSouth, Key::Escape, Key::GamePadEast, Key::GamePadNorth, Key::F]
                .into_iter().any(|key| input.get_key_state(key).pressed())
        {
            *pointer = Default::default();
            return (None, None);
        }
        let role = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1).unwrap();
        let from = role.transform().borrow().position();
        let layer = RoleController::get_role_controller(role).unwrap().inner::<RoleController>().nav_layer();
        let leader = self.sce_vm.global_state().role_controlled();
        let context = (scene as *const ScnScene as usize, layer, leader);
        if pointer.context != Some(context) {
            *pointer = FieldPointer { context: Some(context), ..Default::default() };
        }

        let io = ui.io();
        let [x, y] = io.mouse_pos;
        let [w, h] = io.display_size;
        // The P7 HUD paints directly, outside ImGui window capture. Its
        // visible dial is 71x90 native pixels (status_ui.p7).
        let scale = h * 0.22 / 128.;
        let blocked = io.want_capture_mouse || ui.is_any_item_active()
            || x < 0. || x >= w || y < 0. || y >= h
            || (x >= w - 71. * scale && y < 96. * scale);
        if ui.is_mouse_clicked(MouseButton::Left) {
            pointer.route = None;
            pointer.press = if blocked { None } else {
                scene.pick_field(layer, leader, [x, y], [w, h]).map(|t| ([x, y], t))
            };
        }
        if blocked || pointer.press.is_some_and(|([px, py], _)| (x-px).hypot(y-py) > 16.) {
            pointer.press = None;
        }
        if ui.is_mouse_released(MouseButton::Left)
            && let Some((_, target)) = pointer.press.take()
            && let Some(anchor) = scene.click_position(layer, target)
        {
            if let Some(path) = scene.click_route(layer, from, target, anchor) {
                pointer.route = Some(Route { target, anchor, path, last: None });
            } else {
                self.sce_vm.state_mut().show_mechanism_notice("走不到那里。".into());
            }
        }
        let Some(mut route) = pointer.route.take() else { return (None, None) };
        let Some(anchor) = scene.click_position(layer, route.target) else { return (None, None) };
        let shift = Vec3::sub(&anchor, &route.anchor).norm();
        if shift > 12. || (route.path.is_empty() && shift > 0.1) {
            let Some(path) = scene.click_route(layer, from, route.target, anchor) else {
                return (None, None);
            };
            route.path = path;
            route.anchor = anchor;
        }
        // A moving gate or platform may invalidate a previously valid step.
        if route.last.is_some_and(|p| p.x == from.x && p.z == from.z) {
            return (None, None);
        }
        while route.path.front().is_some_and(|p| (p.x-from.x).hypot(p.z-from.z) < 0.1) {
            route.path.pop_front();
        }
        let Some(&next) = route.path.front() else {
            return (None, Some(route.target));
        };
        *direction = Vec3::new(next.x-from.x, 0., next.z-from.z);
        direction.normalize();
        route.last = Some(from);
        pointer.route = Some(route);
        (Some(next), None)
    }

    pub(super) fn finish_field_click(&mut self, scene: &ScnScene, layer: usize, from: Vec3, target: ClickTarget) {
        if let ClickTarget::Ladder(id) = target {
            if !scene.mechanism_input_locked()
                && scene.click_position(layer, target).is_some()
                && let Some(ladder) = scene.ladder_at(layer, &from, Some(id))
            {
                self.use_ladder(from, ladder);
            }
            return;
        }
        if let ClickTarget::Ground(dest) = target {
            let Some(landing) = scene.click_jump(layer, from, dest) else { return };
            if self.start_field_jump(scene, from, landing) && Vec3::sub(&dest, &landing).norm() > 24. {
                self.pointer.route = Some(Route {
                    target, anchor: dest, path: VecDeque::from([dest]), last: None,
                });
            }
            return;
        }
        if let Some(p) = scene.click_position(layer, target)
            && (p.x - from.x).hypot(p.z - from.z) > 0.1
            && let Some(role) = self.scene_manager.get_resolved_role(self.sce_vm.state(), -1)
        {
            role.transform().borrow_mut().look_at(&Vec3::new(p.x, from.y, p.z));
        }
        if let Some(proc_id) = scene.activate_click(layer, from, target) {
            self.sce_vm.call_proc(proc_id);
        }
    }
}
