//! Movable PAL3 blocks. The position belongs to the block's scene
//! record. The occupancies are derived from the model at that position.
use super::super::mechanism::{MechanismAction, MechanismState};
use super::*;
use crate::openpal3::combat::lifecycle::contact::pursuit::Overlay;

const PUSH: f32 = 50.;
const SPEED: f32 = 80.;

#[cfg(test)]
#[path = "crates_tests.rs"]
mod tests;

// 42bfe0. The two lanes of the underworld lock are mutually exclusive.
// Pushing back from either end returns to the neutral position.
fn lock_state(current: u8, dz: f32) -> Option<u8> {
    match (
        current,
        if dz.abs() < 0.5 {
            0
        } else {
            dz.signum() as i32
        },
    ) {
        (0, -1) => Some(1),
        (0, 1) => Some(2),
        (1, 1) | (2, -1) => Some(0),
        _ => None,
    }
}

impl ScnScene {
    // M06/500 drops the party underground. Each return starts at the same
    // censer, unlike ordinary crates and the persistent underworld locks.
    // Normalize the snapshot and older saves, never the live push animation.
    pub(super) fn reset_censer_pose(&self, id: u16, state: &mut MechanismState) {
        if id != 9
            || !self.nav.native
            || self.sub_name() != "2"
            || !self.name().eq_ignore_ascii_case("m06")
        {
            return;
        }
        if let Some(action) = &mut state.action
            && action.phase == ActionPhase::Idle
            && let Some(node) = self
                .scn_file
                .nodes
                .iter()
                .find(|n| n.index == id && n.node_type == 11 && n.sce_proc_id == 500)
        {
            *action = MechanismAction::idle(node.position);
        }
    }

    pub(super) fn apply_crate_pose(&self, m: &Mechanism, entity: &ComRc<IEntity>) {
        let Some(action) = &m.state.action else {
            return;
        };
        let position = action.position;
        entity.transform().borrow_mut().set_position(&position);
        entity.set_visible(m.active);
        // 42a010 removes just this object. A different box can share
        // an edge cell and must keep blocking it.
        let mut boxes = self.nav.box_cells.borrow_mut();
        let mut tops = self.nav.crate_tops.borrow_mut();
        boxes.retain(|_, ids| {
            ids.retain(|&id| id != m.id);
            !ids.is_empty()
        });
        tops.retain(|_, objects| {
            objects.retain(|&(id, _)| id != m.id);
            !objects.is_empty()
        });
        if !m.active || m.action_locked() {
            return;
        }
        let layer = usize::from(m.layer);
        let Some(map) = self.nav.nav_file.maps.get(layer) else {
            return;
        };
        let Some((min, max)) = Self::object_bounds(entity) else {
            return;
        };
        let bounds = OrientedBox::from_bounds(min, max, entity.transform().borrow().matrix(), 1.);
        let (center, size, axes) = bounds.projection();
        // 421303..42133e: only mode 1 supplies a walkable top. A
        // spent/immovable block still provides its entire surface.
        let height = position.y + (max.y - min.y);
        Overlay::model_cells(
            11,
            m.mode(),
            center,
            size,
            axes,
            [map.min_coord.x, map.min_coord.z],
            [map.width as usize, map.height as usize],
            |x, z| {
                if m.mode() == 1 {
                    tops.entry((layer, x, z)).or_default().push((m.id, height));
                } else {
                    boxes.entry((layer, x, z)).or_default().push(m.id);
                }
            },
        );
    }

