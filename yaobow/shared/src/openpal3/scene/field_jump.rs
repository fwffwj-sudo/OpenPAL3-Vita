use radiance::math::Vec3;

use crate::openpal3::loaders::nav_loader::NavMapPoint;

pub(super) fn contains_cell(
    (x, z): (i32, i32),
    (min_x, min_z): (i32, i32),
    (max_x, max_z): (i32, i32),
    padding: i32,
) -> bool {
    (min_x - padding..=max_x + padding).contains(&x)
        && (min_z - padding..=max_z + padding).contains(&z)
}

/// A field jump spans a short NAV gap and lands on the first continuous bank.
/// Only sample authored regions. A true flag identifies a NAV group
/// inside the gap. An unmarked wall or void alone never enables a jump.
pub(super) fn find_landing(
    from: Vec3,
    heading: Vec3,
    cell_size: f32,
    sample: impl Fn(&Vec3) -> Option<(NavMapPoint, bool)>,
) -> Option<Vec3> {
    let distance = heading.x.hypot(heading.z);
    if !distance.is_finite()
        || distance < 0.01
        || sample(&from)?.0.distance_to_border == 0
    {
        return None;
    }

    let step = (cell_size * 0.5).max(1.);
    let heading = heading.z.atan2(heading.x);
    [0., 20., -20., 40., -40., 60., -60.]
        .into_iter()
        .find_map(|angle: f32| {
            let (z, x) = (heading + angle.to_radians()).sin_cos();
            let mut gap_start = None;
            let mut marked = false;
            let mut bank_start = None;
            for index in 1..=(168. / step) as usize {
                let distance = index as f32 * step;
                let mut point = Vec3::new(from.x + x * distance, from.y, from.z + z * distance);
                let (nav, marker) = sample(&point)?;
                if nav.distance_to_border == 0 {
                    if bank_start.is_some() {
                        return None;
                    }
                    marked |= marker;
                    gap_start.get_or_insert(distance);
                } else if let Some(gap_start) = gap_start {
                    let start = *bank_start.get_or_insert(distance);
                    if !marked || start - gap_start < step * 1.5
                        || !nav.height.is_finite()
                        || (nav.height - from.y).abs() > 65.
                    {
                        return None;
                    }
                    if distance - start >= cell_size {
                        point.y = nav.height;
                        return Some(point);
                    }
                } else if distance >= 42. {
                    return None;
                }
            }
            None
        })
}

pub(crate) struct FieldJump {
    from: Vec3,
    to: Vec3,
    progress: f32,
    duration: f32,
    has_animation: bool,
}

impl FieldJump {
    pub(crate) fn new(from: Vec3, to: Vec3, animation_length: Option<f32>) -> Self {
        let distance = (to.x - from.x).hypot(to.z - from.z);
        let animation_length = animation_length.filter(|length| length.is_finite() && *length > 0.);
        Self {
            from,
            to,
            progress: 0.,
            duration: animation_length.unwrap_or_else(|| (distance / 180.).clamp(0.45, 0.8)),
            has_animation: animation_length.is_some(),
        }
    }

    pub(crate) fn takeoff(&self) -> Vec3 {
        self.from
    }

    pub(crate) fn advance(&mut self, delta: f32) -> (Vec3, Vec3, bool) {
        let elapsed = crate::openpal3::asset_manager::pal3_actor_frame_delta(delta);
        self.progress = (self.progress + elapsed / self.duration).clamp(0., 1.);
        // C04 already lifts the mesh. Move between the banks during its
        // airborne frames and keep the camera aimed at ground level.
        let travel = if self.has_animation {
            ((self.progress - 0.24) / 0.40).clamp(0., 1.)
        } else {
            self.progress
        };
        let ground = Vec3::lerp(&self.from, &self.to, travel);
        let mut position = ground;
        if !self.has_animation {
            position.y += 38. * 4. * travel * (1. - travel);
        }
        (position, ground, self.progress == 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BANK: NavMapPoint = NavMapPoint { height: 118., distance_to_border: 2 };
    const GAP: NavMapPoint = NavMapPoint { height: 0., distance_to_border: 0 };

    #[test]
    fn jump_requires_a_nearby_gap_and_room_on_the_far_bank() {
        let from = Vec3::new(0., BANK.height, 0.);
        let sample = |point: &Vec3| {
            if point.x > 100. || point.z.abs() > 16. {
                None
            } else if (20. ..60.).contains(&point.x) {
                Some((GAP, true))
            } else {
                Some((BANK, false))
            }
        };
        let landing = find_landing(from, Vec3::EAST, 12., sample).unwrap();
        assert_eq!(landing.y, BANK.height);
        assert!(landing.x >= 72.);
        assert!(find_landing(landing, Vec3::new(-1., 0., 0.), 12., sample).is_some());
        assert!(find_landing(from, Vec3::EAST, 12., |p| {
            sample(p).map(|(point, _)| (point, false))
        }).is_none());
        assert!(find_landing(from, Vec3::BACK, 12., sample).is_none());
        assert!(find_landing(from, Vec3::EAST, 12., |_| Some((BANK, false))).is_none());
        assert!(find_landing(from, Vec3::EAST, 12., |point| {
            if point.x >= 66. { None } else { sample(point) }
        }).is_none());
    }

    #[test]
    fn animated_and_fallback_jumps_both_settle_on_the_exact_destination() {
        let from = Vec3::new(1., 100., 3.);
        let to = Vec3::new(98., 120., 37.);
        for length in [None, Some(2.3)] {
            let mut jump = FieldJump::new(from, to, length);
            let (position, _, landed) = jump.advance(0.);
            assert_eq!([position.x, position.y, position.z], [from.x, from.y, from.z]);
            assert!(!landed);
            let (position, ground, landed) = jump.advance(jump.duration * 0.2);
            assert_eq!(position.y > ground.y, length.is_none());
            assert!(!landed);
            let (position, ground) = loop {
                let (position, ground, landed) = jump.advance(0.1);
                if landed {
                    break (position, ground);
                }
            };
            assert_eq!([position.x, position.y, position.z], [to.x, to.y, to.z]);
            assert_eq!([ground.x, ground.y, ground.z], [to.x, to.y, to.z]);
        }
    }
}
