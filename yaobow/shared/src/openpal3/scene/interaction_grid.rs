//! PAL3 object-grid rasterization, box occupancy and chest sight lines.
use super::{ComRc, IEntity, IEntityExt, MechanismFloor, Nav, ScnNode, Vec3};

// Adapted from OpenPAL3 99ff2c94, openpal3/scene/script_path.rs.
// 4300a0 computes slope and intercept separately. A half-cell tie such as
// M24/3 #9 at (122, 94) can change which side of a plate is occupied.
// Bounded coordinates fit exact fixed-point arithmetic with 80 fractional bits;
// each original x87 operation rounds to a 64-bit significand, not f64's 53 bits.
fn polygon_edge_hit(a: (i32, i32), b: (i32, i32), x: i32) -> i32 {
    const UNIT: i128 = 1 << 80;
    let numerator = i128::from(b.1 - a.1) * UNIT;
    let denominator = i128::from(b.0 - a.0);
    let truncated = numerator / denominator;
    let shift = (128 - truncated.unsigned_abs().leading_zeros()).saturating_sub(64);
    let step = 1_i128 << shift;
    let slope = rounded_quotient(numerator, denominator * step) * step;
    let intercept =
        extended_round(i128::from(a.1) * UNIT - extended_round(i128::from(a.0) * slope));
    let projected = extended_round(intercept + extended_round(i128::from(x) * slope));
    (extended_round(projected + UNIT / 2) / UNIT) as i32
}

fn extended_round(value: i128) -> i128 {
    let shift = (128 - value.unsigned_abs().leading_zeros()).saturating_sub(64);
    let step = 1_i128 << shift;
    rounded_quotient(value, step) * step
}

fn rounded_quotient(numerator: i128, denominator: i128) -> i128 {
    let n = numerator.abs();
    let d = denominator.abs();
    let quotient = n / d;
    let remainder = n % d;
    let rounded =
        quotient + i128::from(remainder * 2 > d || remainder * 2 == d && quotient & 1 != 0);
    if numerator.signum() == denominator.signum() {
        rounded
    } else {
        -rounded
    }
}

impl MechanismFloor {
    fn corners(&self, origin: &Vec3, block: (f32, f32)) -> [(i32, i32); 4] {
        let (sin, cos) = self.rotation.sin_cos();
        [
            (self.min.x, self.min.z),
            (self.max.x, self.min.z),
            (self.max.x, self.max.z),
            (self.min.x, self.max.z),
        ]
        .map(|(local_x, local_z)| {
            (
                ((self.position.x + cos * local_x + sin * local_z - origin.x) / block.0) as i32,
                ((self.position.z - sin * local_x + cos * local_z - origin.z) / block.1) as i32,
            )
        })
    }

    pub(super) fn contains_cell(&self, x: i32, z: i32, origin: &Vec3, block: (f32, f32)) -> bool {
        Self::span(&self.corners(origin, block), x).is_some_and(|span| span.contains(&z))
    }

    // 42fec0 expands the scan range before 42ff40 computes each span.
    // On a three-cell-wide crate the right edge is therefore sampled too.
    fn expanded_span(min: i32, max: i32) -> std::ops::Range<i32> {
        if max.saturating_sub(min) < 4 {
            let center = (min as f32 + max as f32) * 0.5;
            (center - 2.5) as i32..(center + 2.5) as i32
        } else {
            min..max
        }
    }

    fn x_span(corners: &[(i32, i32); 4]) -> std::ops::Range<i32> {
        Self::expanded_span(
            corners.iter().map(|p| p.0).min().unwrap(),
            corners.iter().map(|p| p.0).max().unwrap(),
        )
    }

