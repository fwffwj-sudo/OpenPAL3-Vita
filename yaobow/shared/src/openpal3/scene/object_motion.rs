//! SCE 90 is a scene action, independent of the issuing task's waits.
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::Vec3,
};

pub(super) struct ObjectMotion {
    entity: ComRc<IEntity>,
    movement: Option<Translation>,
    floating: Option<(f32, f32)>,
}

struct Translation {
    from: Vec3,
    to: Vec3,
    elapsed: f32,
    duration: f32,
}

impl ObjectMotion {
    pub(super) fn new(entity: ComRc<IEntity>, floating: bool) -> Self {
        let y = entity.transform().borrow().position().y;
        Self {
            entity,
            movement: None,
            floating: floating.then_some((y, 0.)),
        }
    }

    pub(super) fn start(&mut self, delta: Vec3, duration: f32) {
        let from = self.entity.transform().borrow().position();
        self.movement = Some(Translation {
            from,
            to: Vec3::add(&from, &delta),
            elapsed: 0.,
            duration,
        });
    }

    pub(super) fn advance(&mut self, dt: f32, fast: bool) -> bool {
        if !self.entity.visible() && !fast {
            return true;
        }
        let mut position = self.entity.transform().borrow().position();
        if let Some(path) = &mut self.movement {
            path.elapsed += dt;
            if fast || path.elapsed >= path.duration {
                position = path.to;
                self.movement = None;
            } else {
                // 0x42F460..0x42F58F uses half a cosine, not constant speed.
                let t = path.elapsed / path.duration;
                let k = 0.5 * (1. - (std::f32::consts::PI * t).cos());
                position = Vec3::add(
                    &path.from,
                    &Vec3::scalar_mul(k, &Vec3::sub(&path.to, &path.from)),
                );
            }
            if let Some((base_y, _)) = &mut self.floating {
                *base_y = position.y;
            }
        }
        // Type 17, parameter 3. The oscillation is added to the last
        // authored/moving base height, never to the previous frame's offset.
        if let Some((base_y, phase)) = &mut self.floating {
            *phase += dt;
            position.y = *base_y + 6. * phase.sin();
        }
        self.entity.transform().borrow_mut().set_position(&position);
        self.floating.is_some() || self.movement.is_some()
    }
}

#[test]
fn relative_motion_is_eased_clamped_and_pauses_while_hidden() {
    let entity = radiance::scene::CoreEntity::create("OBJECT_59".into(), true);
    let mut motion = ObjectMotion::new(entity.clone(), false);
    let pos = || entity.transform().borrow().position();
    motion.start(Vec3::new(500., 0., -500.), 8.);
    assert!(motion.advance(2., false));
    assert!((pos().x - 73.2233).abs() < 0.001);
    entity.set_visible(false);
    assert!(motion.advance(2., false));
    entity.set_visible(true);
    assert!(motion.advance(2., false));
    assert!((pos().z + 250.).abs() < 0.001);
    assert!(!motion.advance(5., false));
    assert_eq!(pos().x, 500.);
    motion.start(Vec3::new(-500., 0., 500.), 0.);
    assert!(!motion.advance(0., false));
    assert_eq!(pos().x, 0.);
    motion.start(Vec3::new(1., 0., 0.), 5.);
    assert!(!motion.advance(0., true));
    assert_eq!(pos().x, 1.);
}
