//! PAL3 Shen Shu. Types 37 and 38 use circular occupancy, independent
//! of the rendered mesh. See docs/reverse/MECHANISMS_M16.md.
use super::*;

pub(super) struct Flower {
    layer: usize,
    center: (i32, i32),
    radius: i32,
    height: f32,
    enabled: bool,
    lift: bool,
}

impl Flower {
    fn contains(&self, layer: usize, x: i32, z: i32) -> bool {
        let dx = i64::from(x) - i64::from(self.center.0);
        let dz = i64::from(z) - i64::from(self.center.1);
        let r = i64::from(self.radius);
        self.layer == layer && dx.abs() <= r && dz.abs() <= r && dx * dx + dz * dz <= r * r
    }
}

impl Nav {
    // 42a010 -> 421dd0. Keep an off-map center signed until clipping.
    fn register_flower(&self, node: &ScnNode, entity: &ComRc<IEntity>, open: bool) {
        let layer = usize::from(node.nav_layer);
        let Some(map) = self.nav_file.maps.get(layer) else {
            return;
        };
        let Some((min, max)) = ScnScene::mechanism_bounds(entity) else {
            return;
        };
        let middle = Vec3::scalar_mul(0.5, &Vec3::add(&min, &max));
        let t = entity.transform();
        let t = t.borrow();
        let matrix = t.matrix();
        let project = |row: usize| {
            (f64::from(middle.x) * f64::from(matrix[row][0])
                + f64::from(middle.y) * f64::from(matrix[row][1])
                + f64::from(middle.z) * f64::from(matrix[row][2])
                + f64::from(matrix[row][3])) as f32
        };
        let center = Self::object_cell(&Vec3::new(project(0), 0., project(2)), &map.min_coord);
        let size = Vec3::sub(&max, &min);
        let lift = node.node_type == 38;
        let radius = ((size.x.min(size.z) + 18.) / 12.) as i32 / 2 + i32::from(lift);
        self.flowers.borrow_mut().insert(
            node.index,
            Flower {
                layer,
                center,
                radius,
                height: node.position.y,
                enabled: lift || open,
                lift,
            },
        );
    }