    fn span(corners: &[(i32, i32); 4], x: i32) -> Option<std::ops::Range<i32>> {
        if corners
            .iter()
            .any(|&(u, v)| !(-60000..=60000).contains(&u) || !(-60000..=60000).contains(&v))
        {
            return None;
        }
        if !Self::x_span(corners).contains(&x) {
            return None;
        }
        let mut hits = [0; 4];
        let mut count = 0;
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            if a.0 == b.0 {
                if x == a.0 {
                    hits[0] = a.1;
                    hits[1] = b.1;
                    count = 2;
                    break;
                }
            } else if x > a.0.min(b.0) && x <= a.0.max(b.0) {
                let hit = polygon_edge_hit(a, b, x);
                if hit >= a.1.min(b.1) && hit <= a.1.max(b.1) {
                    hits[count] = hit;
                    count += 1;
                }
            }
        }
        if count != 2 {
            return None;
        }
        Some(Self::expanded_span(
            hits[0].min(hits[1]),
            hits[0].max(hits[1]),
        ))
    }
}

impl Nav {
    // 42ad40 -> 42a010. Type 26 uses the model as-is. Doors add 2.5
    // cells to each full dimension, other blockers add 1.5.
    pub(super) fn register_box(
        &self,
        node: &ScnNode,
        entity: &ComRc<IEntity>,
        (min, max): (Vec3, Vec3),
    ) {
        let layer = usize::from(node.nav_layer & 0xff);
        let Some(map) = self.nav_file.maps.get(layer) else {
            return;
        };
        let extra = match node.node_type {
            12 | 13 | 25 | 28 | 30 | 41 => 9.,
            23 => 15.,
            _ => 0.,
        };
        // Shipped chests/containers have |pitch| <= 5 degrees. 42a678
        // selects their top face. Project its four corners after both
        // rotations, including the height term (M05/1 #8, pitch -2).
        let transform = entity.transform();
        let transform = transform.borrow();
        let matrix = transform.matrix();
        let corners = [
            (min.x - extra, min.z - extra),
            (max.x + extra, min.z - extra),
            (max.x + extra, max.z + extra),
            (min.x - extra, max.z + extra),
        ]
        .map(|(x, z)| {
            let coord = |row: usize| {
                (f64::from(x) * f64::from(matrix[row][0])
                    + f64::from(max.y) * f64::from(matrix[row][1])
                    + f64::from(z) * f64::from(matrix[row][2])
                    + f64::from(matrix[row][3])) as f32
            };
            Self::object_cell(&Vec3::new(coord(0), 0., coord(2)), &map.min_coord)
        });
        let columns = MechanismFloor::x_span(&corners);
        let mut cells = self.box_cells.borrow_mut();
        for x in columns.start.max(0)..columns.end.min(map.width as i32) {
            if let Some(span) = MechanismFloor::span(&corners, x) {
                for z in span.start.max(0)..span.end.min(map.height as i32) {
                    cells.entry((layer, x, z)).or_default().push(node.index);
                }
            }
        }
        self.set_box_active(node.index, node.active != 0
            && (!matches!(node.node_type, 23 | 28) || node.switch_state == 0));
    }

    pub(super) fn set_box_active(&self, id: u16, active: bool) {
        if active {
            self.hidden_boxes.borrow_mut().remove(&id);
        } else {
            self.hidden_boxes.borrow_mut().insert(id);
        }
    }

    #[cfg(test)]
    pub(in crate::openpal3::scene) fn box_at(&self, layer: usize, x: i32, z: i32) -> bool {
        self.blocked_by_box(layer, x, z, None)
    }

    pub(super) fn blocked_by_box(&self, layer: usize, x: i32, z: i32, ignore: Option<u16>) -> bool {
        self.box_cells
            .borrow()
            .get(&(layer, x, z))
            .is_some_and(|ids| {
                let hidden = self.hidden_boxes.borrow();
                ids.iter()
                    .any(|&id| Some(id) != ignore && !hidden.contains(&id))
            })
    }

    // 42acb1 subtracts the grid origin and divides before truncating. A
    // rounded f32 subtraction moves points just below a boundary into it.
    pub(super) fn object_cell(p: &Vec3, origin: &Vec3) -> (i32, i32) {
        let index = |value, base| ((f64::from(value) - f64::from(base)) / 12.) as i32;
        (index(p.x, origin.x), index(p.z, origin.z))
    }

