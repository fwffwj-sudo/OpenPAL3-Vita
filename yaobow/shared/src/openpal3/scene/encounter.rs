//! Ordinary PAL3 field actors. The enemy selects a response to the
//! leader before moving. Only newly admitted contact draws a formation.
use super::*;
use crate::openpal3::combat::{
    CombatRng,
    encounter_items::EncounterItems,
    lifecycle::contact::{
        ContactBody,
        pursuit::{self, Phase, Profile},
    },
    setup::draw_ordinary_enemies,
};
pub(super) use pursuit::EncounterPursuit;

use crate::openpal3::loaders::nav_loader::{NavLayerTrigger, NavMap};

fn trigger_center(trigger: &NavLayerTrigger) -> [i32; 2] {
    let (x, z) = trigger.nav_coord_min;
    let (end_x, end_z) = trigger.nav_coord_max;
    [x.midpoint(end_x), z.midpoint(end_z)]
}

fn center(map: &NavMap, [x, z]: [i32; 2]) -> [f32; 3] {
    [
        map.min_coord.x + (x as f32 + 0.5) * 12.,
        0.,
        map.min_coord.z + (z as f32 + 0.5) * 12.,
    ]
}

enum LayerStep {
    Approach(pursuit::Passage),
    Enter(Vec3),
}

/// 0x413010 picks the nearest trigger center within squared distance
/// 32. At its center, 0x413c00 uses the paired center. During movement
/// 7, 0x41b6c0 may cross earlier via a nearby cell in the paired box.
fn chase_layer(
    current: &NavMap,
    other: &NavMap,
    enemy: ContactBody,
    active: Option<usize>,
) -> Option<LayerStep> {
    let here = pursuit::nav_cell(enemy.position, [current.min_coord.x, current.min_coord.z]);
    let triggers = current.layer_triggers.as_ref()?;
    let pick = triggers
        .iter()
        .take(8)
        .enumerate()
        .filter(|(_, t)| t.nav_coord_min.0 != 0 || t.nav_coord_max.0 != 0)
        .map(|(i, t)| {
            let p = trigger_center(t);
            let d = i64::from(p[0].abs_diff(here[0]))
                .saturating_pow(2)
                .saturating_add(i64::from(p[1].abs_diff(here[1])).saturating_pow(2));
            (i, p, d)
        })
        .min_by_key(|(_, _, d)| *d);
    let partner = other.layer_triggers.as_ref()?;
    let enter = |cell: [i32; 2]| {
        let [x, _, z] = center(other, cell);
        let ground = other
            .map
            .get(cell[1] as usize)?
            .get(cell[0] as usize)?
            .height;
        Some(Vec3::new(x, ground, z))
    };
    if let Some(index) = active {
        let t = triggers.get(index)?;
        let (x, z) = t.nav_coord_min;
        let (ex, ez) = t.nav_coord_max;
        if (x..=ex).contains(&here[0]) && (z..=ez).contains(&here[1]) {
            let dest = partner.get(index)?;
            let (x, z) = dest.nav_coord_min;
            let (ex, ez) = dest.nav_coord_max;
            if x <= ex && z <= ez {
                let [px, pz] =
                    pursuit::nav_cell(enemy.position, [other.min_coord.x, other.min_coord.z]);
                if let Some(target) = enter([px.clamp(x, ex), pz.clamp(z, ez)]) {
                    let dx = target.x - enemy.position[0];
                    let dz = target.z - enemy.position[2];
                    let forward = dx * enemy.forward[0] + dz * enemy.forward[2];
                    let dy = target.y - enemy.ground;
                    if forward > 0.3 * dx.hypot(dz) && dx * dx + dz * dz + dy * dy < 72. * 72. {
                        return Some(LayerStep::Enter(target));
                    }
                }
            }
        }
    }
    let (index, cell, distance) = pick?;
    if distance > 32 {
        return None;
    }
    let dest = partner.get(index)?;
    if distance == 0 {
        return enter(trigger_center(dest)).map(LayerStep::Enter);
    }
    Some(LayerStep::Approach(pursuit::Passage::Seek(
        index,
        center(current, cell),
    )))
}

