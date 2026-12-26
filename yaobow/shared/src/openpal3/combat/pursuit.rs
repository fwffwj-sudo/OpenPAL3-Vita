//! Scene enemy logic in 0x417420. The world controller asks for a pursuit
//! decision after steering the previous motion and before moving the body.

use super::{ContactBody, ContactGate, Opening, length, ordinary};
use crate::openpal3::combat::CombatRng;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Profile {
    pub roam_radius: f32,
    pub leash: f32,
    pub sight: f32,
    pub roam_speed: f32,
    /// Full free-movement speed on selecting action 1 anew. An existing
    /// chase path keeps its previous speed when the action does not change.
    pub return_speed: f32,
    pub chase_speed: f32,
}

impl Profile {
    /// GDB +2f1..+2f4. The constants follow the monster section of
    /// datascript/scene.txt. 0x417040 reads the last sight slot directly.
    pub(crate) fn from_role([range, _, walk, attack]: [u8; 4]) -> Self {
        let roam_radius = match range {
            0 | 1 => 40.,
            2 => 60.,
            3 => 100.,
            _ => 0.,
        };
        let return_speed = match walk {
            0 => 0.,
            1 => 30.,
            2 => 50.,
            _ => 100.,
        };
        Self {
            roam_radius,
            leash: roam_radius * 10.,
            sight: 400.,
            roam_speed: if range == 0 { 0. } else { return_speed * 0.5 },
            return_speed,
            chase_speed: match attack {
                1 => 210.,
                2 => 240.,
                _ => 160.,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum Phase {
    #[default]
    Free = 0,
    Tracking = 1,
    Returning = 2,
    Paused = 3,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub leader: Option<ContactBody>,
    pub enemy: ContactBody,
    /// SCN +4c/+50, not where the enemy started chasing.
    pub home: [f32; 2],
    pub same_layer: bool,
    /// Current movement state (+4f4) is nonzero after 0x413cd0.
    pub moving: bool,
    pub repellent: bool,
    pub fear: bool,
    /// 0x58b230 <= 0.
    pub paused: bool,
    pub gate: ContactGate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    None,
    Chase,
    Flee,
    Return,
    Roam,
    Stop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Step {
    pub phase: Phase,
    pub action: Action,
    pub contact: Option<Opening>,
}

fn difference(to: [f32; 3], from: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

impl Frame {
    fn home_distance(self, position: [f32; 3]) -> f64 {
        length(difference(position, [self.home[0], 0., self.home[1]]))
    }

    /// 0x4178a0. Close detection skips the field-of-view and line checks
    /// but still requires the same layer and the leader within the leash.
    pub(crate) fn can_acquire(self, profile: Profile, can_see: impl FnOnce() -> bool) -> bool {
        let Some(leader) = self.leader else {
            return false;
        };
        if self.repellent
            || !self.same_layer
            || self.home_distance(leader.position) > f64::from(profile.leash) * f64::from(0.8_f32)
        {
            return false;
        }
        let delta = difference(leader.position, self.enemy.position);
        let distance = length(delta) as f32;
        if distance < 120. {
            return true;
        }
        if !(distance < profile.sight) {
            return false;
        }
        let dot: f64 = delta
            .into_iter()
            .zip(self.enemy.forward)
            .map(|(d, f)| f64::from(d / distance) * f64::from(f))
            .sum();
        dot > f64::from(0.7_f32) && can_see()
    }
}

impl Phase {
    pub(crate) fn step(
        self,
        profile: Profile,
        frame: Frame,
        can_see: impl FnOnce() -> bool,
    ) -> Step {
        let mut phase = self;
        let mut action = Action::None;
        match self {
            Self::Paused if !frame.paused => {
                phase = Self::Returning;
                action = Action::Return;
            }
            Self::Paused => {}
            Self::Returning if !frame.moving => {
                phase = Self::Free;
                action = Action::Roam;
            }
            Self::Free | Self::Returning => {
                if frame.can_acquire(profile, can_see) {
                    phase = Self::Tracking;
                    action = if frame.fear {
                        Action::Flee
                    } else {
                        Action::Chase
                    };
                    // This branch jumps past the stop transition.
                    return Step {
                        phase,
                        action,
                        contact: frame.contact(),
                    };
                }
            }
            Self::Tracking => {
                let too_far = if frame.fear {
                    frame.leader.is_none_or(|leader| {
                        length(difference(frame.enemy.position, leader.position))
                            > f64::from(profile.sight) * f64::from(1.4_f32)
                    })
                } else {
                    frame.home_distance(frame.enemy.position) > f64::from(profile.leash)
                };
                if too_far || frame.leader.is_none() {
                    phase = Self::Returning;
                    action = Action::Return;
                } else if !frame.fear {
                    action = Action::Chase;
                }
            }
        }
        if frame.paused && self != Self::Paused {
            phase = Self::Paused;
            action = Action::Stop;
        }
        Step {
            phase,
            action,
            contact: frame.contact(),
        }
    }
}

impl Frame {
    fn contact(self) -> Option<Opening> {
        if self.paused {
            None
        } else {
            ordinary(self.leader, self.enemy, self.gate)
        }
    }
}

/// 0x417a22..0x417a79 uses __ftol, including truncation toward zero
/// for coordinates just below the negative map edge.
pub(crate) fn nav_cell([x, _, z]: [f32; 3], minimum: [f32; 2]) -> [i32; 2] {
    std::array::from_fn(|i| ((f64::from([x, z][i]) - f64::from(minimum[i])) / 12.) as i32)
}

#[path = "overlay.rs"]
mod overlay;
pub(crate) use overlay::Overlay;

#[path = "encounter_route.rs"]
mod encounter_route;
pub(crate) use encounter_route::{Grid, Passage};
use encounter_route::{Routes, Steering};

/// 0x421020. The caller rejects coordinates outside the map, then
/// supplies the low clearance byte and the active overlay at this cell,
/// if any. The overlay reads SCN +48, +4c and the high byte of +24.
pub(crate) fn sight_cell(distance_to_border: u8, object: Option<(u8, i32, bool)>) -> bool {
    let clear = distance_to_border > 1;
    match object {
        None => clear,
        Some((5 | 7 | 19 | 22 | 34 | 37 | 38 | 40, _, pass) | (11, 1, pass)) => clear || pass,
        Some((_, _, pass)) => clear && pass,
    }
}

/// 0x4215b0 checks the two endpoints before walking the major axis.
/// Ties in the accumulated error step the minor coordinate.
pub(crate) fn line_clear(
    from: [i32; 2],
    to: [i32; 2],
    mut open: impl FnMut(i32, i32) -> bool,
) -> bool {
    if !open(from[0], from[1]) || !open(to[0], to[1]) {
        return false;
    }
    let mut p = from;
    let delta: [i64; 2] = std::array::from_fn(|i| i64::from(to[i]) - i64::from(from[i]));
    let major = usize::from(delta[0].abs() < delta[1].abs());
    let minor = major ^ 1;
    let n = delta[major].abs();
    let mut error = -n;
    for _ in 0..n {
        if !open(p[0], p[1]) {
            return false;
        }
        error += 2 * delta[minor].abs();
        if error >= 0 {
            p[minor] += delta[minor].signum() as i32;
            error -= 2 * n;
        }
        p[major] += delta[major].signum() as i32;
    }
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Motion {
    pub velocity: [f32; 3],
    pub acceleration: [f32; 3],
}

fn limit(vector: [f32; 3], maximum: f32) -> [f32; 3] {
    let norm = length(vector);
    if norm > f64::from(maximum) && norm > 0. {
        let scale = f64::from(maximum) / norm;
        vector.map(|v| (f64::from(v) * scale) as f32)
    } else {
        vector
    }
}

/// 0x100250A0. The engine uses world up for a nearly zero vector.
fn unit(vector: [f32; 3]) -> [f32; 3] {
    let norm = length(vector);
    if norm < f64::from(0.005_f32) {
        [0., 1., 0.]
    } else {
        vector.map(|v| (f64::from(v) / norm) as f32)
    }
}

impl Motion {
    /// 0x414003, movement 1 only, before the acquisition decision. Pass
    /// the map CRT stream. The battle RNG starts separately. The caller
    /// retains bias (+560) between frames, starting from [0; 3].
    pub(crate) fn wander(&mut self, forward: [f32; 3], bias: &mut [f32; 3], rng: &mut CombatRng) {
        self.wander_with_force(forward, bias, rng, 400.);
    }

    fn wander_with_force(
        &mut self,
        forward: [f32; 3],
        bias: &mut [f32; 3],
        rng: &mut CombatRng,
        force: f32,
    ) {
        let mut draw =
            || (f64::from(rng.next_u15()) * f64::from(f32::from_bits(0x3880_0100)) - 1.) as f32;
        let z = draw();
        let y = draw();
        let x = draw();
        let jitter = unit([x, y, z]);
        *bias = unit([
            (f64::from(bias[0]) + f64::from(jitter[0]) * f64::from(0.2_f32)) as f32,
            bias[1],
            bias[2] + jitter[2] * 0.2,
        ]);
        let side = unit([-forward[2], 0., forward[0]]);
        let local: [f32; 3] = std::array::from_fn(|i| {
            side[i] * bias[0] + [0., 1., 0.][i] * bias[1] + forward[i] * bias[2]
        });
        let portion = force * 0.2;
        let acceleration = std::array::from_fn(|i| {
            (f64::from(forward[i]) * f64::from(portion) * f64::from(1.414_f32)) as f32
                + local[i] * portion
        });
        self.acceleration = limit(acceleration, force * 0.3);
        self.acceleration[1] = 0.;
    }

    /// 0x41AD40 runs after a failed acquisition in phase 0. Its boundary
    /// is horizontal, but the pull uses a 3D direction toward (x, 0, z).
    pub(crate) fn confine(
        &mut self,
        enemy: [f32; 3],
        home: [f32; 2],
        radius: f32,
        bias: &mut [f32; 3],
    ) {
        let scale = 1.4_f32;
        let predicted = [
            (f64::from(enemy[0]) + f64::from(self.velocity[0]) * f64::from(scale)
                - f64::from(home[0])) as f32,
            0.,
            (enemy[2] + self.velocity[2] * scale) - home[1],
        ];
        let distance = length(predicted);
        if distance > f64::from(radius) {
            *bias = unit(difference([home[0], 0., home[1]], enemy));
            let amount =
                ((f64::from(distance as f32) - f64::from(radius)) * f64::from(scale)) as f32;
            self.acceleration[0] =
                (f64::from(self.acceleration[0]) + f64::from(bias[0]) * f64::from(amount)) as f32;
            for i in 1..3 {
                self.acceleration[i] += bias[i] * amount;
            }
            self.acceleration = limit(self.acceleration, 400.);
        }
    }

    /// 0x4122C0 after accepted motion except movement 8.
    pub(crate) fn heading(&self) -> [f32; 3] {
        unit(self.velocity)
    }

    /// 0x414250 steers toward a desired velocity, not toward a point.
    pub(crate) fn steer(&mut self, goal_velocity: [f32; 3], force: f32) {
        self.acceleration = limit(difference(goal_velocity, self.velocity), force);
    }

    /// The straight, unobstructed segment of 0x413850. Multi-segment
    /// routing must supply the path direction at its own look-ahead point.
    /// 0x413390 with a negative sign instead turns directly away.
    /// False means +4f4 is idle and 0x41765a skips integration.
    pub(crate) fn track_line(
        &mut self,
        body: ContactBody,
        target: [f32; 3],
        speed: f32,
        flee: bool,
    ) -> bool {
        let delta = difference(target, body.position);
        let distance = length(delta);
        if distance == 0. || (!flee && distance < 12.) {
            // 0x4142e0 clears +510 and +51c, not +528.
            self.velocity = [0.; 3];
            return false;
        }
        if flee {
            let factor = -f64::from(speed) / distance;
            self.steer(delta.map(|v| (f64::from(v) * factor) as f32), 800.);
            return true;
        }
        let direction = delta.map(|v| (f64::from(v) / distance) as f32);
        let ahead = body.forward.map(|v| 36. * v);
        let dot: f64 = direction
            .into_iter()
            .zip(body.forward)
            .map(|(a, b)| f64::from(a) * f64::from(b))
            .sum();
        let along = (36. * dot).clamp(0., distance);
        let projection = direction.map(|v| (f64::from(v) * along) as f32);
        let desired = if dot > 0.5 && length(difference(ahead, projection)) < 6. {
            body.forward
        } else if distance > 36. {
            direction
        } else {
            // The path is refreshed while retaining the last steering.
            return true;
        };
        self.steer(desired.map(|v| speed * v), 800.);
        true
    }

    /// 0x41765a updates velocity before contact. 0x411e00 attempts the
    /// returned displacement only after contact. Navigation may reject it.
    pub(crate) fn integrate(&mut self, elapsed: f32, speed: f32) -> [f32; 3] {
        // X stays in the x87 register. The Z product is spilled to f32.
        self.velocity[0] = (f64::from(self.velocity[0])
            + f64::from(self.acceleration[0]) * f64::from(elapsed))
            as f32;
        self.velocity[1] = 0.;
        self.velocity[2] += self.acceleration[2] * elapsed;
        self.velocity = limit(self.velocity, speed);
        if self
            .velocity
            .into_iter()
            .map(|v| f64::from(v).powi(2))
            .sum::<f64>()
            <= f64::from(0.005_f32)
        {
            return [0.; 3];
        }
        limit(self.velocity.map(|v| v * elapsed), 18.)
    }
}

/// Movement (+4f4) survives changes of the pursuit phase (+588). In
/// particular, a request shorter than 12 can leave the old motion intact.
#[derive(Clone, Copy, Debug, Default)]
enum Movement {
    #[default]
    Wander,
    Route {
        tracking: Option<[f32; 3]>,
    },
    Flee,
}

#[derive(Default)]
pub(crate) struct EncounterPursuit {
    pub(crate) phase: Phase,
    pub(crate) motion: Motion,
    pub(crate) moving: bool,
    movement: Movement,
    path: Vec<[f32; 3]>,
    pub(crate) passage_index: Option<usize>,
    occluded: u8,
    bias: [f32; 3],
    speed: f32,
    force: f32,
}

impl EncounterPursuit {
    pub(crate) fn new(profile: Profile) -> Self {
        let moving = profile.roam_speed > 0.;
        Self {
            speed: profile.roam_speed,
            moving,
            force: if moving { 400. } else { 0. },
            ..Default::default()
        }
    }

    /// 0x4142E0 clears velocity and movement, retaining +528 and +560.
    pub(crate) fn blocked(&mut self) {
        self.passage_index = None;
        self.moving = false;
        self.speed = 0.;
        self.force = 0.;
        self.motion.velocity = [0.; 3];
    }

    /// 0x413CD0 runs on the previous motion. A chase uses last tick's
    /// path, while movement 6 reads the leader's current position.
    fn steer_previous(&mut self, frame: &mut Frame, crt: &mut CombatRng, routes: &mut impl Routes) {
        if !self.moving {
            return;
        }
        let body = frame.enemy;
        match self.movement {
            Movement::Wander => {
                self.motion
                    .wander_with_force(body.forward, &mut self.bias, crt, self.force)
            }
            Movement::Flee => {
                if let Some(leader) = frame.leader {
                    self.motion
                        .track_line(body, leader.position, self.speed, true);
                }
            }
            Movement::Route { tracking } => {
                match encounter_route::follow(&self.path, body, tracking) {
                    Steering::Stop => self.blocked(),
                    Steering::Arrive(point) => {
                        frame.enemy.position = point;
                        self.blocked();
                    }
                    Steering::Face(direction) => self
                        .motion
                        .steer(direction.map(|v| v * self.speed), self.force),
                    Steering::Replan => {
                        if let Some(target) = tracking {
                            self.route(body.position, target, true, self.speed, routes, true);
                        }
                    }
                }
            }
        }
    }

    /// 0x412e60 refreshes a visible route to the actual leader without
    /// allocating a search. Behind a wall it keeps following the old
    /// segments until the 31st blocked request or the look-ahead runs out.
    fn route(
        &mut self,
        from: [f32; 3],
        target: [f32; 3],
        tracking: bool,
        speed: f32,
        routes: &mut impl Routes,
        force: bool,
    ) {
        let active = self.moving && matches!(self.movement, Movement::Route { .. });
        let passage = if tracking {
            routes.passage()
        } else {
            Passage::Same
        };
        if tracking && active && self.passage_index.is_none() {
            self.movement = Movement::Route {
                tracking: Some(target),
            };
            if matches!(passage, Passage::Same) && routes.visible(from, target) {
                self.path.clear();
                self.path.extend([from, target]);
                return;
            }
            if !force && self.occluded < 30 {
                self.occluded += 1;
                return;
            }
        }
        self.occluded = 0;
        let end = match passage {
            Passage::Unavailable => return,
            Passage::Seek(index, point) => {
                if self.passage_index == Some(index) && active && !force {
                    self.movement = Movement::Route {
                        tracking: Some(target),
                    };
                    return;
                }
                self.passage_index = Some(index);
                point
            }
            Passage::Same => {
                self.passage_index = None;
                target
            }
        };
        if self.passage_index.is_some() || length(difference(from, end)) >= 12. {
            self.path = routes.search(from, end);
            if self.path.len() < 2 {
                self.blocked();
                return;
            }
            self.movement = Movement::Route {
                tracking: tracking.then_some(target),
            };
            self.moving = true;
        } else if !tracking && active {
            self.movement = Movement::Route { tracking: None };
        }
        if self.moving {
            self.speed = speed;
            self.force = 800.;
        }
    }

    pub(crate) fn corrected_step(&self, from: [f32; 3], to: [f32; 3]) -> Option<[f32; 3]> {
        if !self.moving || !matches!(self.movement, Movement::Route { .. }) {
            return None;
        }
        encounter_route::corrected(&self.path, from, to, self.motion.heading())
    }

    pub(crate) fn step<F: FnMut(i32, i32) -> Option<(u8, bool, f32)>>(
        &mut self,
        profile: Profile,
        frame: Frame,
        delta: f32,
        crt: &mut CombatRng,
        grid: &mut Grid<F>,
    ) -> (Option<Opening>, [f32; 3]) {
        self.advance(profile, frame, delta, crt, grid)
    }

    fn advance(
        &mut self,
        profile: Profile,
        mut frame: Frame,
        delta: f32,
        crt: &mut CombatRng,
        routes: &mut impl Routes,
    ) -> (Option<Opening>, [f32; 3]) {
        let previous = frame.enemy.position;
        self.steer_previous(&mut frame, crt, routes);
        frame.moving = self.moving;
        let here = frame.enemy.position;
        let step = self.phase.step(profile, frame, || {
            frame
                .leader
                .is_some_and(|leader| routes.visible(here, leader.position))
        });
        match step.action {
            Action::Stop => self.blocked(),
            Action::Flee => {
                self.passage_index = None;
                self.moving = true;
                self.movement = Movement::Flee;
                self.speed = profile.chase_speed;
                self.force = 800.;
            }
            Action::Chase => {
                if let Some(leader) = frame.leader {
                    // 0x417850 forces a route on acquisition and calls
                    // 0x412710 even if 0x412e60 just rewrote a visible
                    // two-point path. A returning enemy can still be using
                    // its old action with a zero speed limit at this point.
                    let acquired = self.phase != Phase::Tracking;
                    self.route(
                        here,
                        leader.position,
                        true,
                        profile.chase_speed,
                        routes,
                        acquired,
                    );
                    if acquired && self.moving {
                        self.speed = profile.chase_speed;
                        self.force = 800.;
                    }
                }
            }
            Action::Return => {
                let home = [frame.home[0], 0., frame.home[1]];
                let speed = if self.moving {
                    self.speed
                } else {
                    profile.return_speed
                };
                self.route(here, home, false, speed, routes, false);
            }
            Action::Roam => {
                // 0x412A50 sets movement 1 even for a normally static
                // actor. Speed can be zero while the CRT keeps advancing.
                self.moving = true;
                self.passage_index = None;
                self.movement = Movement::Wander;
                self.speed = profile.roam_speed;
                self.force = 400.;
            }
            Action::None if self.phase == Phase::Free && self.moving => {
                self.motion
                    .confine(here, frame.home, profile.roam_radius, &mut self.bias);
            }
            Action::None => {}
        }
        self.phase = step.phase;
        let mut displacement = difference(here, previous);
        if self.moving && !frame.paused {
            let movement = self.motion.integrate(delta, self.speed);
            for i in 0..3 {
                displacement[i] += movement[i];
            }
        }
        (step.contact, displacement)
    }
}

#[cfg(test)]
mod tests {
    use super::super::map_forward;
    use super::*;
    use crate::openpal3::loaders::stats::StatsData;
    use common::store_ext::StoreExt2;
    use serde::Deserialize;

    fn actor(position: [f32; 3], forward: [f32; 3]) -> ContactBody {
        ContactBody {
            position,
            forward,
            radius: 10.,
            ground: 0.,
        }
    }
    fn approach(x: f32) -> Frame {
        Frame {
            leader: Some(actor([0.; 3], [1., 0., 0.])),
            enemy: actor([x, 0., 0.], map_forward(90.)),
            home: [0.; 2],
            same_layer: true,
            moving: false,
            repellent: false,
            fear: false,
            paused: false,
            gate: ContactGate::default(),
        }
    }

    #[test]
    fn sight_overlays_can_open_or_block_a_cell() {
        assert!(!sight_cell(1, None));
        assert!(sight_cell(2, None));
        assert!(!sight_cell(2, Some((11, 0, false))));
        assert!(sight_cell(2, Some((11, 1, false))));
        assert!(sight_cell(0, Some((40, 0, true))));
        assert!(!sight_cell(1, Some((41, 0, true))));
        assert_eq!(nav_cell([-12.1, 0., -11.9], [0.; 2]), [-1, 0]);
    }

    #[test]
    fn close_acquisition_skips_sight_but_not_the_leader_leash() {
        let profile = Profile::from_role([0, 1, 0, 1]);
        let mut frame = approach(119.999);
        frame.home = [320., 0.];
        assert!(frame.can_acquire(profile, || panic!("close sight ray")));
        frame.home[0] = 320.001;
        assert!(!frame.can_acquire(profile, || true));
        frame.home[0] = 320.;
        frame.enemy.position[0] = 120.;
        assert!(!frame.can_acquire(profile, || true));
        frame.enemy.forward = [-1., 0., 0.];
        assert!(!frame.can_acquire(profile, || false));
        assert!(frame.can_acquire(profile, || true));
        frame.repellent = true;
        assert!(!frame.can_acquire(profile, || true));
        assert_eq!(
            Phase::Tracking
                .step(profile, frame, || panic!("new ray while tracking"))
                .action,
            Action::Chase
        );
        frame.fear = true;
        frame.enemy.position[0] = 559.99994;
        assert_eq!(
            Phase::Tracking.step(profile, frame, || false).phase,
            Phase::Tracking
        );
        frame.enemy.position[0] = 560.;
        assert_eq!(
            Phase::Tracking.step(profile, frame, || false).phase,
            Phase::Returning
        );
    }

    #[test]
    fn steering_then_contact_then_displacement() {
        let profile = Profile::from_role([1, 0, 3, 2]);
        let mut frame = approach(60.);
        let mut phase = Phase::Free;
        let mut motion = Motion::default();
        for turn in 1..=8 {
            if phase == Phase::Tracking {
                assert!(motion.track_line(frame.enemy, [0.; 3], profile.chase_speed, false));
            }
            let step = phase.step(profile, frame, || panic!("near"));
            phase = step.phase;
            assert_eq!(phase, Phase::Tracking);
            assert_eq!(step.contact, (turn == 8).then_some(Opening::Normal));
            let [dx, _, _] = motion.integrate(0.1, profile.chase_speed);
            if dx != 0. {
                frame.enemy.forward = [dx.signum(), 0., 0.];
            }
            frame.enemy.position[0] += dx;
            if turn == 7 {
                assert_eq!(frame.enemy.position[0], 17.051273);
            }
        }
        assert!(frame.enemy.position[0] < 12.);
        let previous = motion.acceleration;
        assert!(!motion.track_line(frame.enemy, [0.; 3], profile.chase_speed, false));
        assert_eq!(motion.velocity, [0.; 3]);
        assert_eq!(motion.acceleration, previous);
    }

    #[derive(Deserialize)]
    struct Trace {
        profiles: Vec<Entry>,
        acquisition: Vec<Case>,
        transitions: Vec<Case>,
        lines: Vec<Ray>,
        travel: Vec<Travel>,
    }
    #[derive(Deserialize)]
    struct Entry {
        id: u32,
        flags: [u8; 4],
        params: [f32; 9],
    }
    #[derive(Deserialize)]
    struct Case {
        id: u32,
        phase: usize,
        enemy: [f32; 3],
        forward: [f32; 3],
        home: [f32; 2],
        leader: Option<[f32; 3]>,
        moving: bool,
        paused: bool,
        repel: bool,
        fear: bool,
        same: bool,
        blocked: Option<[i32; 2]>,
        gate: i32,
        phase_out: u8,
        cells: Vec<[i32; 2]>,
        contact: Option<usize>,
        flow: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Ray {
        start: [i32; 2],
        end: [i32; 2],
        blocked: Option<[i32; 2]>,
        cells: Vec<[i32; 2]>,
        clear: bool,
    }
    #[derive(Deserialize)]
    struct Travel {
        start: f32,
        direction: f32,
        fear: bool,
        delta: f32,
        speed: f32,
        allow: bool,
        frames: Vec<Tick>,
    }
    #[derive(Deserialize)]
    struct Tick {
        before: f32,
        after: f32,
        forward: f32,
        velocity: f32,
        accel: f32,
        phase: u8,
        motion: u8,
        speed: f32,
        hit: Option<(f32, f32, usize)>,
    }
    fn opening(code: usize) -> Opening {
        [Opening::Normal, Opening::PartyReady, Opening::EnemiesReady][code]
    }
    impl Case {
        fn action(&self) -> Action {
            let has = |address: &str| self.flow.iter().any(|s| s == address);
            if has("0x4175ad") || has("0x41748b") {
                Action::Stop
            } else if has("0x417559") || has("0x417631") {
                Action::Return
            } else if has("0x4175c2") {
                Action::Roam
            } else if has("0x417850") && self.fear {
                Action::Flee
            } else if has("0x412e60") {
                Action::Chase
            } else {
                Action::None
            }
        }
        fn check(&self, profile: Profile, index: usize) {
            let frame = Frame {
                leader: self.leader.map(|pos| actor(pos, [1., 0., 0.])),
                enemy: actor(self.enemy, self.forward),
                home: self.home,
                same_layer: self.same,
                moving: self.moving,
                repellent: self.repel,
                fear: self.fear,
                paused: self.paused,
                gate: ContactGate {
                    mode: self.gate,
                    ..Default::default()
                },
            };
            let phase = [
                Phase::Free,
                Phase::Tracking,
                Phase::Returning,
                Phase::Paused,
            ][self.phase];
            let mut cells = vec![];
            let step = phase.step(profile, frame, || {
                line_clear(
                    nav_cell(self.enemy, [0.; 2]),
                    nav_cell(self.leader.unwrap(), [0.; 2]),
                    |x, z| {
                        cells.push([x, z]);
                        Some([x, z]) != self.blocked
                    },
                )
            });
            assert_eq!(
                (step.phase as u8, step.action, step.contact),
                (self.phase_out, self.action(), self.contact.map(opening)),
                "case {index} {phase:?} {frame:?}"
            );
            assert_eq!(cells, self.cells, "ray {index} {frame:?}");
        }
    }
    impl Travel {
        fn check(&self, profile: Profile, index: usize) {
            let mut frame = approach(self.start);
            frame.enemy.forward = map_forward(self.direction);
            frame.fear = self.fear;
            let mut phase = Phase::Free;
            let mut motion = Motion {
                velocity: [self.speed, 0., 0.],
                ..Default::default()
            };
            for (turn, tick) in self.frames.iter().enumerate() {
                let before = frame.enemy.position[0];
                assert_eq!(before, tick.before, "{index}:{turn}");
                let advancing = phase != Phase::Tracking
                    || motion.track_line(frame.enemy, [0.; 3], profile.chase_speed, self.fear);
                frame.moving = phase == Phase::Tracking && advancing;
                let step = phase.step(profile, frame, || panic!("unexpected ray {index}:{turn}"));
                phase = step.phase;
                assert_eq!(phase as u8, tick.phase, "{index}:{turn}");
                assert_eq!(
                    step.contact.map(|o| (before, frame.enemy.forward[0], o)),
                    tick.hit.map(|(x, f, o)| (x, f, opening(o))),
                    "contact {index}:{turn}"
                );
                let (dx, mode, speed) = if advancing {
                    (
                        motion.integrate(self.delta, profile.chase_speed)[0],
                        if self.fear { 6 } else { 2 },
                        profile.chase_speed,
                    )
                } else {
                    (0., 0, 0.)
                };
                assert_eq!(
                    (mode, speed),
                    (tick.motion, tick.speed),
                    "mode {index}:{turn}"
                );
                assert_eq!(
                    (motion.velocity[0], motion.acceleration[0]),
                    (tick.velocity, tick.accel),
                    "velocity {index}:{turn}"
                );
                if self.allow && dx != 0. {
                    frame.enemy.position[0] += dx;
                    frame.enemy.forward = [dx.signum(), 0., 0.];
                }
                assert_eq!(
                    (frame.enemy.position[0], frame.enemy.forward[0]),
                    (tick.after, tick.forward),
                    "pose {index}:{turn}"
                );
            }
        }
    }
    fn game_data() -> StatsData {
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let ini = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        StatsData::load(&database, &ini).unwrap()
    }

    #[test]
    #[ignore = "needs PAL3_SETTLEMENT_PURSUIT and PAL3_ASSET_PATH"]
    fn native_pursuit_matches_profiles_rays_decisions_and_movement() {
        let data = game_data();
        let trace: Trace = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETTLEMENT_PURSUIT").unwrap()).unwrap(),
        )
        .unwrap();
        let profile = |id| Profile::from_role(data.combat_role(id).unwrap().pursuit);
        assert_eq!(trace.profiles.len(), 162);
        for entry in trace.profiles {
            let id = entry.id;
            assert_eq!(
                entry.flags,
                data.combat_role(id).unwrap().pursuit,
                "role {id}"
            );
            let p = profile(id);
            assert_eq!(
                [
                    p.roam_radius,
                    p.leash,
                    p.sight,
                    p.roam_speed,
                    if entry.flags[0] == 0 { 0. } else { 400. },
                    p.chase_speed,
                    800.,
                    p.return_speed,
                    800.
                ],
                entry.params,
                "profile {id}"
            );
        }
        assert_eq!(
            (
                trace.acquisition.len(),
                trace.transitions.len(),
                trace.lines.len()
            ),
            (495, 290, 576)
        );
        for (index, c) in trace
            .acquisition
            .iter()
            .chain(&trace.transitions)
            .enumerate()
        {
            c.check(profile(c.id), index);
        }
        for (index, ray) in trace.lines.into_iter().enumerate() {
            let mut cells = vec![];
            let clear = line_clear(ray.start, ray.end, |x, z| {
                cells.push([x, z]);
                Some([x, z]) != ray.blocked
            });
            assert_eq!((clear, cells), (ray.clear, ray.cells), "line {index}");
        }
        assert_eq!(trace.travel.len(), 80);
        assert_eq!(
            trace.travel.iter().map(|t| t.frames.len()).sum::<usize>(),
            861
        );
        for (index, row) in trace.travel.iter().enumerate() {
            row.check(profile(7302), index);
        }
    }

    #[test]
    fn free_actor_rolls_before_discovery_and_steers_on_that_tick() {
        let mut crt = crate::openpal3::combat::CombatRng::new(1);
        let mut motion = Motion::default();
        let mut bias = [0.; 3];
        motion.wander([0., 0., 1.], &mut bias, &mut crt);
        assert_eq!((crt.draws(), crt.state()), (3, 0x18be873a));
        assert_eq!(motion.acceleration, [41.905342, 0., 44.973526]);
        let delta = motion.integrate(0.1, 240.);
        assert_eq!([10. + delta[0], -4. + delta[2]], [10.419053, -3.5502648]);
        assert_eq!(motion.heading(), [0.6817098, 0., 0.73162264]);
    }

    /// Replay each recorded movement lifecycle. The PC pose is the next
    /// frame's input so this checks decisions independently of minor angle
    /// and steering differences in the renderer.
    #[test]
    #[ignore = "needs PAL3_SETTLEMENT_ROUTES and PAL3_ASSET_PATH"]
    fn native_motion_changes_keep_the_previous_action_until_reselected() {
        #[derive(Deserialize)]
        struct Trace {
            motion: Vec<Run>,
        }
        #[derive(Deserialize)]
        struct Run {
            role: u32,
            seed: u32,
            delta: f32,
            initial: Snapshot,
            frames: Vec<Snapshot>,
        }
        #[derive(Deserialize)]
        struct Snapshot {
            pos: [f32; 3],
            forward: [f32; 3],
            phase: u8,
            motion: u8,
            speed: f32,
            force: f32,
            rng: u32,
            args: Option<Args>,
            hit: Option<usize>,
        }
        #[derive(Deserialize)]
        struct Args {
            x: Option<f32>,
            leader: Option<f32>,
            active: Option<bool>,
            visible: Option<bool>,
            route: Option<bool>,
            paused: Option<bool>,
            fear: Option<bool>,
        }
        // This older actor probe replaces search with a two-anchor stub.
        struct Stub(bool);
        impl Routes for Stub {
            fn visible(&mut self, _: [f32; 3], _: [f32; 3]) -> bool {
                self.0
            }
            fn search(&mut self, from: [f32; 3], to: [f32; 3]) -> Vec<[f32; 3]> {
                if self.0 { vec![from, to] } else { vec![] }
            }
        }
        let trace: Trace = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETTLEMENT_ROUTES").unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(trace.motion.len(), 36);
        let data = game_data();
        for (index, run) in trace.motion.into_iter().enumerate() {
            let profile = Profile::from_role(data.combat_role(run.role).unwrap().pursuit);
            let mut state = EncounterPursuit::new(profile);
            let mut rng = CombatRng::new(run.seed);
            let mut enemy = actor(run.initial.pos, run.initial.forward);
            for (turn, tick) in run.frames.into_iter().enumerate() {
                let args = tick.args.unwrap();
                if let Some(x) = args.x {
                    enemy.position = [x, 0., 0.];
                }
                let frame = Frame {
                    // run_motion only gives the synthetic leader a position
                    // and radius. Its +14 vector starts and stays zero.
                    leader: Some(actor([args.leader.unwrap_or(110.), 0., 0.], [0.; 3])),
                    enemy,
                    paused: args.paused.unwrap_or(false),
                    fear: args.fear.unwrap_or(false),
                    ..approach(0.)
                };
                let contact = if args.active != Some(false) && args.visible != Some(false) {
                    state
                        .advance(
                            profile,
                            frame,
                            run.delta,
                            &mut rng,
                            &mut Stub(args.route.unwrap_or(true)),
                        )
                        .0
                } else {
                    None
                };
                let mode = if !state.moving {
                    0
                } else {
                    match state.movement {
                        Movement::Wander => 1,
                        Movement::Route { .. } => 2,
                        Movement::Flee => 6,
                    }
                };
                assert_eq!(
                    (
                        state.phase as u8,
                        mode,
                        state.speed,
                        state.force,
                        contact,
                        rng.state()
                    ),
                    (
                        tick.phase,
                        tick.motion,
                        tick.speed,
                        tick.force,
                        tick.hit.map(opening),
                        tick.rng
                    ),
                    "role {} sample {index}:{turn}",
                    run.role
                );
                enemy = actor(tick.pos, tick.forward);
            }
        }
    }

    #[test]
    #[ignore = "needs PAL3_SETTLEMENT_NAVIGATION and PAL3_ASSET_PATH"]
    fn native_navigation_matches_overlay_cells_and_full_wandering_frames() {
        #[derive(Deserialize)]
        struct Navigation {
            grid: Vec<(u8, Option<u8>, i32, bool, bool, bool)>,
            walks: Vec<Walk>,
        }
        #[derive(Deserialize)]
        struct Walk {
            role: u32,
            angle: f32,
            seed: u32,
            delta: f32,
            offset: f32,
            y: f32,
            allow: bool,
            discover: bool,
            frames: Vec<Sample>,
        }
        #[derive(Deserialize)]
        struct Sample {
            position: [f32; 3],
            forward: [f32; 3],
            side: [f32; 3],
            velocity: [f32; 3],
            accel: [f32; 3],
            bias: [f32; 3],
            phase: u8,
            motion: u8,
            rng: u32,
            pulls: u32,
            confined: bool,
        }
        let data = game_data();
        let trace: Navigation = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETTLEMENT_NAVIGATION").unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(trace.grid.len(), 2312);
        for (clearance, kind, parameter, pass, active, open) in trace.grid {
            let overlay = kind.filter(|_| active).map(|k| (k, parameter, pass));
            assert_eq!(
                sight_cell(clearance, overlay),
                open,
                "cell {clearance} {overlay:?}"
            );
        }
        assert_eq!(trace.walks.len(), 336);
        assert_eq!(
            trace.walks.iter().map(|x| x.frames.len()).sum::<usize>(),
            3096
        );
        for (index, walk) in trace.walks.into_iter().enumerate() {
            let profile = Profile::from_role(data.combat_role(walk.role).unwrap().pursuit);
            let moving = profile.roam_speed > 0.;
            let mut crt = crate::openpal3::combat::CombatRng::new(walk.seed);
            let mut motion = Motion::default();
            let mut bias = [0.; 3];
            let home = [10., -4.];
            let mut enemy = actor([10. + walk.offset, walk.y, -4.], map_forward(walk.angle));
            let leader = walk
                .discover
                .then(|| actor([enemy.position[0] + 75., 0., -4.], [1., 0., 0.]));
            for (turn, sample) in walk.frames.into_iter().enumerate() {
                let prev_draws = crt.draws();
                if moving {
                    motion.wander(enemy.forward, &mut bias, &mut crt);
                }
                let frame = Frame {
                    enemy,
                    leader,
                    home,
                    moving,
                    ..approach(0.)
                };
                let step = Phase::Free.step(profile, frame, || panic!("unexpected ray"));
                let confined = step.phase == Phase::Free;
                if moving && confined {
                    motion.confine(enemy.position, home, profile.roam_radius, &mut bias);
                }
                let mode = if confined { u8::from(moving) } else { 2 };
                let speed = if confined {
                    profile.roam_speed
                } else {
                    profile.chase_speed
                };
                let delta = motion.integrate(walk.delta, speed);
                if walk.allow && delta != [0.; 3] {
                    enemy.position = std::array::from_fn(|i| enemy.position[i] + delta[i]);
                    enemy.forward = motion.heading();
                }
                assert_eq!(
                    (crt.state(), crt.draws() - prev_draws),
                    (sample.rng, sample.pulls),
                    "draws {index}:{turn}"
                );
                assert_eq!(
                    (step.phase as u8, mode, confined),
                    (sample.phase, sample.motion, sample.confined),
                    "mode {index}:{turn}"
                );
                assert_eq!(bias, sample.bias, "bias {index}:{turn}");
                assert_eq!(
                    motion.acceleration, sample.accel,
                    "acceleration {index}:{turn}"
                );
                assert_eq!(motion.velocity, sample.velocity, "velocity {index}:{turn}");
                assert_eq!(enemy.position, sample.position, "position {index}:{turn}");
                assert_eq!(enemy.forward, sample.forward, "heading {index}:{turn}");
                let side = unit([-enemy.forward[2], 0., enemy.forward[0]]);
                assert_eq!(side, sample.side, "side {index}:{turn}");
            }
        }
    }
}