    pub(super) fn apply_flower_floor(&self, layer: usize, x: i32, z: i32, point: &mut NavMapPoint) {
        let flowers = self.flowers.borrow();
        if let Some(f) = flowers.values().find(|f| f.contains(layer, x, z)) {
            // 421380: closing a type 37 removes its extra passability only.
            point.height = if f.lift || point.distance_to_border == 0 {
                f.height
            } else {
                point.height.max(f.height)
            };
            if f.enabled {
                point.distance_to_border = point.distance_to_border.max(2);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct FlowerState {
    closed: Cell<bool>,
    contact: Cell<Option<(u16, f32)>>,
    ride: RefCell<Option<Ride>>,
}

struct Ride {
    id: u16,
    player: String,
    layer: u16,
    from: Vec3,
    center: Vec3,
    offset: f32,
    proc_id: u32,
    elapsed: Option<f32>,
}

impl ScnScene {
    pub(super) fn flower_model<'a>(&self, node: &'a ScnNode) -> &'a str {
        if node.node_type == 37 && self.flowers.closed.get() {
            "_a2.pol"
        } else {
            &node.name
        }
    }

    pub(super) fn register_flower(&self, node: &ScnNode, entity: &ComRc<IEntity>) {
        self.nav
            .register_flower(node, entity, !self.flowers.closed.get());
    }

    pub(super) fn restore_flowers(&self, state: &PersistentState, skip: &[u16]) {
        if !self.nav.native || !self.name().eq_ignore_ascii_case("M16") {
            return;
        }
        self.flowers.contact.set(None);
        self.flowers.ride.borrow_mut().take();
        // The lift is temporary. Reusing a scene must reset both the
        // rendered surface and the navigation height after a ride.
        for node in self
            .scn_file
            .nodes
            .iter()
            .filter(|node| node.node_type == 38)
        {
            if let Some(floor) = self.nav.flowers.borrow_mut().get_mut(&node.index) {
                floor.height = node.position.y;
            }
            if let Some(entity) = self.get_root_object(node.index.into()) {
                entity.transform().borrow_mut().set_position(&node.position);
            }
        }
        // 423db3/42bc99 derive the global flag from the unique type 23
        // whose third parameter is 1. The save already owns this switch.
        let closed = !(self.sub_name() == "4" && skip.contains(&22))
            && state
                .mechanism_states("M16", "4")
                .and_then(|s| s.get(&22))
                .is_some_and(|s| s.switched != 0);
        let changed = self.flowers.closed.get() != closed;
        self.set_flowers_closed(closed);
        if changed {
            self.refresh_flower_switch();
        }
    }

    pub(super) fn refresh_flower_switch(&self) {
        let Some(node) = self
            .scn_file
            .nodes
            .iter()
            .find(|n| n.node_type == 23 && n.ladder_nav_coord2.0 == 1)
        else {
            return;
        };
        let name = if self.flowers.closed.get() {
            "_c1.cvd"
        } else {
            "_c.cvd"
        };
        let Some(entity) = self.asset_mgr.load_scn_cvd(
            self.name(),
            &self.scn_file.scn_base_name,
            name,
            self.scn_file.is_night,
            node.index,
        ) else {
            return;
        };
        Self::apply_position_rotation(
            entity.clone(),
            &node.position,
            node.rotation.to_radians(),
            node.rendered_pitch().to_radians(),
        );
        cvd_entity::configure_scene_playback(&entity, node.node_type, node.ladder_nav_coord1.1);
        cvd_entity::configure_scene_materials(
            &entity,
            &self.scene.lighting(),
            self.name(),
            self.scn_file.is_night,
        );
        cvd_entity::set_animation_time(&entity, 0.);
        self.scene.remove_entities_by_name(&entity.name());
        self.scene.add_entity(entity);
    }

    pub(super) fn set_flowers_closed(&self, closed: bool) {
        if self.flowers.closed.replace(closed) == closed {
            return;
        }
        for node in self.scn_file.nodes.iter().filter(|n| n.node_type == 37) {
            if let Some(entity) = self.load_object(node) {
                self.scene.remove_entities_by_name(&entity.name());
                self.scene.add_entity(entity);
            }
        }
    }

    pub(super) fn flower_ride_active(&self) -> bool {
        self.flowers.ride.borrow().is_some()
    }

    fn lift_at(&self, layer: usize, position: Vec3) -> Option<(u16, f32)> {
        let flowers = self.nav.flowers.borrow();
        if flowers.is_empty() {
            return None;
        }
        let map = self.nav.nav_file.maps.get(layer)?;
        let (x, z) = Nav::object_cell(&position, &map.min_coord);
        let (&id, floor) = flowers
            .iter()
            .find(|(_, floor)| floor.lift && floor.contains(layer, x, z))?;
        self.get_root_object(id.into())?
            .visible()
            .then_some((id, floor.height))
    }

    // 41ee60 admits type 38 as well as a type 44 jump area. For the
    // field jump button, request the PC's same-position landing. No
    // creek, facing change or free navigation through the void is needed.
    pub(super) fn lift_landing(&self, layer: usize, from: Vec3) -> Option<Vec3> {
        let (_, height) = self.lift_at(layer, from)?;
        Some(Vec3::new(from.x, height, from.z))
    }

    // First contact resets the timer. Landing from a jump requests the
    // opposite direction immediately (415cf1 -> 420b40, mode 3).
    pub(crate) fn enter_flower(&self, layer: usize, position: Vec3, dt: f32, landed: bool) -> bool {
        if self.flytraps.present.get() && self.enter_flytrap(layer, position) {
            return true;
        }
        if self.nav.flowers.borrow().is_empty()
            || self.mechanism_input_locked()
            || self.mechanism_script_running.get()
        {
            return false;
        }
        let Some((id, _)) = self.lift_at(layer, position) else {
            self.flowers.contact.set(None);
            return false;
        };
        let timer = match self.flowers.contact.get() {
            Some((last, t)) if last == id && !landed => t + dt.max(0.),
            _ => 0.,
        };
        self.flowers.contact.set(Some((id, timer)));
        if !landed && timer < 4. {
            return false;
        }
        let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == id) else {
            return false;
        };
        let (up, down) = node.ladder_nav_coord1;
        let proc_id = if landed { down } else { up };
        if proc_id <= 0 {
            return false;
        }
        let Some((player, current_layer)) = self.mechanism_player.borrow().clone() else {
            return false;
        };
        if layer != current_layer {
            return false;
        }
        self.flowers.contact.set(None);
        *self.flowers.ride.borrow_mut() = Some(Ride {
            id,
            player: player.name(),
            layer: node.nav_layer,
            from: position,
            center: node.position,
            offset: if landed { -200. } else { 200. },
            proc_id: proc_id as u32,
            elapsed: None,
        });
        Self::idle_mechanism_role(player);
        true
    }

    pub(super) fn advance_flower(&self, dt: f32) -> Option<u32> {
        let mut slot = self.flowers.ride.borrow_mut();
        let ride = slot.as_mut()?;
        let Some(player) = self.controlled_mechanism_role(&ride.player) else {
            *slot = None;
            return None;
        };
        let Some(elapsed) = ride.elapsed else {
            let step = self.advance_object_approach(
                &player,
                ride.layer as usize,
                ride.from,
                ride.center,
                dt,
            );
            if !matches!(step, PickupWalk::Moving) {
                Self::idle_mechanism_role(player);
                ride.elapsed = Some(0.);
            }
            return None;
        };
        let sum = f64::from(elapsed) + f64::from(dt);
        let elapsed = (sum as f32).min(3.);
        ride.elapsed = Some(elapsed);
        let weight = (1. - (f64::from(std::f32::consts::PI) * f64::from(elapsed / 3.)).cos()) * 0.5;
        let mut position = ride.center;
        position.y = (f64::from(position.y) + f64::from(ride.offset) * weight) as f32;
        if let Some(entity) = self.get_root_object(ride.id.into()) {
            entity.transform().borrow_mut().set_position(&position);
        }
        if let Some(floor) = self.nav.flowers.borrow_mut().get_mut(&ride.id) {
            floor.height = position.y;
        }
        // 42f460 copies the moving surface Y directly, without the idle +1.
        Self::carry_role(&player, position.y, ride.layer);
        if sum < 3. {
            return None;
        }
        let proc_id = ride.proc_id;
        *slot = None;
        Some(proc_id)
    }
}

#[cfg(test)]
#[path = "mechanism_tests/flowers.rs"]
mod tests;