impl ScnScene {
    /// 0x407371 takes the controlled leader's current layer and world X/Z.
    /// NAV +5 is the terrain key even when player clearance is overridden.
    pub(crate) fn battle_terrain(&self, leader: i32) -> Option<u8> {
        let entity = self.get_role_entity(leader)?;
        let controller = RoleController::get_role_controller(entity.clone())?;
        let layer = controller.inner::<RoleController>().nav_layer();
        let position = entity.transform().borrow().position();
        let Some(map) = self.nav.nav_file.maps.get(layer) else {
            return Some(2);
        };
        if !position.x.is_finite() || !position.z.is_finite() {
            return Some(2);
        }
        let [x, z] = pursuit::nav_cell(
            [position.x, position.y, position.z],
            [map.min_coord.x, map.min_coord.z],
        );
        Some(
            map.map
                .get(z as usize)
                .and_then(|row| row.get(x as usize))
                .map_or(2, |p| (p.distance_to_border >> 8) as u8),
        )
    }

    fn encounter_body(
        &self,
        entity: &ComRc<IEntity>,
        controller: &RoleController,
    ) -> Option<ContactBody> {
        let transform = entity.transform();
        let transform = transform.borrow();
        let matrix = transform.matrix();
        let position = transform.position();
        let layer = controller.nav_layer();
        let ground = self
            .nav
            .point_at(layer, &position)
            .map_or(position.y, |point| point.height);
        let (min, max) = controller.initial_collision_bounds()?;
        // 0x417040 initializes +8 to zero. 0x412230 writes the
        // navigation Y to +a4 separately. Rendered Y is ground-snapped.
        Some(ContactBody {
            position: [position.x, 0., position.z],
            forward: [-matrix[0][2], -matrix[1][2], -matrix[2][2]],
            radius: contact::collision_radius([min.x, min.y, min.z], [max.x, max.y, max.z]),
            ground,
        })
    }

    /// 0x420940 writes the SCN record number even for hidden nodes.
    /// Only the last writer is tested for activity by 0x421020. Allocate
    /// this independent byte grid only on layers visited by a pursuer.
    fn encounter_overlay(&self, layer: usize) -> &[u8] {
        let maps = &self.nav.nav_file.maps;
        let cache = self
            .encounter_sight
            .get_or_init(|| maps.iter().map(|_| OnceCell::new()).collect());
        cache[layer].get_or_init(|| {
            let map = &maps[layer];
            let dims = [map.width as usize, map.height as usize];
            let minimum = [map.min_coord.x, map.min_coord.z];
            let mut cells = vec![u8::MAX; dims[0] * dims[1]];
            let objects: BTreeMap<_, _> = self
                .scene
                .entities()
                .iter()
                .filter_map(|entity| {
                    let index = entity.name().strip_prefix("OBJECT_")?.parse::<u16>().ok()?;
                    Some((index, entity.clone()))
                })
                .collect();
            for (i, node) in self.scn_file.nodes.iter().enumerate() {
                if usize::from(node.nav_layer) != layer {
                    continue;
                }
                let kind = node.node_type as u8;
                let param = node.ladder_nav_coord1.0;
                let request = pursuit::Overlay::for_node(
                    kind,
                    node.w24,
                    param,
                    node.ladder_nav_coord2.1,
                    node.switch_state,
                );
                let mut put = |x: i32, z: i32| cells[z as usize * dims[0] + x as usize] = i as u8;
                if request.model
                    && let Some(entity) = objects.get(&node.index)
                    && let Some((min, max)) =
                        Self::mechanism_bounds(entity).or_else(|| cvd_entity::model_bounds(entity))
                {
                    let bounds = OrientedBox::from_bounds(
                        min,
                        max,
                        entity.transform().borrow().matrix(),
                        1.,
                    );
                    let (center, size, axes) = bounds.projection();
                    pursuit::Overlay::model_cells(
                        kind, param, center, size, axes, minimum, dims, &mut put,
                    );
                }
                if request.rectangle {
                    let (x, z) = node.nav_trigger_coord_min;
                    let (ex, ez) = node.nav_trigger_coord_max;
                    pursuit::Overlay::rectangle_cells([x, z], [ex, ez], dims, put);
                }
            }
            cells
        })
    }

    // 0x421c40 checks active class-4 patrols in SCN order. Their short
    // contact test skips the sight ray, including behind a shelf.
    pub(crate) fn detect_warehouse_guard(&self, layer: usize, pos: &Vec3) -> Option<u8> {
        let (x, z) = self.nav.cell_at(layer, pos)?;
        let mut grid = self.enemy_grid(layer);
        self.scn_file.roles.iter().filter(|r| r.is_warehouse_patrol()).find_map(|r| {
            let entity = self.get_role_entity(i32::from(r.index))?;
            let controller = RoleController::get_role_controller(entity.clone())?;
            let controller = controller.inner::<RoleController>();
            if !entity.visible() || !controller.is_active() || controller.nav_layer() != layer {
                return None;
            }
            let transform = entity.transform();
            let transform = transform.borrow();
            let guard = transform.position();
            let delta = Vec3::sub(pos, &guard);
            let distance = delta.norm();
            if distance < 24. {
                return Some(r.index);
            }
            let m = transform.matrix();
            let facing = -m[0][2] * delta.x - m[1][2] * delta.y - m[2][2] * delta.z;
            if distance > 435. || facing <= distance * 0.87 {
                return None;
            }
            let (u, v) = self.nav.cell_at(layer, &guard)?;
            pursuit::line_clear([u, v], [x, z], |a, b| {
                (grid.sample)(a, b).is_some_and(|(_, pass, _)| pass)
            }).then_some(r.index)
        })
    }