    pub(super) fn begin_crate_push(&self, m: &mut Mechanism, from: Vec3) {
        if !m.active || m.state.remaining == 0 || m.action_locked() {
            return;
        }
        let Some(entity) = self.get_root_object(m.id.into()) else {
            return;
        };
        let Some((player, layer)) = self.mechanism_player.borrow().clone() else {
            return;
        };
        if layer != usize::from(m.layer) {
            return;
        }
        let Some(slot) = Self::chest_role(&player.name()) else {
            return;
        };
        let Some((min, max)) = Self::object_bounds(&entity) else {
            return;
        };
        // 424c20 chooses the nearest world-axis side, independently of
        // the yaw used to draw the mesh and compute its occupied cells.
        let offset = [-12., 4., 4., 9., 12.][slot];
        let dx = max.x - min.x + offset;
        let dz = max.z - min.z + offset;
        let p = entity.transform().borrow().position();
        let distance = |v: &Vec3| (v.x - from.x).hypot(v.z - from.z);
        let Some(target) = [
            Vec3::new(p.x - dx, from.y, p.z),
            Vec3::new(p.x + dx, from.y, p.z),
            Vec3::new(p.x, from.y, p.z - dz),
            Vec3::new(p.x, from.y, p.z + dz),
        ]
        .into_iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b))) else {
            return;
        };
        if distance(&target) >= 600. || !self.nav.chest_line_clear(layer, from, target, m.id) {
            return;
        }
        let Some(action) = &mut m.state.action else {
            return;
        };
        action.phase = ActionPhase::Approach;
        action.player = Some(player.name());
        action.origin = from;
        action.target = target;
        action.elapsed = 0.;
        if m.state.remaining != u8::MAX {
            m.state.remaining -= 1;
        }
        self.apply_crate_pose(m, &entity);
    }

    // The four lower corners must stay on valid ground. The box has
    // already been removed from the grid for the duration of the push.
    fn crate_can_move(&self, id: u16, layer: usize, entity: &ComRc<IEntity>, center: Vec3) -> bool {
        let Some((min, max)) = Self::object_bounds(entity) else {
            return false;
        };
        let t = entity.transform();
        let mut t = t.borrow().clone();
        t.set_position(&center);
        let mat = t.matrix();
        for x in [min.x, max.x] {
            for z in [min.z, max.z] {
                let p = Vec3::new(
                    center.x + mat[0][0] * x + mat[0][2] * z,
                    center.y,
                    center.z + mat[2][0] * x + mat[2][2] * z,
                );
                let Some((x, z)) = self.nav.cell_at(layer, &p) else {
                    return false;
                };
                if self
                    .nav
                    .support(layer, x, z, None)
                    .is_none_or(|v| v.distance_to_border == 0)
                {
                    return false;
                }
            }
        }
        // Adjacent blocks can project into the same 12-unit border cell
        // without actually touching (M24/5 #11). Check the world boxes.
        let moving = OrientedBox::from_bounds(min, max, mat, 1.);
        self.scn_file
            .nodes
            .iter()
            .filter(|n| {
                n.index != id
                    && usize::from(n.nav_layer & 0xff) == layer
                    && (matches!(n.node_type, 11 | 12 | 26 | 30 | 41)
                        || (n.node_type == 23 && n.ladder_nav_coord1.0 == 1))
            })
            .all(|node| {
                if self.nav.hidden_boxes.borrow().contains(&node.index) {
                    return true;
                }
                let Some(other) = self
                    .get_root_object(node.index.into())
                    .filter(|o| o.visible())
                else {
                    return true;
                };
                let Some((min, max)) = Self::object_bounds(&other) else {
                    return true;
                };
                let fixed =
                    OrientedBox::from_bounds(min, max, other.transform().borrow().matrix(), 1.);
                !moving.intersects(&fixed)
            })
    }

    // The player's center can round into the last row of the new footprint.
    // Only leave through the side from which the player pushed.
    fn finish_crate_push(
        &self,
        m: &mut Mechanism,
        entity: &ComRc<IEntity>,
        player: &ComRc<IEntity>,
        dir: Vec3,
    ) {
        let action = m.state.action.as_mut().unwrap();
        action.phase = ActionPhase::Idle;
        action.player = None;
        self.apply_crate_pose(m, entity);
        let layer = usize::from(m.layer);
        let mut pos = player.transform().borrow().position();
        if let Some((mut x, mut z)) = self.nav.cell_at(layer, &pos) {
            let inside = |x, z| {
                self.nav
                    .box_cells
                    .borrow()
                    .get(&(layer, x, z))
                    .is_some_and(|ids| ids.contains(&m.id))
            };
            if inside(x, z) && (dir.x != 0. || dir.z != 0.) {
                while inside(x, z) {
                    x -= dir.x.round() as i32;
                    z -= dir.z.round() as i32;
                }
                if let Some(to) = self.walk_cell_center(layer, (x, z)) {
                    pos = to;
                }
            }
        }
        if let Some(floor) = self
            .nav
            .point_at(layer, &pos)
            .filter(|v| v.distance_to_border > 0)
        {
            pos.y = floor.height + 1.;
            player.transform().borrow_mut().set_position(&pos);
        }
        Self::idle_mechanism_role(player.clone());
    }

    // Return true only for a complete 50-unit move. A blocked attempt
    // can move the box partially, but cannot fire a story procedure.
    pub(super) fn advance_crate(&self, m: &mut Mechanism, dt: f32) -> bool {
        let mode = m.mode();
        let layer = usize::from(m.layer);
        let Some(action) = m.state.action.as_mut() else {
            return false;
        };
        let entity = self.get_root_object(m.id.into());
        let player = action
            .player
            .as_deref()
            .and_then(|name| self.controlled_mechanism_role(name));
        let (Some(entity), Some(player)) = (entity, player) else {
            action.phase = ActionPhase::Idle;
            action.player = None;
            self.apply_mechanism_pose(m, false);
            return false;
        };
        if action.phase == ActionPhase::Approach {
            match self.advance_object_approach(&player, layer, action.origin, action.target, dt) {
                PickupWalk::Moving => return false,
                PickupWalk::Blocked => {
                    self.finish_crate_push(m, &entity, &player, Vec3::new(0., 0., 0.));
                    return false;
                }
                PickupWalk::Arrived => {}
            }
            let diff = Vec3::sub(&action.position, &action.target);
            let dir = if diff.x.abs() > diff.z.abs() {
                Vec3::new(diff.x.signum(), 0., 0.)
            } else {
                Vec3::new(0., 0., diff.z.signum())
            };
            action.origin = action.position;
            action.target = if mode == 2 && lock_state(m.state.switched, dir.z).is_none() {
                action.origin
            } else {
                Vec3::add(&action.origin, &Vec3::scalar_mul(PUSH, &dir))
            };
            action.phase = ActionPhase::Moving;
            let pos = player.transform().borrow().position();
            player
                .transform()
                .borrow_mut()
                .look_at(&Vec3::add(&pos, &dir));
            if let Some(c) = RoleController::get_role_controller(player.clone()) {
                c.inner::<RoleController>()
                    .try_play_anim("c06", RoleAnimationRepeatMode::Repeat(1));
            }
            self.mechanism_sounds.borrow_mut().push("we025".into());
            return false;
        }
        let dir = Vec3::scalar_mul(1. / PUSH, &Vec3::sub(&action.target, &action.origin));
        action.elapsed += dt;
        if dir.norm2() < 0.5 {
            if action.elapsed > 1. {
                self.finish_crate_push(m, &entity, &player, dir);
            }
            return false;
        }
        let done = action.elapsed > PUSH / SPEED;
        let to = if done {
            action.target
        } else {
            Vec3::add(
                &action.origin,
                &Vec3::scalar_mul(action.elapsed * SPEED, &dir),
            )
        };
        let from = action.position;
        let mut blocked = false;
        // Bound each substep even if a frame straddles an entire push.
        let steps = (Vec3::sub(&to, &from).norm() / 4.).ceil().max(1.) as u32;
        for step in 1..=steps {
            let next = Vec3::lerp(&from, &to, step as f32 / steps as f32);
            if !self.crate_can_move(m.id, layer, &entity, next) {
                blocked = true;
                break;
            }
            action.position = next;
        }
        entity
            .transform()
            .borrow_mut()
            .set_position(&action.position);
        let pos = player.transform().borrow().position();
        player
            .transform()
            .borrow_mut()
            .set_position(&Vec3::add(&pos, &Vec3::sub(&action.position, &from)));
        if !done && !blocked {
            return false;
        }
        if mode == 2 && !blocked {
            m.state.switched = lock_state(m.state.switched, dir.z).unwrap();
        }
        self.finish_crate_push(m, &entity, &player, dir);
        !blocked
    }

    pub(super) fn link_crate_gates(&self, mechanisms: &mut [Mechanism], id: u16, state: u8) {
        let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == id) else {
            return;
        };
        for (which, gate) in [(1, node.ladder_nav_coord1.1), (2, node.ladder_nav_coord2.0)] {
            let Some(door) = mechanisms
                .iter_mut()
                .find(|m| i32::from(m.id) == gate && m.kind == 30)
            else {
                continue;
            };
            let Some(entity) = self.get_root_object(gate) else {
                continue;
            };
            let Some((min, max)) = Self::object_bounds(&entity) else {
                continue;
            };
            if door.set_crate_gate(state == which, max.y - min.y) {
                self.apply_mechanism_pose(door, false);
                self.mechanism_sounds.borrow_mut().push("wg005".into());
            }
        }
    }
}
