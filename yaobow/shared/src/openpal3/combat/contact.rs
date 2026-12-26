//! Ordinary scene contact (0x4176fd), Row subgame contact (0x532f60),
//! then an independent opening roll (0x4edc60) before the initial meters.

use super::super::CombatRng;
use super::Opening;

#[path = "pursuit.rs"]
pub(crate) mod pursuit;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ContactBody {
    /// Runtime +4, +8, +c, in the same units as the collision radius.
    pub position: [f32; 3],
    /// +14, +18, +1c. Each actor looks along its own forward vector.
    pub forward: [f32; 3],
    pub radius: f32,
    /// Runtime +a4. 0x412230 updates it from the navigation height.
    pub ground: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ContactGate {
    /// 0xbfda6c, 2 in normal scene mode.
    pub mode: i32,
    /// Leader +4f0.
    pub leader_state: i32,
    /// Signed counts tested by 0x53d2d0 at 0x17b3eb4, 0x17b3ec4.
    pub blocked: [i32; 2],
}

impl Default for ContactGate {
    fn default() -> Self {
        Self {
            mode: 2,
            leader_state: 0,
            blocked: [0; 2],
        }
    }
}

fn length([x, y, z]: [f32; 3]) -> f64 {
    // The gbVec3D deltas live in f32. The x87 sum and sqrt stay in
    // registers until the comparison against the two summed radii.
    let [x, y, z] = [x, y, z].map(f64::from);
    (x * x + y * y + z * z).sqrt()
}

/// 0x4125d0 takes full x/z extents from the loaded model's box. The
/// dimensions are f32 before x87 computes the diagonal and scales it.
pub(crate) fn collision_radius(min: [f32; 3], max: [f32; 3]) -> f32 {
    (length([max[0] - min[0], 0., max[2] - min[2]]) * f64::from(0.4_f32)) as f32
}

/// 0x416620 uses the f32 factor from 0x56a9f0, then keeps the product
/// in x87 registers. Rounding before sin/cos flips the sign at 90°.
pub(crate) fn map_forward(angle_degrees: f32) -> [f32; 3] {
    let radians = f64::from(angle_degrees) * f64::from(f32::from_bits(0x3c8e_fa35));
    [radians.sin() as f32, 0., radians.cos() as f32]
}

/// 0x41ba10 normalizes the displacement from this actor to the other.
/// The caller only compares facing at distances of at least 12.
fn looks_at(body: ContactBody, target: ContactBody) -> bool {
    let direction = std::array::from_fn(|axis| target.position[axis] - body.position[axis]);
    let distance = length(direction);
    if distance > 500. {
        return false;
    }
    let distance = distance as f32;
    let [x, y, z] = std::array::from_fn(|axis| {
        f64::from(direction[axis]) / f64::from(distance) * f64::from(body.forward[axis])
    });
    z + y + x > 0.
}

/// Called for a loaded, active encounter actor. At this point the
/// engine has already skipped actors with +278 or +90 clear.
pub(crate) fn ordinary(
    leader: Option<ContactBody>,
    enemy: ContactBody,
    gate: ContactGate,
) -> Option<Opening> {
    let leader = leader?;
    if gate.mode != 2
        || gate.leader_state == 4
        || gate.blocked.into_iter().any(|count| count > 0)
        || !((f64::from(leader.ground) - f64::from(enemy.ground)).abs() < 24.)
    {
        return None;
    }
    let distance = length(std::array::from_fn(|axis| {
        enemy.position[axis] - leader.position[axis]
    }));
    if !(distance < f64::from(leader.radius) + f64::from(enemy.radius)) {
        return None;
    }
    if (distance as f32) < 12. {
        return Some(Opening::Normal);
    }
    Some(Opening::from_contact(
        looks_at(leader, enemy),
        looks_at(enemy, leader),
    ))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RowContact {
    pub position: [f32; 3],
    pub radius: f32,
    pub active: bool,
    pub model: bool,
}

/// 0x532f60 tests a horizontal ring, using [[source]+54] as its diameter.
/// Return the first scene index. This path clears +278 immediately.
pub(crate) fn row_contact(
    origin: [f32; 3],
    width: f32,
    enemies: impl IntoIterator<Item = RowContact>,
) -> Option<usize> {
    enemies.into_iter().position(|enemy| {
        if !enemy.active || !enemy.model {
            return false;
        }
        let distance = length([
            origin[0] - enemy.position[0],
            0.,
            origin[2] - enemy.position[2],
        ]);
        (distance - f64::from(width) * 0.5).abs() < f64::from(enemy.radius)
    })
}

/// Apply after the five weapon-pattern checks, before rolling meters.
/// 0x4074b3 maps contact 1 to config 2, and contact 2 to config 1.
/// 0x4edc60 then writes +218 (party) or +219 (enemy) on success.
pub(crate) fn roll_opening(candidate: Opening, story: bool, rng: &mut CombatRng) -> Opening {
    if !story && candidate != Opening::Normal && rng.next_u15() % 1024 < 512 {
        candidate
    } else {
        Opening::Normal
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::timeline::InitiativeTimeline;
    use super::*;
    use serde::Deserialize;

    #[test]
    fn model_radius_uses_full_horizontal_extents_and_ignores_height() {
        assert_eq!(collision_radius([-6., -200., -8.], [6., 200., 8.]), 8.);
        assert_eq!(collision_radius([2., -4., -1.], [2., 8., -1.]), 0.);
    }

    #[test]
    #[ignore = "requires PAL3_SETTLEMENT_RADIUS"]
    fn native_role_load_uses_the_active_box_and_keeps_its_radius_after_movement() {
        #[derive(Deserialize)]
        struct RadiusTrace {
            controls: Vec<Control>,
            models: Vec<Model>,
        }
        #[derive(Deserialize)]
        struct Control {
            missing: bool,
            action: u32,
            bits: u32,
            r#box: Option<[f32; 6]>,
            switch: Option<Switch>,
        }
        #[derive(Deserialize)]
        struct Switch {
            bits: u32,
            size: [f32; 3],
        }
        #[derive(Deserialize)]
        struct Model {
            model: String,
            pose: String,
            bounds: [f32; 6],
            bits: u32,
            objects: u32,
        }
        let path = std::env::var("PAL3_SETTLEMENT_RADIUS").unwrap();
        let trace: RadiusTrace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((trace.controls.len(), trace.models.len()), (177, 548));
        assert_eq!(trace.models.iter().filter(|m| m.objects == 2).count(), 10);
        assert_eq!(
            trace.controls.iter().filter(|c| c.switch.is_some()).count(),
            4
        );
        for c in trace.controls {
            if c.missing {
                assert_eq!((c.action, c.bits, c.r#box), (2, 99_f32.to_bits(), None));
                continue;
            }
            let [_, _, _, x, y, z] = c.r#box.unwrap();
            assert_eq!(c.action, 0);
            assert_eq!(collision_radius([0.; 3], [x, y, z]).to_bits(), c.bits);
            if let Some(later) = c.switch {
                assert_ne!(collision_radius([0.; 3], later.size).to_bits(), c.bits);
                assert_eq!(later.bits, c.bits);
            }
        }
        for model in trace.models {
            let [x0, y0, z0, x1, y1, z1] = model.bounds;
            assert_eq!(
                collision_radius([x0, y0, z0], [x1, y1, z1]).to_bits(),
                model.bits,
                "{} {}",
                model.model,
                model.pose
            );
        }
    }

    fn body(x: f32, forward_x: f32) -> ContactBody {
        ContactBody {
            position: [x, 0., 0.],
            forward: [forward_x, 0., 0.],
            radius: 10.,
            ground: 0.,
        }
    }

    #[test]
    fn map_angles_keep_the_native_sign_at_right_angles() {
        assert_eq!(map_forward(0.), [0., 0., 1.]);
        assert_eq!(map_forward(90.), [1., 0., 1.21679644e-8]);
        assert_eq!(map_forward(180.), [2.43359288e-8, 0., -1.]);
        assert_eq!(map_forward(-90.), [-1., 0., 1.21679644e-8]);
        assert!(map_forward(270.)[2] < 0.);
        assert!(map_forward(360.)[0] < 0.);
    }

    #[test]
    #[ignore = "requires PAL3_SETTLEMENT_ORIENTATION"]
    fn native_scene_heading_preserves_contact_order_at_perpendicular_angles() {
        #[derive(Deserialize)]
        struct Orientation {
            angles: Vec<(f32, [u32; 3])>,
            contacts: Vec<Axes>,
        }
        #[derive(Deserialize)]
        struct Axes {
            leader: f32,
            enemy: f32,
            x: f32,
            z: f32,
            radius: f32,
            opening: usize,
        }
        let path = std::env::var("PAL3_SETTLEMENT_ORIENTATION").unwrap();
        let trace: Orientation = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((trace.angles.len(), trace.contacts.len()), (728, 144));
        for (angle, expected) in trace.angles {
            assert_eq!(map_forward(angle).map(f32::to_bits), expected, "{angle}°");
        }
        for c in trace.contacts {
            let leader = ContactBody {
                forward: map_forward(c.leader),
                ..body(0., 0.)
            };
            let enemy = ContactBody {
                position: [c.x, 0., c.z],
                forward: map_forward(c.enemy),
                radius: c.radius,
                ground: 0.,
            };
            assert_eq!(
                ordinary(Some(leader), enemy, ContactGate::default()),
                Some([Opening::Normal, Opening::PartyReady, Opening::EnemiesReady][c.opening]),
                "{}° / {}° at ({}, {})",
                c.leader,
                c.enemy,
                c.x,
                c.z
            );
        }
    }

    #[test]
    fn contact_uses_opposite_target_vectors_and_strict_three_dimensional_overlap() {
        let gate = ContactGate::default();
        let check = |leader, enemy| ordinary(Some(leader), enemy, gate);
        assert_eq!(
            check(body(0., 1.), body(16., 1.)),
            Some(Opening::PartyReady)
        );
        assert_eq!(
            check(body(0., -1.), body(16., -1.)),
            Some(Opening::EnemiesReady)
        );
        assert_eq!(check(body(0., 1.), body(16., -1.)), Some(Opening::Normal));
        assert_eq!(check(body(0., 1.), body(11., 1.)), Some(Opening::Normal));
        assert_eq!(
            check(body(0., 1.), body(12., 1.)),
            Some(Opening::PartyReady)
        );
        assert_eq!(check(body(0., 1.), body(20., 1.)), None);
        let mut enemy = body(16., 1.);
        enemy.position[1] = 12.;
        assert_eq!(check(body(0., 1.), enemy), None);
        enemy.position[1] = 0.;
        enemy.ground = 24.;
        assert_eq!(check(body(0., 1.), enemy), None);
        assert_eq!(ordinary(None, enemy, gate), None);
    }

    #[test]
    fn row_contact_uses_first_active_model_in_the_horizontal_ring() {
        let scene = [0., 0., 0.];
        let object = |x| RowContact {
            position: [x, 1000., 0.],
            active: true,
            model: true,
            radius: 10.,
        };
        assert_eq!(row_contact(scene, 32., [object(6.), object(26.)]), None);
        assert_eq!(
            row_contact(
                scene,
                32.,
                [
                    RowContact {
                        active: false,
                        ..object(16.)
                    },
                    RowContact {
                        model: false,
                        ..object(16.)
                    },
                    object(25.),
                    object(16.)
                ]
            ),
            Some(2)
        );
    }

    #[test]
    fn opening_uses_a_single_half_range_roll_only_for_non_story_candidates() {
        for candidate in [Opening::PartyReady, Opening::EnemiesReady] {
            let mut rng = CombatRng::new(772);
            assert_eq!(roll_opening(candidate, true, &mut rng), Opening::Normal);
            assert_eq!(
                roll_opening(Opening::Normal, false, &mut rng),
                Opening::Normal
            );
            assert_eq!(rng.draws(), 0);
            assert_eq!(roll_opening(candidate, false, &mut rng), candidate);
            assert_eq!((rng.state(), rng.draws()), (167749047, 1));
            let mut rng = CombatRng::new(145);
            assert_eq!(roll_opening(candidate, false, &mut rng), Opening::Normal);
            assert_eq!((rng.state(), rng.draws()), (33562896, 1));
        }
    }

    #[derive(Deserialize)]
    struct Trace {
        contacts: Vec<Contact>,
        openings: Vec<Roll>,
    }
    #[derive(Deserialize)]
    #[serde(tag = "branch")]
    enum Contact {
        #[serde(rename = "map")]
        Map {
            position: [f32; 3],
            height: f32,
            radius: f32,
            facing: [f32; 2],
            forward_yz: [[f32; 2]; 2],
            mode: i32,
            state: i32,
            counts: [i32; 2],
            leader: bool,
            opening: Option<i32>,
        },
        #[serde(rename = "special")]
        RowGame {
            radius: f32,
            distance: f32,
            y: f32,
            active: bool,
            model: bool,
            extra: bool,
            hit: Option<usize>,
        },
    }
    #[derive(Deserialize)]
    struct Roll {
        story: bool,
        config: i32,
        seed: u32,
        roll: usize,
        flags: [u8; 2],
        first: (u32, u32),
        ready: [i32; 2],
        r#final: (u32, u32),
    }

    #[test]
    #[ignore = "requires PAL3_SETTLEMENT_RETURN"]
    fn native_contact_selection_and_every_opening_roll_match_through_initial_meters() {
        let path = std::env::var("PAL3_SETTLEMENT_RETURN").unwrap();
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((trace.contacts.len(), trace.openings.len()), (163, 2072));
        for case in trace.contacts {
            match case {
                Contact::Map {
                    position,
                    height,
                    radius,
                    facing,
                    forward_yz,
                    mode,
                    state,
                    counts,
                    leader,
                    opening,
                } => {
                    let actor = |n: usize, position, ground| ContactBody {
                        position,
                        ground,
                        radius,
                        forward: [facing[n], forward_yz[n][0], forward_yz[n][1]],
                    };
                    let actual = ordinary(
                        leader.then(|| actor(0, [0.; 3], 0.)),
                        actor(1, position, height),
                        ContactGate {
                            mode,
                            leader_state: state,
                            blocked: counts,
                        },
                    );
                    let expected = opening.map(|op| match op {
                        0 => Opening::Normal,
                        1 => Opening::PartyReady,
                        2 => Opening::EnemiesReady,
                        _ => unreachable!(),
                    });
                    assert_eq!(actual, expected, "at {position:?} x-facing {facing:?}");
                }
                Contact::RowGame {
                    radius,
                    distance,
                    y,
                    active,
                    model,
                    extra,
                    hit,
                } => {
                    let first = RowContact {
                        position: [distance, y, 0.],
                        active,
                        model,
                        radius: 10.,
                    };
                    let second = RowContact {
                        position: [radius, y, 0.],
                        active: true,
                        model: true,
                        radius: 10.,
                    };
                    assert_eq!(
                        row_contact(
                            [0.; 3],
                            2. * radius,
                            [first].into_iter().chain(extra.then_some(second))
                        ),
                        hit
                    );
                }
            }
        }
        let mut coverage = [[false; 1024]; 2];
        for row in trace.openings {
            let mut rng = CombatRng::new(row.seed);
            let candidate = match row.config {
                1 => Opening::EnemiesReady,
                2 => Opening::PartyReady,
                _ => Opening::Normal,
            };
            if !row.story && candidate != Opening::Normal {
                coverage[row.config as usize - 1][row.roll] = true;
            }
            let opening = roll_opening(candidate, row.story, &mut rng);
            assert_eq!(
                [
                    u8::from(opening == Opening::PartyReady),
                    u8::from(opening == Opening::EnemiesReady)
                ],
                row.flags
            );
            assert_eq!((rng.state(), rng.draws()), row.first);
            let mut speeds = [None; 11];
            speeds[0] = Some(3);
            speeds[5] = Some(7);
            let meters = InitiativeTimeline::new(speeds, opening, &mut rng);
            assert_eq!([0, 5].map(|i| meters.meter(i).unwrap().ready), row.ready);
            assert_eq!((rng.state(), rng.draws()), row.r#final);
        }
        assert!(coverage.into_iter().flatten().all(|covered| covered));
    }
}