    fn enemy_grid(
        &self,
        layer: usize,
    ) -> pursuit::Grid<impl FnMut(i32, i32) -> Option<(u8, bool, f32)> + '_> {
        let map = &self.nav.nav_file.maps[layer];
        let minimum = [map.min_coord.x, map.min_coord.z];
        let mut overlay = None;
        let mechanisms = self.mechanisms.borrow();
        // Use the NAV low byte. The player's group/jump override in
        // Nav::get must not change monster sight. Re-read active and
        // switch flags here so a door can open between two scans.
        let mut previous = u8::MAX;
        let mut object = None;
        pursuit::Grid {
            minimum,
            passage: pursuit::Passage::Same,
            sample: move |x: i32, z: i32| {
                let point = map.map.get(z as usize)?.get(x as usize)?;
                let overlay = overlay.get_or_insert_with(|| self.encounter_overlay(layer));
                let id = overlay[z as usize * map.width as usize + x as usize];
                if previous != id {
                    previous = id;
                    object = (id != u8::MAX)
                        .then(|| &self.scn_file.nodes[usize::from(id)])
                        .and_then(|node| {
                            let mechanism = mechanisms.iter().find(|m| m.id == node.index);
                            if !mechanism.map_or(node.active != 0, |m| m.active) {
                                return None;
                            }
                            let kind = node.node_type as u8;
                            let param = node.ladder_nav_coord1.0;
                            let state = match kind {
                                28 => mechanism.map_or(node.switch_state, |m| m.state.switched),
                                // The global switch at 0xD8BC38 is not yet imported.
                                37 => 0,
                                _ => node.switch_state,
                            };
                            let pass = pursuit::Overlay::for_node(
                                kind,
                                node.w24,
                                param,
                                node.ladder_nav_coord2.1,
                                state,
                            )
                            .pass;
                            Some((kind, param, pass != 0))
                        });
                }
                let raw = point.distance_to_border as u8;
                Some((raw, pursuit::sight_cell(raw, object), point.height))
            },
        }
    }

    fn move_enemy(
        &self,
        entity: &ComRc<IEntity>,
        controller: &RoleController,
        state: &mut EncounterPursuit,
        [dx, _, dz]: [f32; 3],
        grid: &mut pursuit::Grid<impl FnMut(i32, i32) -> Option<(u8, bool, f32)>>,
    ) {
        if dx == 0. && dz == 0. {
            if !state.moving {
                controller.idle();
            }
            return;
        }
        let position = entity.transform().borrow().position();
        let from = [position.x, 0., position.z];
        let to = [position.x + dx, 0., position.z + dz];
        // 0x414350 checks the proposed destination, then the projection
        // on a forward segment. Player collision overrides do not apply.
        let Some(([nx, _, nz], height)) = grid.ground(to).map(|y| (to, y)).or_else(|| {
            let p = state.corrected_step(from, to)?;
            Some((p, grid.ground(p)?))
        }) else {
            state.blocked();
            controller.idle();
            return;
        };
        let next = Vec3::new(nx, height, nz);
        if !state.moving {
            entity.transform().borrow_mut().set_position(&next);
            controller.idle();
            return;
        }
        let [x, _, z] = state.motion.heading();
        let transform = entity.transform();
        let mut pose = transform.borrow_mut();
        let mut matrix = *pose.matrix();
        matrix[0][0] = -z;
        matrix[2][0] = x;
        matrix[0][2] = -x;
        matrix[2][2] = -z;
        pose.set_matrix(matrix).set_position(&next);
        drop(pose);
        if state.phase == Phase::Tracking {
            controller.run()
        } else {
            controller.walk()
        }
    }

    fn active_encounter_actors(&self) -> BTreeMap<u8, ComRc<IEntity>> {
        self.role_entities()
            .into_iter()
            .filter_map(|entity| {
                if !entity.visible() {
                    return None;
                }
                let index = entity.name().strip_prefix("ROLE_")?.parse::<u8>().ok()?;
                Some((index, entity))
            })
            .collect()
    }

    pub(crate) fn step_encounters(
        &self,
        leader: &ComRc<IEntity>,
        items: EncounterItems,
        crt: &mut CombatRng,
        delta: f32,
    ) -> Option<(u8, [i32; 6], Opening)> {
        if !delta.is_finite()
            || delta < 0.
            || !self
                .scn_file
                .roles
                .iter()
                .any(|r| r.encounter_palette().is_some())
        {
            return None;
        }
        let control = RoleController::get_role_controller(leader.clone())?;
        let control = control.inner::<RoleController>();
        let leader = self.encounter_body(leader, control)?;
        let actors = self.active_encounter_actors();
        let data = self.asset_mgr.stats_data();
        let mut pursuits = self.encounter_pursuits.borrow_mut();
        let mut touching = None;
        let mut result = None;
        // 0x420150 visits the active roles in record order. Detect at
        // +4/+8/+c before 0x411e00 advances that actor. Stop admitting
        // requests when the first battle has taken the scene.
        for role in &self.scn_file.roles {
            let Some((count, palette)) = role.encounter_palette() else {
                continue;
            };
            let Some(entity) = actors.get(&role.index) else {
                continue;
            };
            let Some(rc) = RoleController::get_role_controller(entity.clone()) else {
                continue;
            };
            let controller = rc.inner::<RoleController>();
            let mut layer = controller.nav_layer();
            if !controller.is_active() || layer >= self.nav.layer_count() {
                continue;
            }
            let Some(mut enemy) = self.encounter_body(entity, controller) else {
                continue;
            };
            let Some(definition) = data.combat_role(palette[0]) else {
                continue;
            };
            let profile = Profile::from_role(definition.pursuit);
            let state = pursuits
                .entry(role.index)
                .or_insert_with(|| EncounterPursuit::new(profile));
            let mut passage = pursuit::Passage::Same;
            if state.phase == Phase::Tracking && !items.fear() && control.nav_layer() != layer {
                let maps = &self.nav.nav_file.maps;
                let next = control.nav_layer();
                match maps
                    .get(next)
                    .and_then(|dest| chase_layer(&maps[layer], dest, enemy, state.passage_index))
                {
                    Some(LayerStep::Enter(target)) => {
                        controller.set_nav_layer(next);
                        entity.transform().borrow_mut().set_position(&target);
                        layer = next;
                        enemy.position = [target.x, 0., target.z];
                        enemy.ground = target.y;
                        state.moving = false;
                        state.passage_index = None;
                    }
                    Some(LayerStep::Approach(phase)) => passage = phase,
                    None => passage = pursuit::Passage::Unavailable,
                }
            }
            let frame = pursuit::Frame {
                leader: Some(leader),
                enemy,
                home: [role.position_x, role.position_z],
                same_layer: control.nav_layer() == layer,
                moving: state.moving,
                repellent: items.repellent(),
                fear: items.fear(),
                paused: false,
                gate: Default::default(),
            };
            let mut grid = self.enemy_grid(layer);
            grid.passage = passage;
            let (opening, displacement) = state.step(profile, frame, delta, crt, &mut grid);
            if let Some(opening) = opening
                && touching.is_none()
            {
                touching = Some(role.index);
                if self.encounter_contact.get() != touching {
                    if let Ok(enemies) =
                        draw_ordinary_enemies(items.formation_size(count), palette, crt)
                    {
                        result = Some((
                            role.index,
                            enemies.map(|id| id.unwrap_or(0) as i32),
                            opening,
                        ));
                    }
                }
            }
            self.move_enemy(entity, controller, state, displacement, &mut grid);
        }
        self.encounter_contact.set(touching);
        result
    }

    // 0x40c8f9 reads +12c, independently of the 6405 override. The
    // desktop renderer anchors the number above the current model bounds.
    pub(crate) fn enemy_counts(&self) -> Vec<(Vec3, u8)> {
        let actors = self.active_encounter_actors();
        self.scn_file
            .roles
            .iter()
            .filter_map(|role| {
                let (count, _) = role.encounter_palette()?;
                let entity = actors.get(&role.index)?;
                let rc = RoleController::get_role_controller(entity.clone())?;
                let controller = rc.inner::<RoleController>();
                if !controller.is_active() {
                    return None;
                }
                let mut point = entity.transform().borrow().position();
                if let Some((_, max)) = controller.collision_bounds() {
                    point.y += max.y;
                }
                Some((point, count))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "encounter_tests.rs"]
mod tests;
