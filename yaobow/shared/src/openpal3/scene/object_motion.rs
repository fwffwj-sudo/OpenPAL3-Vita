//! SCE 90 is a scene action, independent of the issuing task's waits.
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::Vec3,
};

// SCE 90 and the plate movement queue both use PAL3 42f4d2.
// The normalized time and pi are single precision. Rounding the angle
// or cosine again before blending loses one ULP on M11's high stones.
pub(super) fn interpolate(from: Vec3, to: Vec3, progress: f32) -> Vec3 {
    let angle = f64::from(std::f32::consts::PI) * f64::from(progress);
    let weight = (1. - angle.cos()) * 0.5;
    let blend = |a: f32, b: f32| ((1. - weight) * f64::from(a) + weight * f64::from(b)) as f32;
    Vec3::new(
        blend(from.x, to.x),
        blend(from.y, to.y),
        blend(from.z, to.z),
    )
}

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

    pub(super) fn height(&self) -> f32 {
        self.entity.transform().borrow().position().y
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
            let elapsed = f64::from(path.elapsed) + f64::from(dt);
            if fast || elapsed >= f64::from(path.duration) {
                position = path.to;
                self.movement = None;
            } else {
                path.elapsed = elapsed as f32;
                position = interpolate(path.from, path.to, path.elapsed / path.duration);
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
