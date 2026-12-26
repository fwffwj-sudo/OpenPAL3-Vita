//! Type 39 connects the two levels of the Well of Gods and Demons.
//! It is a walk-on region with no model or script of its own.
use super::*;

#[derive(Default)]
pub(super) struct WellLifts {
    pub(super) present: Cell<bool>,
    trip: RefCell<Option<Trip>>,
}

struct Trip {
    role: ComRc<IEntity>,
    original: Vec3,
    source: usize,
    center: Vec3,
    target: usize,
    shaft_end: Vec3,
    landing: Vec3,
    phase: Phase,
}

enum Phase {
    Approach,
    Travel(f32),
    Leave,
}

impl WellLifts {
    pub(super) fn active(&self) -> bool {
        self.trip.borrow().is_some()
    }

    pub(super) fn reset(&self) {
        if let Some(trip) = self.trip.borrow_mut().take() {
            trip.restore();
        }
    }
}

impl Trip {
    fn restore(&self) {
        self.role
            .transform()
            .borrow_mut()
            .set_position(&self.original);
        ScnScene::carry_role(&self.role, self.original.y, self.source as u16);
        ScnScene::idle_mechanism_role(self.role.clone());
    }

    fn advance(&mut self, scene: &ScnScene, dt: f32) -> bool {
        match self.phase {
            Phase::Approach => {
                match scene.advance_object_approach(
                    &self.role,
                    self.source,
                    self.original,
                    self.center,
                    dt,
                ) {
                    PickupWalk::Moving => return false,
                    PickupWalk::Blocked => {
                        self.restore();
                        return true;
                    }
                    PickupWalk::Arrived => {}
                }
                Self::place(&self.role, self.center);
                self.phase = Phase::Travel(0.);
            }
            Phase::Travel(ref mut elapsed) => {
                *elapsed += dt;
                let t = (*elapsed / 8.).min(1.);
                let weight = (1. - (std::f32::consts::PI * t).cos()) * 0.5;
                let at = Vec3::lerp(&self.center, &self.shaft_end, weight);
                self.role.transform().borrow_mut().set_position(&at);
                if t >= 1. {
                    ScnScene::carry_role(&self.role, self.shaft_end.y, self.target as u16);
                    self.phase = Phase::Leave;
                }
            }
            Phase::Leave => {
                // The upper shaft projects into a dead cell below. Follow
                // the scripted egress to the walkable ramp, not an attempt
                // to pathfind from the middle of the shaft.
                let current = self.role.transform().borrow().position();
                let next_z = (current.z + 100. * dt).min(self.landing.z);
                let mut pos = Vec3::new(self.landing.x, current.y, next_z);
                if let Some((x, z)) = scene.nav.cell_at(self.target, &pos)
                    && let Some(cell) = scene.nav.get(self.target, x, z)
                {
                    pos.y = cell.height;
                }
                if next_z == self.landing.z {
                    Self::place(&self.role, self.landing);
                    return true;
                }
                self.role
                    .transform()
                    .borrow_mut()
                    .look_at(&Vec3::new(pos.x, pos.y, self.landing.z))
                    .set_position(&pos);
                if let Some(controller) = RoleController::get_role_controller(self.role.clone()) {
                    controller.inner::<RoleController>().walk();
                }
            }
        }
        false
    }

    fn place(role: &ComRc<IEntity>, at: Vec3) {
        role.transform().borrow_mut().set_position(&at);
        ScnScene::idle_mechanism_role(role.clone());
    }
}

impl ScnScene {
    // 42685b..4269c6: approach the lower integer midpoint of the
    // rectangle, move vertically for eight seconds, switch to +4c's
    // layer, then step 80 world units along +Z out of the return region.
    pub(crate) fn enter_well_lift(&self, layer: usize, pos: Vec3) -> bool {
        if !self.well_lifts.present.get()
            || self.mechanism_script_running.get()
            || self.mechanism_input_locked()
        {
            return false;
        }
        let Some(cell) = self.nav.cell_at(layer, &pos) else {
            return false;
        };
        let gates = self.nav_triggers.borrow();
        let Some(gate) = gates.iter().find(|t| {
            t.active
                && t.node_type == ScnNodeTypes::WELL_LIFT
                && usize::from(t.layer) == layer
                && Self::test_coord_in_bound(cell, (t.nav_coord_min, t.nav_coord_max))
        }) else {
            return false;
        };
        let Some(node) = self.scn_file.nodes.iter().find(|n| n.index == gate.id) else {
            return false;
        };
        if node.remaining_triggers == 0 || self.walk_cell_center(layer, cell).is_none() {
            return false;
        }
        let Ok(target) = usize::try_from(node.ladder_nav_coord1.0) else {
            return false;
        };
        if target == layer {
            return false;
        }
        let (x, z) = gate.nav_coord_min;
        let (u, v) = gate.nav_coord_max;
        let Some(center) = self.walk_cell_center(layer, ((x + u) / 2, (z + v) / 2)) else {
            return false;
        };
        let Some((a, b)) = self.nav.cell_at(target, &center) else {
            return false;
        };
        let Some(cell) = self.nav.get(target, a, b) else {
            return false;
        };
        let shaft_end = Vec3::new(center.x, cell.height, center.z);
        let mut landing = Vec3::new(center.x, cell.height, center.z + 80.);
        let Some((a, b)) = self.nav.cell_at(target, &landing) else {
            return false;
        };
        let Some(stand) = self.walk_cell_center(target, (a, b)) else {
            return false;
        };
        landing.y = stand.y;
        let Some((role, source)) = self.mechanism_player.borrow().clone() else {
            return false;
        };
        if source != layer {
            return false;
        }
        *self.well_lifts.trip.borrow_mut() = Some(Trip {
            role,
            original: pos,
            source,
            center,
            target,
            shaft_end,
            landing,
            phase: Phase::Approach,
        });
        true
    }

