//! Type 32 in the north-west forest. A pair connects two separate
//! patches of terrain. The trigger rectangle provides no ground itself.
use super::*;
use radiance::math::Mat44;

#[derive(Default)]
pub(super) struct Flytraps {
    pub(super) present: Cell<bool>,
    ride: RefCell<Option<Ride>>,
}

struct Ride {
    role: ComRc<IEntity>,
    source: ComRc<IEntity>,
    initial: Mat44,
    visible: bool,
    from: Vec3,
    mouth: Vec3,
    exit: Vec3,
    to: Vec3,
    duration: f32,
    elapsed: f32,
}

impl Flytraps {
    pub(super) fn active(&self) -> bool {
        self.ride.borrow().is_some()
    }

    pub(super) fn reset(&self) {
        if let Some(ride) = self.ride.borrow_mut().take() {
            ride.finish(ride.from);
        }
    }
}

impl Ride {
    fn finish(&self, pos: Vec3) {
        self.role.transform().borrow_mut().set_matrix(self.initial).set_position(&pos);
        self.role.set_visible(self.visible);
        cvd_entity::set_animation_time(&self.source, 0.);
        ScnScene::idle_mechanism_role(self.role.clone());
    }

    // 0x414e50, 0x4150c0. Rebuild each pose from the initial matrix so
    // neither scale nor tilt accumulates, even on a frame spanning a phase.
    fn move_player(&self, from: Vec3, to: Vec3, progress: f32, entering: bool) {
        let t = (1. - (std::f32::consts::PI * progress.clamp(0., 1.)).cos()) * 0.5;
        let amount = if entering { t } else { 1. - t };
        let scale = 1. - 0.3 * amount;
        let axis = Vec3::new(to.z - from.z, 0., from.x - to.x);
        let angle = (90. * amount).trunc().to_radians();
        self.role.transform().borrow_mut()
            .set_matrix(self.initial)
            .rotate_axis_angle(&axis, angle)
            .scale_local(&Vec3::new(scale, scale, scale))
            .set_position(&Vec3::lerp(&from, &to, t));
    }

    fn advance(&mut self, dt: f32) -> bool {
        self.elapsed += dt.max(0.);
        let anim = self.elapsed - 0.5;
        let leaving = anim - self.duration;
        if anim < 0. {
            self.move_player(self.from, self.mouth, self.elapsed * 2., true);
        } else if leaving < 0. {
            self.role.set_visible(false);
            self.role.transform().borrow_mut().set_position(&self.mouth);
            cvd_entity::set_animation_time(&self.source, anim * 2.);
        } else if leaving < 0.5 {
            cvd_entity::set_animation_time(&self.source, 0.);
            self.role.set_visible(self.visible);
            self.move_player(self.exit, self.to, leaving * 2., false);
        } else {
            self.finish(self.to);
            return true;
        }
        false
    }
}

impl ScnScene {
    pub(super) fn enter_flytrap(&self, layer: usize, position: Vec3) -> bool {
        if self.mechanism_input_locked() || self.mechanism_script_running.get() {
            return false;
        }
        let Some(cell) = self.nav.cell_at(layer, &position) else { return false };
        let Some(id) = self.nav_triggers.borrow().iter().find(|t| {
            t.node_type == ScnNodeTypes::FLYTRAP && t.active && usize::from(t.layer) == layer
                && Self::test_coord_in_bound(cell, (t.nav_coord_min, t.nav_coord_max))
        }).map(|t| t.id) else { return false };
        if self.walk_cell_center(layer, cell).is_none() {
            return false;
        }
        // 0x424c20 / 0x42b1f0. +54 names the second flower. +4c/+50
        // name the landing cell by its mouth, not the flower's origin.
        let find = |index| self.scn_file.nodes.iter().find(|n| {
            n.node_type == ScnNodeTypes::FLYTRAP && n.index == index
                && usize::from(n.nav_layer) == layer
        });
        let Some(node) = find(id) else { return false };
        let Ok(pair) = u16::try_from(node.ladder_nav_coord2.0) else { return false };
        if node.remaining_triggers == 0 || node.switch_state != 0
            || node.w24 & 0x101 != 0x101 || id == pair
            || !find(pair).is_some_and(|other| other.ladder_nav_coord2.0 == i32::from(id))
        {
            return false;
        }
        let object = |id: u16| self.get_root_object(i32::from(id)).filter(|e| e.visible());
        let (Some(source), Some(dest)) = (object(id), object(pair)) else { return false };
        let Some(to) = self.walk_cell_center(layer, node.ladder_nav_coord1) else { return false };
        let Some((role, player_layer)) = self.mechanism_player.borrow().clone() else { return false };
        if layer != player_layer { return false; }

        let duration = cvd_entity::animation_duration(&source) * 0.5;
        if !duration.is_finite() { return false; }
        Self::idle_mechanism_role(role.clone());
        let initial = *role.transform().borrow().matrix();
        let mouth = source.transform().borrow().position();
        let exit = dest.transform().borrow().position();
        *self.flytraps.ride.borrow_mut() = Some(Ride {
            initial, visible: role.visible(), role, source, from: position, mouth, exit, to,
            duration, elapsed: 0.,
        });
        self.mechanism_sounds.borrow_mut().push("wg008".into());
        true
    }