    // 421a90 visits both endpoints and takes the diagonal on a tie.
    pub(super) fn chest_line_clear(&self, layer: usize, from: Vec3, to: Vec3, chest: u16) -> bool {
        let Some(map) = self.nav_file.maps.get(layer) else {
            return true;
        };
        let (mut x, mut z) = Self::object_cell(&from, &map.min_coord);
        let (tx, tz) = Self::object_cell(&to, &map.min_coord);
        // 4211ac excludes only this object during the line test.
        let clear = |x, z| {
            self.get_except(layer, x, z, Some(chest))
                .is_some_and(|p| p.distance_to_border > 0)
        };
        if !clear(x, z) || !clear(tx, tz) {
            return false;
        }
        let (dx, dz) = ((tx - x).abs(), (tz - z).abs());
        let (sx, sz) = ((tx - x).signum(), (tz - z).signum());
        let mut error = 2 * dx.min(dz) - dx.max(dz);
        for _ in 0..dx.max(dz) {
            if error >= 0 {
                if dx >= dz {
                    z += sz;
                } else {
                    x += sx;
                }
                error -= 2 * dx.max(dz);
            }
            if dx >= dz {
                x += sx;
            } else {
                z += sz;
            }
            error += 2 * dx.min(dz);
            if !clear(x, z) {
                return false;
            }
        }
        true
    }
}