    pub(super) fn advance_well_lift(&self, dt: f32) {
        let mut slot = self.well_lifts.trip.borrow_mut();
        let Some(trip) = slot.as_mut() else {
            return;
        };
        if self.controlled_mechanism_role(&trip.role.name()).is_none() {
            trip.restore();
            *slot = None;
        } else if trip.advance(self, dt.max(0.)) {
            *slot = None;
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and M15/2"]
fn shipped_well_regions_release_control_after_arrival_or_interruption() {
    use crate::openpal3::comdef::IScnSceneComponent;
    use radiance::scene::CoreEntity;
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let root = assets.load_scn_deferred("M15", "2");
    let comp = root
        .get_component(IScnSceneComponent::uuid())
        .unwrap()
        .query_interface::<IScnSceneComponent>()
        .unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    let role = CoreEntity::create("ROLE_0".into(), true);
    root.add_entity(role.clone());
    let pose = || role.transform().borrow().position();
    let mut saved = PersistentState::new("well".into());
    // Each side has a separate up and down region. Enter from every
    // walkable cell, including the long diagonal approach at an edge.
    for (id, source, exit, expected) in [
        (12, 1, (52, 103), 5),
        (13, 1, (193, 103), 10),
        (8, 0, (45, 100), 4),
        (9, 0, (186, 100), 8),
    ] {
        let node = scene.scn_file.nodes.iter().find(|n| n.index == id).unwrap();
        let (x1, z1) = node.nav_trigger_coord_min;
        let (x2, z2) = node.nav_trigger_coord_max;
        let target = 1 - source;
        scene.set_mechanism_player(Some((role.clone(), source)));
        if source == 1 {
            // The opposite shutter can still be closed when arriving
            // upstairs. A descent must never strand us inside it.
            let start = scene
                .walk_cell_center(source, ((x1 + x2) / 2, (z1 + z2) / 2))
                .unwrap();
            role.transform().borrow_mut().set_position(&start);
            assert!(scene.walk_cell_center(target, exit).is_none());
            assert!(!scene.enter_well_lift(source, start));
            assert!(!scene.mechanism_input_locked());
            assert_eq!(Vec3::sub(&pose(), &start).norm2(), 0.);
            scene.trigger_mechanism(if id == 12 { 6 } else { 10 });
            scene.update_mechanisms(30.);
        }
        let stand = scene.walk_cell_center(target, exit).unwrap();
        let mut entries = 0;
        for z in z1..=z2 {
            for x in x1..=x2 {
                let Some(start) = scene.walk_cell_center(source, (x, z)) else {
                    continue;
                };
                role.transform().borrow_mut().set_position(&start);
                if entries == 0 {
                    scene.set_mechanism_active(id, false);
                    scene.snapshot_mechanisms(&mut saved);
                    scene.set_mechanism_active(id, true);
                    scene.restore_mechanisms(&saved);
                    assert!(!scene.enter_well_lift(source, start));
                    scene.set_mechanism_active(id, true);
                    scene.snapshot_mechanisms(&mut saved);
                    for lost_player in [false, true] {
                        assert!(scene.enter_well_lift(source, start));
                        for _ in 0..120 {
                            scene.update_mechanisms(1. / 30.);
                        }
                        assert!((pose().y - start.y).abs() > 100.);
                        if lost_player {
                            scene.set_mechanism_player(None);
                            scene.update_mechanisms(1. / 60.);
                            scene.set_mechanism_player(Some((role.clone(), source)));
                        } else {
                            scene.restore_mechanisms(&saved);
                        }
                        assert_eq!(Vec3::sub(&pose(), &start).norm2(), 0.);
                        assert!(!scene.mechanism_input_locked() && !scene.carrying_player());
                    }
                }
                let hz = if entries % 2 == 0 { 30 } else { 60 };
                let dt = 1. / hz as f32;
                assert!(scene.enter_well_lift(source, start));
                assert!(!scene.enter_well_lift(source, start));
                for frame in 1..=hz * 10 {
                    assert!(scene.carrying_player());
                    assert!(!scene.allows_saving(source, start));
                    assert!(scene.update_mechanisms(dt).is_empty());
                    if !scene.mechanism_input_locked() {
                        assert!(frame as f32 * dt >= 8.79, "early release {id} {x},{z}");
                        break;
                    }
                }
                assert!(!scene.mechanism_input_locked() && !scene.carrying_player());
                let end = pose();
                assert_eq!(scene.nav.cell_at(target, &end), Some(exit));
                assert_eq!(end.y, stand.y);
                scene.set_mechanism_player(Some((role.clone(), target)));
                assert!(!scene.enter_well_lift(target, end));
                let next = scene
                    .walk_cell_center(target, (exit.0, exit.1 + 1))
                    .unwrap();
                assert_eq!(
                    scene
                        .nav
                        .cell_at(target, &scene.walk_player(target, end, next)),
                    Some((exit.0, exit.1 + 1))
                );
                scene.set_mechanism_player(Some((role.clone(), source)));
                entries += 1;
            }
        }
        assert_eq!(entries, expected, "approaches to lift {id}");
        eprintln!("M15/2 lift {id}: {entries} approaches");
    }
}