    pub(super) fn advance_flytrap(&self, dt: f32) {
        let mut slot = self.flytraps.ride.borrow_mut();
        let Some(ride) = slot.as_mut() else { return };
        if self.controlled_mechanism_role(&ride.role.name()).is_none() {
            ride.finish(ride.from);
            *slot = None;
        } else if ride.advance(dt) {
            *slot = None;
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the M10/1 paired flower models"]
fn shipped_flytraps_carry_both_ways_and_release_the_player() {
    use crate::openpal3::comdef::IScnSceneComponent;
    use radiance::scene::CoreEntity;
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let root = assets.load_scn_deferred("M10", "1");
    let comp = root.get_component(IScnSceneComponent::uuid()).unwrap()
        .query_interface::<IScnSceneComponent>().unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    let player = CoreEntity::create("ROLE_0".into(), true);
    root.add_entity(player.clone());
    scene.set_mechanism_player(Some((player.clone(), 0)));
    let mut count = 0;
    for node in scene.scn_file.nodes.iter().filter(|n| n.node_type == ScnNodeTypes::FLYTRAP) {
        let (x0, z0) = node.nav_trigger_coord_min;
        let (x1, z1) = node.nav_trigger_coord_max;
        let start = (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z)))
            .find_map(|cell| scene.walk_cell_center(0, cell)).unwrap();
        let target = scene.walk_cell_center(0, node.ladder_nav_coord1).unwrap();
        let partner_id = node.ladder_nav_coord2.0 as u16;
        scene.set_mechanism_active(partner_id, false);
        assert!(!scene.enter_flower(0, start, 0., false));
        scene.set_mechanism_active(partner_id, true);
        let source = scene.get_root_object(node.index.into()).unwrap();
        assert!((cvd_entity::animation_duration(&source) - 5. / 3.).abs() < 0.001);
        for hz in [30, 60] {
            player.transform().borrow_mut().set_position(&start);
            let before = *player.transform().borrow().matrix();
            let dt = 1. / hz as f32;
            assert!(scene.enter_flower(0, start, dt, false), "flower {}", node.index);
            assert!(scene.carrying_player() && scene.mechanism_input_locked());
            assert!(!scene.enter_flower(0, start, dt, false));
            assert_eq!(scene.take_mechanism_sounds(), ["wg008"]);
            let mut hidden = false;
            for frame in 1..=2 * hz {
                assert!(scene.update_mechanisms(dt).is_empty());
                hidden |= !player.visible();
                if !scene.mechanism_input_locked() {
                    assert!((frame as f32 * dt - 11. / 6.).abs() <= dt + 0.0001);
                    break;
                }
            }
            assert!(!scene.mechanism_input_locked() && !scene.carrying_player());
            assert!(hidden && player.visible());
            assert_eq!(Vec3::sub(&player.transform().borrow().position(), &target).norm(), 0.);
            for i in 0..3 {
                for j in 0..3 {
                    assert_eq!(player.transform().borrow().matrix()[i][j], before[i][j]);
                }
            }
            assert!(!scene.enter_flower(0, target, dt, false));
            let (x, z) = node.ladder_nav_coord1;
            assert!([(x-1, z), (x+1, z), (x, z-1), (x, z+1)].into_iter()
                .filter_map(|cell| scene.walk_cell_center(0, cell))
                .any(|to| Vec3::sub(&scene.walk_player(0, target, to), &to).norm() < 0.01));
        }
        count += 1;
    }
    assert_eq!(count, 30);
}
