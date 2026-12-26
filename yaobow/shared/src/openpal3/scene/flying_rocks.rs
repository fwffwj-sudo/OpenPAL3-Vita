//! Type 13 on the second ancient road. The base has a fixed footprint,
//! while the sliding model can knock the party onto another NAV layer.
use super::*;
use radiance::math::{aabb_visible, transform_aabb};

#[derive(Default)]
pub(super) struct FlyingRocks {
    rocks: RefCell<Vec<Rock>>,
    flight: RefCell<Option<Flight>>,
}

struct Rock {
    entity: ComRc<IEntity>,
    #[cfg(test)]
    id: u16,
    min: Vec3,
    max: Vec3,
    base: Vec3,
    direction: Vec3,
    phase: f32,
    layer: usize,
    destination: (usize, (i32, i32)),
}

struct Flight {
    player: ComRc<IEntity>,
    from: Vec3,
    velocity: Vec3,
    elapsed: f32,
    layer: usize,
    landing: Vec3,
}

impl Flight {
    fn advance(&mut self, dt: f32, scene: &ScnScene) -> bool {
        self.elapsed += dt;
        let controller = RoleController::get_role_controller(self.player.clone());
        // 412400 -> 536fc0 reads the previous rendered frame's actor
        // visibility. Use the same world AABB even on a headless run.
        let visible = controller
            .as_ref()
            .and_then(|c| c.inner::<RoleController>().collision_bounds())
            .is_none_or(|(min, max)| {
                let (min, max) = transform_aabb(
                    [min.x, min.y, min.z],
                    [max.x, max.y, max.z],
                    self.player.transform().borrow().matrix(),
                );
                aabb_visible(min, max, &scene.scene.camera().frustum())
            });
        // 426eb0 uses a straight velocity, with a two-second upper bound.
        // Never leave the player above the ravine if a clip is unavailable.
        let done = !visible || self.elapsed >= 2.;
        let pos = if done {
            if let Some(c) = controller {
                c.inner::<RoleController>().set_nav_layer(self.layer);
            }
            ScnScene::idle_mechanism_role(self.player.clone());
            self.landing
        } else {
            Vec3::add(&self.from, &Vec3::scalar_mul(self.elapsed, &self.velocity))
        };
        self.player.transform().borrow_mut().set_position(&pos);
        done
    }

    fn cancel(&self) {
        self.player
            .transform()
            .borrow_mut()
            .set_position(&self.from);
        ScnScene::idle_mechanism_role(self.player.clone());
    }
}

impl FlyingRocks {
    pub(super) fn register(
        &self,
        node: &ScnNode,
        entity: &ComRc<IEntity>,
        (min, max): (Vec3, Vec3),
    ) {
        let Ok(layer) = usize::try_from(node.ladder_nav_coord2.0) else {
            return;
        };
        let (dx, dz) = node.rotation.to_radians().sin_cos();
        self.rocks.borrow_mut().push(Rock {
            entity: entity.clone(),
            #[cfg(test)]
            id: node.index,
            min,
            max,
            base: node.position,
            direction: Vec3::new(dx, 0., dz),
            // 423a70 initializes each rock independently.
            phase: f32::from((rand::random::<u16>() & 0x7fff) % 300) * 0.01,
            layer: usize::from(node.nav_layer),
            destination: (layer, node.ladder_nav_coord1),
        });
    }

    pub(super) fn active(&self) -> bool {
        self.flight.borrow().is_some()
    }

    pub(super) fn reset(&self) {
        if let Some(flight) = self.flight.borrow_mut().take() {
            flight.cancel();
        }
    }
}

impl ScnScene {
    pub(crate) fn rock_flight_active(&self) -> bool {
        self.flying_rocks.active()
    }

    pub(super) fn advance_rocks(&self, dt: f32) {
        let dt = dt.max(0.);
        for rock in self.flying_rocks.rocks.borrow_mut().iter_mut() {
            if !rock.entity.visible() {
                continue;
            }
            rock.phase = (rock.phase + dt * 1.4) % std::f32::consts::TAU;
            let offset = 30. - (rock.phase.sin() * 200.).clamp(-60., 60.);
            let pos = Vec3::add(&rock.base, &Vec3::scalar_mul(offset, &rock.direction));
            rock.entity.transform().borrow_mut().set_position(&pos);
        }
        let mut slot = self.flying_rocks.flight.borrow_mut();
        let Some(flight) = slot.as_mut() else { return };
        if self
            .controlled_mechanism_role(&flight.player.name())
            .is_none()
        {
            flight.cancel();
            *slot = None;
        } else if flight.advance(dt, self) {
            *slot = None;
        }
    }