impl super::ScnScene {
    // A legacy slot can predate collision for an already visible object.
    // Follow only the footprint containing the save, on the same supported
    // floor. The first free cell ends a search branch, even if it is a door.
    pub(crate) fn restore_occupied_stand(&self, layer: usize, pos: Vec3) -> Option<Vec3> {
        use std::collections::{HashSet, VecDeque};
        let nav = &self.nav;
        if !nav.native {
            return None;
        }
        let start = nav.cell_at(layer, &pos)?;
        let id = *nav
            .box_cells
            .borrow()
            .get(&(layer, start.0, start.1))?
            .iter()
            .find(|id| !nav.hidden_boxes.borrow().contains(id))?;
        // Type 13 uses its own controller. Its animated rock travels
        // independently of the base occupying the grid. Crates can move.
        let node = self.scn_file.nodes.iter().find(|n| {
            n.index == id
                && usize::from(n.nav_layer & 0xff) == layer
                && matches!(n.node_type, 11 | 12 | 13 | 23 | 25 | 28 | 30)
        })?;
        let center = if node.node_type == 11 {
            self.get_root_object(id.into())?
                .transform()
                .borrow()
                .position()
        } else {
            node.position
        };
        // The ordinary boxes in the Jiulong hut share edge cells. A save
        // may be inside several at once. Only plain pushable props may be
        // treated as one footprint, never locks, scripted or linked boxes.
        let plain =
            |n: &ScnNode| n.node_type == 11 && n.ladder_nav_coord1.0 == 0 && n.sce_proc_id == 0;
        let pile = plain(node);
        let support = |x, z| {
            if !pile {
                return nav.get_except(layer, x, z, Some(id));
            }
            if nav
                .box_cells
                .borrow()
                .get(&(layer, x, z))
                .is_some_and(|ids| {
                    ids.iter().any(|&other| {
                        !nav.hidden_boxes.borrow().contains(&other)
                            && !self
                                .scn_file
                                .nodes
                                .iter()
                                .any(|n| n.index == other && plain(n))
                    })
                })
            {
                return None;
            }
            nav.support(layer, x, z, None)
        };
        let ground = support(start.0, start.1)?;
        if ground.distance_to_border == 0
            || !ground.height.is_finite()
            || !pos.y.is_finite()
            || (ground.height - pos.y).abs() > 45.
        {
            return None;
        }
        let gates = self.walk_gates(layer);
        let torso = Vec3::new(0., 24., 0.);
        let origin = self.nav_min_coord(layer);
        let safe = |p: &Vec3| {
            self.test_nav_trigger(layer, p).is_none()
                && !self.test_nav_layer_trigger(layer, p)
                && self.pressure_plate_at(layer, p).is_none()
        };
        let mut seen = HashSet::from([start]);
        let mut todo = VecDeque::from([(start, pos)]);
        const STEPS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
        while let Some(((x, z), from)) = todo.pop_front() {
            for (dx, dz) in STEPS {
                let (u, v) = (x + dx, z + dz);
                if seen.contains(&(u, v)) || nav.in_jump_area(layer, (u, v), 0) {
                    continue;
                }
                let Some(tile) = support(u, v) else { continue };
                if tile.distance_to_border == 0
                    || !tile.height.is_finite()
                    || (tile.height - from.y).abs() > 45.
                    || (tile.height - pos.y).abs() > 45.
                {
                    continue;
                }
                let to = Vec3::new(
                    origin.x + u as f32 * 12. + 6.,
                    tile.height,
                    origin.z + v as f32 * 12. + 6.,
                );
                if !safe(&to)
                    || gates
                        .iter()
                        .any(|g| g.blocks_walk(&Vec3::add(&from, &torso), &Vec3::add(&to, &torso)))
                {
                    continue;
                }
                seen.insert((u, v));
                if nav.blocked_by_box(layer, u, v, None) {
                    todo.push_back(((u, v), to));
                    continue;
                }
                // Keep the saved side of a closed obstacle. Never select an
                // isolated cell just because it happens to be nearest.
                if (pile
                    || (pos.x - center.x) * (to.x - center.x)
                        + (pos.z - center.z) * (to.z - center.z)
                        >= 0.)
                    && STEPS.iter().any(|&(dx, dz)| {
                        self.walk_cell_center(layer, (u + dx, v + dz))
                            .is_some_and(|next| {
                                safe(&next)
                                    && nav.cell_at(layer, &self.walk_player(layer, to, next))
                                        == Some((u + dx, v + dz))
                            })
                    })
                {
                    return Some(to);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and the updated field collision models"]
    fn shipped_legacy_object_occupancy_keeps_an_exit_on_the_same_floor() {
        use super::super::{PersistentState, ScnScene};
        use crate::openpal3::comdef::IScnSceneComponent;
        use std::collections::{BTreeMap, BTreeSet};
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let rooms = "M01/2 M02/1 M02/2 M02/3 M03/1 M06/2 M06/3 M08/2 M08/3 M08/4
            M09/1 M09/2 M09/3 M10/1 M11/1 M11/2 M15/2 M16/1 M16/2 M16/3 M16/4 M16/5
            M17/3 M17/4 M17/8 M18/1 M18/2 M20/1 M20/2 M20/3 M20/4 M21/1 M21/2 M21/3
            M21/4 M21/5 M21/6 M21/7 M21/9 M23/3 M24/1 M24/2 M24/3 M24/5 M24/6 Q06/q06";
        let mut recovered = BTreeMap::new();
        let mut save_cells = 0;
        let mut blocked = vec![];
        for room in rooms.split_whitespace() {
            let (name, block) = room.split_once('/').unwrap();
            let root = assets.load_scn_deferred(name, block);
            let comp = root
                .get_component(IScnSceneComponent::uuid())
                .unwrap()
                .query_interface::<IScnSceneComponent>()
                .unwrap();
            let scene = comp.inner::<ScnScene>();
            scene.load_objects_for_test();
            scene.restore_mechanisms(&PersistentState::new("old".into()));
            let mut sampled = BTreeSet::new();
            let nav = scene.nav();
            for (&(layer, x, z), ids) in nav.box_cells.borrow().iter() {
                if !nav.box_at(layer, x, z) {
                    continue;
                }
                let Some(node) = scene.scn_file.nodes.iter().find(|n| {
                    ids.contains(&n.index)
                        && !nav.hidden_boxes.borrow().contains(&n.index)
                        && matches!(n.node_type, 11 | 12 | 13 | 23 | 28 | 30)
                }) else {
                    continue;
                };
                let Some(tile) = nav
                    .support(layer, x, z, None)
                    .filter(|p| p.distance_to_border > 0)
                else {
                    continue;
                };
                let origin = scene.nav_min_coord(layer);
                let pos = Vec3::new(
                    origin.x + x as f32 * 12. + 6.,
                    tile.height,
                    origin.z + z as f32 * 12. + 6.,
                );
                if scene.test_nav_trigger(layer, &pos).is_some()
                    || scene.test_nav_layer_trigger(layer, &pos)
                    || scene.pressure_plate_at(layer, &pos).is_some()
                {
                    continue;
                }
                // Check every normally saveable cell in the new footprints.
                // Also sample each dungeon model outside the save radius.
                let legal = scene.allows_saving(layer, pos);
                if !legal && sampled.contains(&node.index) {
                    continue;
                }
                if legal {
                    save_cells += 1
                }
                let Some(to) = scene.restore_occupied_stand(layer, pos) else {
                    if legal {
                        blocked.push((room, node.index, layer, x, z));
                    }
                    continue;
                };
                sampled.insert(node.index);
                *recovered.entry(node.node_type).or_insert(0) += 1;
                assert!(nav.box_at(layer, x, z));
                assert!(scene.test_nav_trigger(layer, &to).is_none());
                assert!(!scene.test_nav_layer_trigger(layer, &to));
                assert!(scene.pressure_plate_at(layer, &to).is_none());
                assert!(scene.restore_occupied_stand(layer, to).is_none());
                assert!(
                    scene
                        .restore_occupied_stand(layer, Vec3::new(pos.x, pos.y + 46., pos.z))
                        .is_none()
                );
                let (u, v) = nav.cell_at(layer, &to).unwrap();
                assert!(
                    [(-1, 0), (1, 0), (0, -1), (0, 1)]
                        .into_iter()
                        .any(|(dx, dz)| {
                            let next = (u + dx, v + dz);
                            scene.walk_cell_center(layer, next).is_some_and(|p| {
                                nav.cell_at(layer, &scene.walk_player(layer, to, p)) == Some(next)
                            })
                        }),
                    "{room} {x} {z}"
                );
            }
            root.unload();
        }
        eprintln!("legacy footprint checks {recovered:?}, saveable overlaps {save_cells}");
        assert!(blocked.is_empty(), "{blocked:?}");
        assert_eq!(save_cells, 327);
        assert_eq!(
            recovered,
            BTreeMap::from([(11, 381), (12, 166), (13, 14), (23, 10), (28, 5), (30, 17)])
        );
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and scene collision models"]
    fn shipped_dungeon_props_follow_the_switch_across_scene_restoration() {
        use super::super::{PersistentState, ScnScene};
        use crate::openpal3::comdef::IScnSceneComponent;
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let rooms = "M01/2 M08/2 M08/3 M09/3 M10/4 M10/5 M15/c M15/2 M15/b M15/c1
            M15/a M15/a1 M15/d1 M15/b1 M16/2 M17/3 M17/10 M22/2 M22/4 M22/3 M24/1";
        let mut models = 0;
        let mut starts_active = 0;
        let mut off_grid = vec![];
        let mut legal = 0;
        for room in rooms.split_whitespace() {
            let (name, block) = room.split_once('/').unwrap();
            let root = assets.load_scn_deferred(name, block);
            let comp = root.get_component(IScnSceneComponent::uuid()).unwrap()
                .query_interface::<IScnSceneComponent>().unwrap();
            let scene = comp.inner::<ScnScene>();
            scene.load_objects_for_test();
            let mut saved = PersistentState::new("obstacles".into());
            scene.restore_mechanisms(&saved);
            let nav = scene.nav();
            let mut inactive = vec![];
            for n in scene.scn_file.nodes.iter().filter(|n| scene.dungeon_obstacle(n)) {
                let id = n.index;
                let active = n.active != 0;
                let entity = scene.get_root_object(id.into()).unwrap();
                let check = |on| {
                    assert_eq!(entity.visible(), on, "{room}/{id} visibility");
                    assert_eq!(!nav.hidden_boxes.borrow().contains(&id), on, "{room}/{id} collision");
                };
                models += 1;
                starts_active += usize::from(active);
                check(active);
                let footprint: Vec<_> = nav.box_cells.borrow().iter()
                    .filter_map(|(&at, ids)| ids.contains(&id).then_some(at)).collect();
                if footprint.is_empty() {
                    off_grid.push((room, id));
                }
                scene.set_mechanism_active(id, true);
                check(true);
                for (layer, x, z) in footprint {
                    assert!(nav.box_at(layer, x, z));
                    let Some(tile) = nav.get_except(layer, x, z, Some(id))
                        .filter(|v| v.distance_to_border > 0) else { continue };
                    let p = scene.nav_min_coord(layer);
                    let pos = Vec3::new(p.x + x as f32 * 12. + 6., tile.height, p.z + z as f32 * 12. + 6.);
                    if scene.allows_saving(layer, pos) && scene.test_nav_trigger(layer, &pos).is_none()
                        && !scene.test_nav_layer_trigger(layer, &pos) && scene.pressure_plate_at(layer, &pos).is_none() {
                        let to = scene.restore_occupied_stand(layer, pos)
                            .unwrap_or_else(|| panic!("stuck {room}/{id} {x},{z}"));
                        assert!(scene.restore_occupied_stand(layer, to).is_none());
                        legal += 1;
                    }
                }
                scene.set_mechanism_active(id, false);
                check(false);
                scene.set_mechanism_active(id, !active);
                inactive.push((id, active));
            }
            scene.snapshot_mechanisms(&mut saved);
            for &(id, active) in &inactive {
                scene.set_mechanism_active(id, active);
            }
            scene.restore_mechanisms(&saved);
            for (id, active) in inactive {
                assert_eq!(scene.get_root_object(id.into()).unwrap().visible(), !active);
                assert_eq!(nav.hidden_boxes.borrow().contains(&id), active);
            }
            root.unload();
        }
        eprintln!("physical props {models}, active {starts_active}, old saves {legal}");
        assert_eq!((models, starts_active, legal), (66, 54, 0));
        // These projected bounds lie beyond layer 0. Do not create
        // obstructions on the other grid just because it shares X/Z.
        assert_eq!(off_grid, [("M15/a", 11), ("M15/a", 13), ("M15/a", 14)]);
    }

    #[test]
    fn rotated_plate_half_cell_uses_native_intercept_rounding() {
        // M24/3 #9: 4300a0 on the long edge through (127,91) and
        // (117,98). Dividing only once would include (122,94).
        let corners = [(113, 92), (123, 85), (127, 91), (117, 98)];
        assert_eq!(MechanismFloor::span(&corners, 122), Some(86..94));
        assert_eq!(
            (113..=127)
                .filter_map(|x| MechanismFloor::span(&corners, x))
                .map(|r| r.len())
                .sum::<usize>(),
            92
        );
    }

    #[test]
    fn narrow_box_scans_its_right_edge_without_filling_empty_columns() {
        let narrow = [(10, 20), (13, 20), (13, 25), (10, 25)];
        assert_eq!(MechanismFloor::span(&narrow, 9), None);
        assert_eq!(MechanismFloor::span(&narrow, 13), Some(20..25));
        assert_eq!(MechanismFloor::span(&narrow, 14), None);
        let wide = [(10, 20), (14, 20), (14, 25), (10, 25)];
        assert_eq!(MechanismFloor::span(&wide, 14), None);
        let invalid = [(i32::MAX, 0), (i32::MIN, 0), (10, 20), (10, 25)];
        assert_eq!(MechanismFloor::span(&invalid, 10), None);
    }
}