    pub(super) fn hit_flying_rock(
        &self,
        player: &ComRc<IEntity>,
        layer: usize,
        actor: &OrientedBox,
    ) -> bool {
        let rocks = self.flying_rocks.rocks.borrow();
        if rocks.is_empty() || self.mechanism_script_running.get() || self.mechanism_input_locked()
        {
            return false;
        }
        for rock in rocks.iter() {
            if layer != rock.layer || !rock.entity.visible() || rock.phase.sin() * 200. > 60. {
                continue;
            }
            let hit = OrientedBox::from_bounds(
                rock.min,
                rock.max,
                rock.entity.transform().borrow().matrix(),
                1.,
            );
            if !actor.intersects(&hit) {
                continue;
            }
            // Use the authored destination, not the ground directly below
            // the end of the knockback or the nearest cell on this layer.
            let (layer, cell) = rock.destination;
            let Some(landing) = self.walk_cell_center(layer, cell) else {
                continue;
            };
            if let Some(c) = RoleController::get_role_controller(player.clone()) {
                let role = c.inner::<RoleController>();
                role.try_play_anim("z05", RoleAnimationRepeatMode::Repeat(1));
            }
            *self.flying_rocks.flight.borrow_mut() = Some(Flight {
                player: player.clone(),
                from: player.transform().borrow().position(),
                velocity: Vec3::new(300. * rock.direction.x, 300., 300. * rock.direction.z),
                elapsed: 0.,
                layer,
                landing,
            });
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn flying_rock_phase(&self, id: u16) -> Option<f32> {
        self.flying_rocks
            .rocks
            .borrow()
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.phase)
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH, the ancient road and the player model"]
fn shipped_flying_rocks_use_the_authored_destinations_and_shared_damage_timer() {
    use crate::openpal3::comdef::IScnSceneComponent;
    let assets = crate::openpal3::ui_art::fixture::shipped();
    let root = assets.load_scn_deferred("M11", "2");
    let comp = root
        .get_component(IScnSceneComponent::uuid())
        .unwrap()
        .query_interface::<IScnSceneComponent>()
        .unwrap();
    let scene = comp.inner::<ScnScene>();
    scene.load_objects_for_test();
    let player = assets
        .load_role("101", "C01", "ROLE_0".into(), true)
        .unwrap();
    root.add_entity(player.clone());
    let comp = RoleController::get_role_controller(player.clone()).unwrap();
    let role = comp.inner::<RoleController>();
    role.set_active(true);
    let stands = [
        (162, 247),
        (213, 243),
        (164, 234),
        (173, 221),
        (217, 209),
        (118, 177),
        (165, 204),
        (159, 184),
        (116, 159),
        (122, 145),
        (145, 140),
        (212, 160),
        (209, 137),
        (181, 149),
    ];
    assert_eq!(scene.flying_rocks.rocks.borrow().len(), stands.len());
    for (id, stand) in (14..=27).zip(stands) {
        let (layer, cell) = match id {
            17 | 20 | 21 => (1, (120, 75)),
            22..=24 => (1, (40, 15)),
            25 | 26 => (1, (200, 14)),
            27 => (1, (115, 18)),
            _ => (0, (32, 200)),
        };
        let start = scene.walk_cell_center(0, stand).unwrap();
        let target = scene.walk_cell_center(layer, cell).unwrap();
        for hz in [30, 60] {
            role.set_nav_layer(0);
            player.transform().borrow_mut().set_position(&start);
            root.camera_mut()
                .transform_mut()
                .set_position(&Vec3::add(&start, &Vec3::new(400., 400., 400.)))
                .look_at(&start);
            let dt = 1. / hz as f32;
            let phase = |phase| {
                scene
                    .flying_rocks
                    .rocks
                    .borrow_mut()
                    .iter_mut()
                    .find(|r| r.id == id)
                    .unwrap()
                    .phase = phase;
                scene.advance_rocks(0.);
            };
            phase(std::f32::consts::FRAC_PI_2);
            scene.set_mechanism_player(Some((player.clone(), 0)));
            assert_eq!(scene.update_hazard_damage(0., &mut 2.), None);
            phase(std::f32::consts::PI * 1.5);
            scene.set_mechanism_player(Some((player.clone(), 1)));
            assert_eq!(scene.update_hazard_damage(0., &mut 2.), None);
            scene.set_mechanism_player(Some((player.clone(), 0)));
            scene.set_mechanism_active(id, false);
            assert_eq!(scene.update_hazard_damage(0., &mut 2.), None);
            scene.set_mechanism_active(id, true);
            let mut timer = 1.2;
            assert_eq!(scene.update_hazard_damage(0., &mut timer), None);
            assert_eq!(
                scene.update_hazard_damage(dt, &mut timer),
                Some(0.05),
                "rock {id}"
            );
            assert_eq!(timer, 0.);
            assert!(scene.mechanism_input_locked() && scene.carrying_player());
            assert_eq!(scene.update_hazard_damage(0., &mut 2.), None);
            assert!(!scene.allows_saving(0, start));
            scene.update_mechanisms(dt);
            assert!(
                player.transform().borrow().position().y > start.y,
                "rock {id}"
            );
            if hz == 60 {
                root.camera_mut()
                    .transform_mut()
                    .set_position(&Vec3::new(0., 0., -5000.))
                    .look_at(&Vec3::new(0., 0., -6000.));
                scene.update_mechanisms(dt);
                assert!(!scene.rock_flight_active(), "off-screen rock {id}");
            }
            for _ in 0..=2 * hz {
                if !scene.mechanism_input_locked() {
                    break;
                }
                scene.update_mechanisms(dt);
            }
            assert!(!scene.carrying_player() && !scene.mechanism_input_locked());
            assert_eq!(role.nav_layer(), layer);
            assert_eq!(
                Vec3::sub(&player.transform().borrow().position(), &target).norm(),
                0.
            );
        }
    }
}
