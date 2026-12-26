use anyhow::{Result, bail};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::Vec3,
};

use crate::openpal3::{comdef::IRoleController, scene::RoleController};

use super::actor_animation::ActorAnimation;

#[derive(Debug, Clone, Copy)]
pub struct TravelSound {
    pub name: &'static str,
    pub looping: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct TravelStep {
    pub position: Vec3,
    pub yaw_degrees: Option<f32>,
    pub finished: bool,
    pub start_animation: bool,
    pub start_sound: Option<TravelSound>,
    pub stop_sound: Option<&'static str>,
    pub footstep_volume: Option<f32>,
}

impl TravelStep {
    pub fn play_audio(
        &self,
        state: &mut crate::openpal3::states::global_state::GlobalState,
    ) -> std::io::Result<()> {
        if let Some(sound) = self.start_sound {
            state.play_combat_sound_with_looping(sound.name, sound.looping)?;
        }
        if let Some(name) = self.stop_sound {
            state.stop_combat_sound(name);
        }
        // footstep_volume belongs to the actor's separate walking/weapon
        // voices; applying it to we011/we011b would mute the wrong sound.
        Ok(())
    }
}

pub(super) fn length(vector: Vec3) -> f64 {
    (f64::from(vector.x).powi(2) + f64::from(vector.y).powi(2) + f64::from(vector.z).powi(2)).sqrt()
}

pub(super) fn normalize(vector: Vec3) -> Vec3 {
    let length = length(vector);
    if length < f64::from(0.005f32) {
        // Original gbVec3D::Normalize returns UP for a degenerate vector.
        return Vec3::new(0., 1., 0.);
    }
    Vec3::new(
        (f64::from(vector.x) / length) as f32,
        (f64::from(vector.y) / length) as f32,
        (f64::from(vector.z) / length) as f32,
    )
}

pub(super) fn finite(vector: Vec3) -> bool {
    vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite()
}

pub(super) fn reflected(vector: Vec3) -> Vec3 {
    Vec3::new(-vector.x, vector.y, -vector.z)
}

pub(super) fn heading(direction: Vec3) -> f32 {
    let angle = f64::from(direction.z).acos();
    let angle = if direction.x < 0. {
        f64::from(std::f32::consts::TAU) - angle
    } else {
        angle
    };
    (angle * f64::from(57.295780181884766f32)) as f32
}

// 0x50e360 stores the angle in radians in a float before converting to
// degrees. The angle for the later 0x50e0d0 instead comes from 0x50a5d0.
fn stored_heading(direction: Vec3) -> f32 {
    let angle = direction.z.acos();
    let angle = if direction.x < 0. {
        std::f32::consts::TAU - angle
    } else {
        angle
    };
    angle * 57.295780181884766f32
}

pub(super) fn spin_facings(source: Vec3, destination: Vec3) -> (f32, f32) {
    let remaining = reflected(Vec3::sub(&destination, &source));
    let direction = normalize(remaining);
    let after = if length(remaining) > 0. {
        heading(direction)
    } else {
        0.
    };
    (stored_heading(direction), after)
}

fn actor_yaw(entity: &ComRc<IEntity>) -> f32 {
    let transform = entity.transform();
    let transform = transform.borrow();
    transform.matrix()[0][2]
        .atan2(transform.matrix()[2][2])
        .to_degrees()
}

/// Single-target branch of native 0x503020: target rest position, source
/// current position, and the two contact radii from native 0x50a520.
pub fn attack_contact_point(
    source: Vec3,
    target_rest: Vec3,
    source_radius: f32,
    target_radius: f32,
    doubled: bool,
) -> Result<Vec3> {
    let clearance = f64::from(source_radius) + f64::from(target_radius);
    approach_offset(source, target_rest, clearance, doubled, false)
}

/// 0x503101. The direct (+0xc) and group (+0x1d) branches have different
/// spacing rules, even for a group with only one captured member.
pub(super) fn group_contact_point(
    source: Vec3,
    first: Vec3,
    second: Option<Vec3>,
    source_radius: f32,
    target_radius: f32,
    spear: bool,
) -> Result<Vec3> {
    if let Some(other) = second {
        let middle = Vec3::scalar_mul(0.5, &Vec3::add(&first, &other));
        return approach_offset(source, middle, 40., false, true);
    }
    let clearance =
        f64::from(source_radius) + f64::from(target_radius) + if spear { 80. } else { 0. };
    approach_offset(source, first, clearance, false, false)
}

fn approach_offset(
    source: Vec3,
    target_rest: Vec3,
    clearance: f64,
    doubled: bool,
    midpoint: bool,
) -> Result<Vec3> {
    if !finite(source) || !finite(target_rest) || !clearance.is_finite() {
        bail!("Invalid attack contact geometry");
    }
    let direction = normalize(Vec3::sub(&source, &target_rest));
    let offset: [f32; 3] = [direction.x, direction.y, direction.z].map(|value| {
        let offset = (f64::from(value) * clearance) as f32;
        if doubled { offset + offset } else { offset }
    });
    let result = Vec3::new(
        target_rest.x + offset[0],
        target_rest.y + offset[1],
        // 0x5032a0 FST preserves the wide Z product for the final FADD.
        if midpoint {
            (f64::from(target_rest.z) + f64::from(direction.z) * clearance) as f32
        } else {
            target_rest.z + offset[2]
        },
    );
    if !finite(result) {
        bail!("Invalid attack contact point");
    }
    Ok(result)
}

/// Standard native 0x50bcd0 travel, shared by approach and return tasks.
/// Other party/monster travel callbacks must not be substituted with this.
pub struct StandardTravel {
    slot: usize,
    speed: f32,
    departing: bool,
    position: Vec3,
    destination: Vec3,
    velocity: Option<Vec3>,
    yaw: Option<f32>,
    initialized: bool,
    finished: bool,
}

impl StandardTravel {
    pub fn new(slot: usize, position: Vec3, destination: Vec3) -> Result<Self> {
        if slot >= 11 || !finite(position) || !finite(destination) {
            bail!("Invalid standard travel actor or coordinates");
        }
        Ok(Self {
            slot,
            speed: 380.,
            departing: false,
            position: reflected(position),
            destination: reflected(destination),
            velocity: None,
            yaw: None,
            initialized: false,
            finished: false,
        })
    }

    fn sound(&self) -> Option<&'static str> {
        match self.slot {
            0 => Some("we011"),
            4 => Some("we011b"),
            _ => None,
        }
    }

    fn needs_animation(&self) -> bool {
        !self.initialized
            && (self.departing || length(Vec3::sub(&self.destination, &self.position)) >= 2.)
    }

    pub fn advance(&mut self, delta_sec: f64, enabled: bool) -> Result<TravelStep> {
        if !delta_sec.is_finite() || delta_sec < 0. {
            bail!("Invalid standard travel delta");
        }
        let mut step = TravelStep {
            position: reflected(self.position),
            yaw_degrees: self.yaw,
            finished: self.finished,
            start_animation: false,
            start_sound: None,
            stop_sound: None,
            footstep_volume: None,
        };
        if self.finished {
            return Ok(step);
        }
        if !self.initialized {
            self.initialized = true;
            let remaining = Vec3::sub(&self.destination, &self.position);
            if !self.departing && length(remaining) < 2. {
                self.position = self.destination;
                self.finished = true;
                step.position = reflected(self.position);
                step.finished = true;
                return Ok(step);
            }
            let direction = normalize(remaining);
            self.velocity = Some(Vec3::new(
                direction.x * self.speed,
                direction.y * self.speed,
                direction.z * self.speed,
            ));
            self.yaw = Some(if self.departing {
                stored_heading(direction)
            } else {
                heading(direction)
            });
            step.start_animation = true;
            step.footstep_volume = (self.slot < 5).then_some(0.01);
            step.start_sound = self.sound().map(|name| TravelSound {
                name,
                // Native 0x53e2e0 forwards an AIL loop count: zero repeats,
                // one plays once. The far rest-position branch requests one.
                looping: !(self.destination.x < -700. && self.destination.z < -700.),
            });
        }
        let velocity = self.velocity.unwrap();
        // Native X/Y steps are stored as f32 before addition; Z stays in x87.
        let dx = (f64::from(velocity.x) * delta_sec) as f32;
        let dy = (f64::from(velocity.y) * delta_sec) as f32;
        let position = Vec3::new(
            self.position.x + dx,
            self.position.y + dy,
            (f64::from(self.position.z) + f64::from(velocity.z) * delta_sec) as f32,
        );
        if !finite(position) {
            bail!("Invalid standard travel step");
        }
        self.position = position;
        let remaining = Vec3::sub(&self.destination, &self.position);
        // 0x50f590 tests angular overshoot alone. At exactly +800,+800
        // the native fallback vector points up, so this task stays live.
        let close = !self.departing && length(remaining) < 2.;
        // Original compares degree-valued headings with this radian-valued
        // constant. Preserve the native threshold rather than correcting it.
        let overshot = !close
            && (f64::from(heading(normalize(remaining))) - f64::from(self.yaw.unwrap())).abs()
                >= f64::from(std::f32::consts::FRAC_PI_2);
        if close || overshot {
            self.position = self.destination;
            self.finished = true;
        } else if !enabled {
            // Native present/enabled predicate, not an HP or distance test.
            self.finished = true;
        }
        if self.finished {
            step.stop_sound = self.sound();
        }
        step.position = reflected(self.position);
        step.yaw_degrees = self.yaw;
        step.finished = self.finished;
        Ok(step)
    }
}

/// Native 0x50cde0 for slot 1 and slot 3 skill return. Slot 3 physical
/// attacks use 0x50d440 with independent body and trajectory headings.
struct FlightTravel {
    sound: &'static str,
    spin_yaw: Option<f32>,
    position: Vec3,
    destination: Vec3,
    velocity: Option<Vec3>,
    yaw: Option<f32>,
    moving: bool,
    finished: bool,
}

impl FlightTravel {
    fn new(slot: usize, position: Vec3, destination: Vec3) -> Result<Self> {
        if !finite(position) || !finite(destination) {
            bail!("Invalid flight coordinates");
        }
        Ok(Self {
            sound: match slot {
                1 => "we012",
                // Name inferred from the sound bank. The captured code
                // references 0x5dbed4 outside the recorded string window.
                3 => "we013",
                _ => bail!("Unsupported flight actor"),
            },
            spin_yaw: None,
            position: reflected(position),
            destination: reflected(destination),
            velocity: None,
            yaw: None,
            moving: false,
            finished: false,
        })
    }

    fn needs_animation(&self) -> bool {
        self.velocity.is_none() && length(Vec3::sub(&self.destination, &self.position)) >= 2.
    }

    fn advance(
        &mut self,
        delta_sec: f64,
        enabled: bool,
        event: Option<&str>,
        animation_finished: bool,
    ) -> Result<TravelStep> {
        if !delta_sec.is_finite() || delta_sec < 0. {
            bail!("Invalid flight delta");
        }
        let mut step = TravelStep {
            position: reflected(self.position),
            yaw_degrees: self.spin_yaw.or(self.yaw),
            finished: self.finished,
            start_animation: false,
            start_sound: None,
            stop_sound: None,
            footstep_volume: None,
        };
        if self.finished {
            return Ok(step);
        }
        if self.velocity.is_none() {
            let remaining = Vec3::sub(&self.destination, &self.position);
            let distance = length(remaining) as f32;
            if distance < 2. {
                self.position = self.destination;
                self.finished = true;
                step.position = reflected(self.position);
                step.finished = true;
                return Ok(step);
            }
            let direction = normalize(remaining);
            self.yaw = Some(if self.spin_yaw.is_some() {
                stored_heading(direction)
            } else {
                heading(direction)
            });
            self.velocity = Some(Vec3::new(
                (f64::from(direction.x) * (f64::from(distance) * 2.)) as f32,
                (f64::from(direction.y) * (f64::from(distance) * 2.)) as f32,
                (f64::from(direction.z) * (f64::from(distance) * 2.)) as f32,
            ));
            step.start_animation = true;
            step.start_sound = Some(TravelSound {
                name: self.sound,
                looping: false,
            });
            step.footstep_volume = Some(if self.spin_yaw.is_some() { 0.4 } else { 0.01 });
        }
        let remaining = Vec3::sub(&self.destination, &self.position);
        if event == Some("flyup") {
            self.moving = true;
        }
        if self.moving && length(remaining) > 2. {
            let velocity = self.velocity.unwrap();
            let dx = (f64::from(velocity.x) * delta_sec) as f32;
            let dy = (f64::from(velocity.y) * delta_sec) as f32;
            self.position = Vec3::new(
                self.position.x + dx,
                self.position.y + dy,
                (f64::from(self.position.z) + f64::from(velocity.z) * delta_sec) as f32,
            );
            if !finite(self.position) {
                bail!("Invalid flight step");
            }
            if let Some(yaw) = &mut self.spin_yaw {
                *yaw = (f64::from(*yaw) + 720. * delta_sec) as f32;
                if !yaw.is_finite() {
                    bail!("Invalid spin angle");
                }
            }
        }
        if event == Some("flydown") && length(remaining) <= 2. {
            self.moving = false;
        }
        let direction = normalize(remaining);
        if (f64::from(heading(direction)) - f64::from(self.yaw.unwrap())).abs()
            >= f64::from(std::f32::consts::FRAC_PI_2)
        {
            self.position = self.destination;
            self.moving = false;
        }
        if animation_finished || event == Some("over") {
            self.position = self.destination;
            self.finished = true;
        } else if !enabled {
            self.finished = true;
        }
        if self.finished {
            step.stop_sound = Some(self.sound);
        }
        step.position = reflected(self.position);
        step.yaw_degrees = self.spin_yaw.or(self.yaw);
        step.finished = self.finished;
        Ok(step)
    }
}

enum TravelMotion {
    Standard(StandardTravel),
    Flight(FlightTravel),
}

impl TravelMotion {
    fn new(
        slot: usize,
        position: Vec3,
        destination: Vec3,
        spin_yaw: Option<f32>,
        enemy_role: Option<u32>,
    ) -> Result<Self> {
        Ok(if matches!(slot, 1 | 3) {
            let mut flight = FlightTravel::new(slot, position, destination)?;
            flight.spin_yaw = spin_yaw;
            Self::Flight(flight)
        } else {
            let mut walk = StandardTravel::new(slot, position, destination)?;
            // 0x4fe981 and 0x4ff0c7 use 0x50c320, whose scalar multiplier
            // at 0x56ffd0 is 570 on both approach and return.
            if slot >= 5 && matches!(enemy_role, Some(738 | 739)) {
                walk.speed = 570.;
            }
            Self::Standard(walk)
        })
    }

    fn needs_animation(&self) -> bool {
        match self {
            Self::Standard(motion) => motion.needs_animation(),
            Self::Flight(motion) => motion.needs_animation(),
        }
    }

    fn arrived(&self) -> bool {
        let (finished, position, destination) = match self {
            Self::Standard(motion) => (motion.finished, motion.position, motion.destination),
            Self::Flight(motion) => (motion.finished, motion.position, motion.destination),
        };
        finished && length(Vec3::sub(&position, &destination)) == 0.
    }
}

pub struct ActorTravel {
    slot: usize,
    enemy_role: Option<u32>,
    destination: Vec3,
    entity: ComRc<IEntity>,
    controller: ComRc<IRoleController>,
    playback_id: u64,
    animation: Option<ActorAnimation>,
    clip: &'static str,
    motion: TravelMotion,
}

impl ActorTravel {
    pub fn new(
        entity: ComRc<IEntity>,
        slot: usize,
        enemy_role: Option<u32>,
        destination: Vec3,
    ) -> Result<Self> {
        let clip = match slot {
            0..=4 => "z03",
            5..=10 if enemy_role.is_some() => "z3",
            _ => bail!("Unsupported actor travel callback"),
        };
        Self::with_clip(entity, slot, destination, clip, slot == 3, enemy_role)
    }

    /// Group 21 uses the opposite destination and 0x50f590's angular
    /// completion test even for the final two units of movement.
    pub(super) fn for_departure(entity: ComRc<IEntity>, slot: usize) -> Result<Self> {
        if !(5..=10).contains(&slot) {
            bail!("Invalid enemy departure slot");
        }
        let destination = reflected(Vec3::new(800., 0., 800.));
        let mut travel = Self::with_clip(entity, slot, destination, "z3", false, None)?;
        if let TravelMotion::Standard(walk) = &mut travel.motion {
            walk.departing = true;
        }
        Ok(travel)
    }

    /// 0x500d50 queues 0x50bcd0 even for flying party members. The
    /// destination is an absolute native coordinate, reflected exactly once.
    pub(super) fn for_escape(entity: ComRc<IEntity>, slot: usize) -> Result<Self> {
        if slot >= 5 {
            bail!("Invalid player escape slot");
        }
        let destination = reflected(Vec3::new(-800., 0., -800.));
        let mut result = Self::with_clip(entity, slot, destination, "z03", false, None)?;
        result.motion = TravelMotion::Standard(StandardTravel::new(
            slot,
            result.entity.transform().borrow().position(),
            destination,
        )?);
        Ok(result)
    }

    /// The skill callbacks at 0x4ff840/0x4ffcb0 route slot 3 to 0x50cde0.
    /// The physical attack uses the distinct spinning 0x50d440 callback.
    pub(super) fn for_skill(
        entity: ComRc<IEntity>,
        slot: usize,
        destination: Vec3,
    ) -> Result<Self> {
        let clip = match slot {
            0 | 1 | 3 | 4 => "z03",
            // Revival group 9 uses 0x50bcd0 for every enemy, independently
            // of the role-specific melee approach and return callback.
            5..=10 => "z3",
            _ => bail!("Unsupported skill movement callback"),
        };
        Self::with_clip(entity, slot, destination, clip, false, None)
    }

    fn with_clip(
        entity: ComRc<IEntity>,
        slot: usize,
        destination: Vec3,
        clip: &'static str,
        spin: bool,
        enemy_role: Option<u32>,
    ) -> Result<Self> {
        let controller = RoleController::get_role_controller(entity.clone())
            .ok_or_else(|| anyhow::anyhow!("Missing travel role controller"))?;
        let role = controller.inner::<RoleController>();
        if !role.is_active() || role.auto_play_idle() {
            bail!("Travel requires a battle-owned active role");
        }
        let position = entity.transform().borrow().position();
        let motion = TravelMotion::new(
            slot,
            position,
            destination,
            spin.then(|| actor_yaw(&entity)),
            enemy_role,
        )?;
        let playback_id = role.playback_id();
        Ok(Self {
            slot,
            enemy_role,
            destination,
            entity,
            controller,
            playback_id,
            animation: None,
            clip,
            motion,
        })
    }

    pub fn advance(&mut self, delta_sec: f64, enabled: bool) -> Result<TravelStep> {
        if !delta_sec.is_finite() || delta_sec < 0. {
            bail!("Invalid actor travel delta");
        }
        let role = self.controller.inner::<RoleController>();
        let animation_step = if let Some(animation) = &mut self.animation {
            Some(
                animation
                    .poll()
                    .map_err(|error| anyhow::anyhow!("Invalidated travel: {error:?}"))?,
            )
        } else if !role.is_active() || role.playback_id() != self.playback_id {
            bail!("Invalidated travel source");
        } else {
            None
        };
        if self.motion.needs_animation() {
            self.animation = Some(
                // 0x50cde0 and 0x50d440 request a loop through 0x50a210.
                // Without the battle clock, the scene only signals the
                // first OVER via Finished on a single play.
                if matches!(self.motion, TravelMotion::Flight(_))
                    && !super::actor_animation::BattlePlayback::driven(role)
                {
                    ActorAnimation::start(self.controller.clone(), self.clip)
                } else {
                    ActorAnimation::start_loop(self.controller.clone(), self.clip)
                }
                .map_err(|error| anyhow::anyhow!("Cannot start travel animation: {error:?}"))?,
            );
        }
        let step = match &mut self.motion {
            TravelMotion::Standard(motion) => motion.advance(delta_sec, enabled)?,
            TravelMotion::Flight(motion) => {
                // 50cde0 handles markers and integrates this frame (50d216)
                // before checking +242 via 4ed010 at 50d3a1. The zero-time
                // setup and marker passes must not consume that final tick.
                let mut step = motion.advance(0., true, None, false)?;
                if let Some(animation) = &animation_step {
                    for event in &animation.events {
                        let event_step = motion.advance(0., true, Some(&event.name), false)?;
                        step.stop_sound = step.stop_sound.or(event_step.stop_sound);
                    }
                }
                let next = motion.advance(
                    delta_sec,
                    enabled,
                    None,
                    animation_step.is_some_and(|animation| animation.finished),
                )?;
                step.position = next.position;
                step.yaw_degrees = next.yaw_degrees;
                step.finished = next.finished;
                step.stop_sound = step.stop_sound.or(next.stop_sound);
                step
            }
        };
        let transform = self.entity.transform();
        let mut transform = transform.borrow_mut();
        if let Some(yaw) = step.yaw_degrees {
            apply_heading(&mut transform, yaw);
        }
        transform.set_position(&step.position);
        Ok(step)
    }

    pub(super) fn adopt_effect_clip(&mut self) -> Result<()> {
        self.playback_id = self.controller.inner::<RoleController>().playback_id();
        if let Some(animation) = &mut self.animation {
            animation.adopt_effect_clip()?;
        }
        Ok(())
    }

    pub(crate) fn reinitialize(&mut self) -> Result<()> {
        let role = self.controller.inner::<RoleController>();
        if !role.is_active() || role.auto_play_idle() {
            bail!("Invalidated travel reinitialization");
        }
        self.animation = None;
        let spin_yaw = match &self.motion {
            TravelMotion::Flight(flight) if flight.spin_yaw.is_some() => Some(actor_yaw(&self.entity)),
            _ => None,
        };
        let position = self.entity.transform().borrow().position();
        self.motion = if let TravelMotion::Standard(original) = &self.motion {
            let mut walk = StandardTravel::new(self.slot, position, self.destination)?;
            walk.departing = original.departing;
            walk.speed = original.speed;
            TravelMotion::Standard(walk)
        } else {
            TravelMotion::new(
                self.slot,
                position,
                self.destination,
                spin_yaw,
                self.enemy_role,
            )?
        };
        self.playback_id = role.playback_id();
        Ok(())
    }

    /// Native 0x50e0d0 restores the captured rest yaw and selected idle pose.
    /// The return-facing task finishes immediately; the idle loop need not end.
    pub fn restore_rest_pose(
        &mut self,
        yaw_degrees: f32,
        clip: &'static str,
    ) -> Result<ActorAnimation> {
        if !self.motion.arrived() || !yaw_degrees.is_finite() {
            bail!("Cannot restore rest pose before arrival");
        }
        if let Some(animation) = &mut self.animation {
            animation
                .poll()
                .map_err(|error| anyhow::anyhow!("Invalidated return: {error:?}"))?;
        } else {
            let role = self.controller.inner::<RoleController>();
            if !role.is_active() || role.playback_id() != self.playback_id {
                bail!("Invalidated return source");
            }
        }
        let animation = ActorAnimation::start_loop(self.controller.clone(), clip)
            .map_err(|error| anyhow::anyhow!("Cannot restore rest animation: {error:?}"))?;
        let transform = self.entity.transform();
        apply_heading(&mut transform.borrow_mut(), yaw_degrees);
        Ok(animation)
    }
}

pub(super) fn apply_heading(transform: &mut radiance::math::Transform, yaw_degrees: f32) {
    let current = transform.matrix()[0][2].atan2(transform.matrix()[2][2]);
    let difference = (yaw_degrees.to_radians() - current + std::f32::consts::PI)
        .rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    let position = transform.position();
    transform
        .rotate_axis_angle(&Vec3::UP, difference)
        .set_position(&position);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_spin_separates_body_yaw_from_trajectory_and_skill_return() {
        let start = Vec3::new(0., 0., 0.);
        let destination = Vec3::new(-264., 0., -352.);
        let (before, after) = spin_facings(start, destination);
        assert!((before - 36.869896).abs() < 0.0001);
        assert!((after - 36.869896).abs() < 0.0001);
        let (zero_before, zero_after) = spin_facings(start, start);
        assert_eq!((zero_before, zero_after), (90., 0.));
        let mut physical = FlightTravel::new(3, start, destination).unwrap();
        physical.spin_yaw = Some(before);
        let mut skill = FlightTravel::new(3, start, destination).unwrap();
        for (flight, blade) in [(&mut physical, 0.4), (&mut skill, 0.01)] {
            let step = flight.advance(0.125, true, None, false).unwrap();
            assert_eq!(step.start_sound.unwrap().name, "we013");
            assert_eq!(step.footstep_volume, Some(blade));
            assert_eq!(step.position.x, 0.);
        }
        let spin = physical.advance(0.125, true, Some("flyup"), false).unwrap();
        let straight = skill.advance(0.125, true, Some("flyup"), false).unwrap();
        assert_eq!(spin.position.x, -66.);
        assert_eq!(straight.position.x, -66.);
        assert!((spin.yaw_degrees.unwrap() - straight.yaw_degrees.unwrap() - 90.).abs() < 0.0001);
        let interrupted = physical.advance(0.125, false, None, false).unwrap();
        assert_eq!(interrupted.position.x, -132.);
        assert!(interrupted.finished);
        assert_eq!(interrupted.stop_sound, Some("we013"));
    }

    #[test]
    #[ignore = "requires PAL3_MOTION_ORACLE from tools/pal3_party_motion.py"]
    fn pc_party_motion_frames_match_x86() {
        use crate::openpal3::combat::blink_travel::{BlinkAlpha, BlinkTravel};
        use serde_json::{Value, json};

        let oracle: Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MOTION_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let vector = |v: &Value| {
            reflected(Vec3::new(
                v[0].as_f64().unwrap() as f32,
                v[1].as_f64().unwrap() as f32,
                v[2].as_f64().unwrap() as f32,
            ))
        };
        let address = |name: &str| match name {
            "we011" => "0x5dbebc",
            "we011b" => "0x5dbeb4",
            "we012" => "0x5dbedc",
            "we013" => "0x5dbed4",
            "we014" => "0x5dbecc",
            _ => panic!("Unknown travel cue {name}"),
        };
        let mut count = 0;
        let mut frames = 0;
        for case in ["skills", "physical", "long_kui", "special"]
            .iter()
            .flat_map(|&key| oracle[key].as_array().unwrap())
        {
            let role = case["role"].as_u64().map(|id| id as u32);
            for leg in [&case["approach"], &case["follow"], &case["home"]] {
                if leg.is_null() {
                    continue;
                }
                count += 1;
                let start = vector(&leg["start"]);
                let destination = vector(&leg["destination"]);
                let slot = leg["slot"].as_u64().unwrap() as usize;
                let yaw = leg["yaw"].as_f64().unwrap() as f32;
                let hidden = leg["hidden"].as_bool().unwrap();
                let mut alpha = leg["alpha"].as_f64().unwrap() as f32;
                let blink = leg["callback"] == "0x50c970";
                let spin = (leg["callback"] == "0x50d440").then_some(yaw);
                let mut travel = TravelMotion::new(slot, start, destination, spin, role).unwrap();
                let mut fade = BlinkTravel::new(
                    slot,
                    start,
                    destination,
                    super::super::arena::rest_yaw(slot),
                )
                .unwrap();
                for frame in leg["frames"].as_array().unwrap() {
                    frames += 1;
                    let delta = frame["delta"].as_f64().unwrap();
                    let enabled = frame["enabled"].as_bool().unwrap();
                    let mut particles = vec![];
                    let step = if blink {
                        let step = fade.advance(delta, enabled, alpha, hidden).unwrap();
                        alpha = match step.alpha {
                            BlinkAlpha::Opaque => 1.,
                            BlinkAlpha::Translucent(value) => value,
                        };
                        if let Some((id, pos)) = step.particle {
                            let p = reflected(pos);
                            particles.push(json!([id, [p.x, p.y, p.z]]));
                        }
                        step.travel
                    } else {
                        match &mut travel {
                            TravelMotion::Standard(t) => t.advance(delta, enabled).unwrap(),
                            TravelMotion::Flight(t) => {
                                let step = t
                                    .advance(delta, enabled, frame["event"].as_str(), false)
                                    .unwrap();
                                assert_eq!(t.moving, frame["moving"].as_bool().unwrap(), "{frame}");
                                step
                            }
                        }
                    };
                    let expected = vector(&frame["position"]);
                    for (got, value) in [
                        (step.position.x, expected.x),
                        (step.position.y, expected.y),
                        (step.position.z, expected.z),
                        (
                            step.yaw_degrees.unwrap_or(yaw),
                            frame["yaw"].as_f64().unwrap() as f32,
                        ),
                    ] {
                        assert!((got - value).abs() < 0.0002, "{got} != {value}: {frame}");
                    }
                    assert_eq!(alpha, frame["alpha"].as_f64().unwrap() as f32, "{frame}");
                    assert_eq!(step.finished, frame["done"].as_bool().unwrap(), "{frame}");
                    assert_eq!(Value::Array(particles), frame["particles"], "{frame}");
                    let blade = frame["blade"].as_array().unwrap();
                    assert_eq!(step.start_animation, !blade.is_empty(), "{frame}");
                    // 0x50aa60 returns before touching equipment for enemies.
                    let requested = blade.first().map(|v| v.as_f64().unwrap() as f32);
                    assert_eq!(step.footstep_volume, requested.filter(|_| slot < 5));
                    if step.start_animation {
                        assert_eq!(
                            frame["motion"],
                            if blink {
                                32
                            } else if slot >= 5 {
                                52
                            } else {
                                31
                            }
                        );
                    }
                    let mut audio = vec![];
                    if let Some(sound) = step.start_sound {
                        audio.push(json!([address(sound.name), u8::from(!sound.looping)]));
                    }
                    if let Some(name) = step.stop_sound {
                        audio.push(json!([address(name), null]));
                    }
                    assert_eq!(Value::Array(audio), frame["audio"], "{frame}");
                }
            }
        }
        assert_eq!((count, frames), (236, 2525));
    }

    #[test]
    fn native_travel_loop_counts_are_not_looping_booleans() {
        for slot in [0, 4] {
            for (destination, looping) in [
                (Vec3::new(100., 0., 0.), true),
                (Vec3::new(900., 0., 900.), false),
                (Vec3::new(700., 0., 900.), true),
            ] {
                let mut travel =
                    StandardTravel::new(slot, Vec3::new(0., 0., 0.), destination).unwrap();
                let step = travel.advance(0., true).unwrap();
                assert_eq!(step.start_sound.unwrap().looping, looping);
            }
        }
        let mut travel =
            FlightTravel::new(1, Vec3::new(0., 0., 0.), Vec3::new(100., 0., 0.)).unwrap();
        assert!(
            !travel
                .advance(0., true, None, false)
                .unwrap()
                .start_sound
                .unwrap()
                .looping
        );
    }

    #[test]
    fn xue_jian_travel_waits_for_flyup_and_completes_only_at_the_authored_end() {
        let mut travel =
            FlightTravel::new(1, Vec3::new(0., 0., 0.), Vec3::new(100., 0., 0.)).unwrap();
        let waiting = travel.advance(1., true, None, false).unwrap();
        assert_eq!(waiting.position.x, 0.);
        assert!(!waiting.finished);
        assert_eq!(waiting.start_sound.unwrap().name, "we012");
        let flying = travel.advance(0.5, true, Some("flyup"), false).unwrap();
        assert_eq!(flying.position.x, 100.);
        assert!(!flying.finished);
        let landed = travel.advance(1., true, Some("flydown"), false).unwrap();
        assert_eq!(landed.position.x, 100.);
        assert!(!landed.finished);
        assert!(!travel.moving);
        let finished = travel.advance(0., true, None, true).unwrap();
        assert!(finished.finished);
        assert_eq!(finished.stop_sound, Some("we012"));

        let mut disabled =
            FlightTravel::new(1, Vec3::new(0., 0., 0.), Vec3::new(100., 0., 0.)).unwrap();
        disabled.advance(0., true, None, false).unwrap();
        let stopped = disabled.advance(0.1, false, Some("flyup"), false).unwrap();
        assert!(stopped.finished);
        assert_eq!(stopped.position.x, 20.);
        assert_eq!(stopped.stop_sound, Some("we012"));
    }

    #[test]
    #[ignore = "requires PAL3_XUE_TRAVEL_ORACLE from the original executable"]
    fn xue_jian_travel_matches_native_marker_position_and_audio_frames() {
        let data: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_XUE_TRAVEL_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in data["cases"].as_array().unwrap() {
            let vector = |key: &str| {
                reflected(Vec3::new(
                    case[key][0].as_f64().unwrap() as f32,
                    case[key][1].as_f64().unwrap() as f32,
                    case[key][2].as_f64().unwrap() as f32,
                ))
            };
            let mut travel = FlightTravel::new(1, vector("start"), vector("target")).unwrap();
            for frame in case["frames"].as_array().unwrap() {
                let step = travel
                    .advance(
                        frame["delta"].as_f64().unwrap(),
                        frame["enabled"].as_bool().unwrap(),
                        frame["event"].as_str(),
                        false,
                    )
                    .unwrap();
                assert_eq!(step.finished, frame["done"].as_bool().unwrap(), "{frame}");
                assert_eq!(travel.moving, frame["moving"].as_bool().unwrap(), "{frame}");
                let position = reflected(step.position);
                for (i, value) in [position.x, position.y, position.z].into_iter().enumerate() {
                    let expected = frame["position"][i].as_f64().unwrap() as f32;
                    assert!(
                        (value - expected).abs() < 0.0002,
                        "{frame}: {value} != {expected}"
                    );
                }
                assert!(
                    (step.yaw_degrees.unwrap_or(0.) - frame["yaw"].as_f64().unwrap() as f32).abs()
                        < 0.0002,
                    "{frame}"
                );
                let mut events = vec![];
                if step.start_animation {
                    events.push(serde_json::json!(["animation", 31]));
                }
                if let Some(volume) = step.footstep_volume {
                    events.push(serde_json::json!(["footstep", f64::from(volume)]));
                }
                if let Some(sound) = step.start_sound {
                    events.push(serde_json::json!([
                        "play",
                        sound.name,
                        u8::from(!sound.looping)
                    ]));
                }
                if let Some(sound) = step.stop_sound {
                    events.push(serde_json::json!(["stop", sound]));
                }
                assert_eq!(serde_json::Value::Array(events), frame["events"], "{frame}");
            }
        }
    }

    #[test]
    fn movement_closes_on_native_distance_or_overshoot_and_does_not_teleport_disabled_sources() {
        let source = Vec3::new(0., 0., 0.);
        let destination = Vec3::new(100., 0., 0.);
        let mut travel = StandardTravel::new(0, source, destination).unwrap();
        let first = travel.advance(0., true).unwrap();
        assert!(first.start_animation && !first.finished);
        assert_eq!(first.footstep_volume, Some(0.01));
        let step = travel.advance(1., true).unwrap();
        assert!(step.finished);
        assert_eq!(step.position.x, 100.);
        assert_eq!(step.stop_sound, Some("we011"));
        let held = travel.advance(1., true).unwrap();
        assert_eq!(held.position.x, step.position.x);
        assert!(held.start_sound.is_none() && held.stop_sound.is_none());

        let mut disabled = StandardTravel::new(5, source, destination).unwrap();
        let step = disabled.advance(0.1, false).unwrap();
        assert!(step.finished);
        assert_eq!(step.position.x, 38.);
        assert!(step.stop_sound.is_none());
        let mut close = StandardTravel::new(0, source, Vec3::new(1., 0., 0.)).unwrap();
        let step = close.advance(0., false).unwrap();
        assert!(step.finished && !step.start_animation);
        assert_eq!(step.position.x, 1.);
        assert!(step.start_sound.is_none());
    }

    #[test]
    fn contact_point_uses_target_rest_position_and_native_degenerate_direction() {
        let target = Vec3::new(100., 0., 0.);
        let point = attack_contact_point(Vec3::new(0., 0., 0.), target, 10., 20., false).unwrap();
        assert_eq!((point.x, point.y, point.z), (70., 0., 0.));
        let doubled = attack_contact_point(Vec3::new(0., 0., 0.), target, 10., 20., true).unwrap();
        assert_eq!(doubled.x, 40.);
        let coincident = attack_contact_point(target, target, 10., 20., false).unwrap();
        assert_eq!((coincident.x, coincident.y, coincident.z), (100., 30., 0.));
        assert!(attack_contact_point(target, target, f32::NAN, 20., false).is_err());
    }

    #[test]
    #[ignore = "requires PAL3_TRAVEL_ORACLE from original executable"]
    fn standard_travel_matches_native_position_yaw_animation_and_audio_frames() {
        let data: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_TRAVEL_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let mut count = 0;
        for case in data["cases"].as_array().unwrap() {
            let vec = |key: &str| {
                reflected(Vec3::new(
                    case[key][0].as_f64().unwrap() as f32,
                    case[key][1].as_f64().unwrap() as f32,
                    case[key][2].as_f64().unwrap() as f32,
                ))
            };
            let slot = case["slot"].as_u64().unwrap() as usize;
            let mut travel = StandardTravel::new(slot, vec("start"), vec("target")).unwrap();
            for frame in case["frames"].as_array().unwrap() {
                let step = travel
                    .advance(
                        frame["delta"].as_f64().unwrap(),
                        frame["enabled"].as_bool().unwrap(),
                    )
                    .unwrap();
                assert_eq!(
                    step.finished,
                    frame["done"].as_bool().unwrap(),
                    "frame {count}"
                );
                let position = reflected(step.position);
                for (i, value) in [position.x, position.y, position.z].into_iter().enumerate() {
                    let expected = frame["position"][i].as_f64().unwrap() as f32;
                    assert!(
                        (value - expected).abs() < 0.0002,
                        "frame {count} coordinate {i}: {value} != {expected}"
                    );
                }
                let yaw = frame["yaw"].as_f64().unwrap() as f32;
                assert!(
                    (step.yaw_degrees.unwrap_or(0.) - yaw).abs() < 0.0002,
                    "frame {count} yaw"
                );
                let mut events = vec![];
                if step.start_animation {
                    events.push(serde_json::json!([
                        "animation",
                        if slot < 5 { 31 } else { 52 }
                    ]));
                }
                if let Some(volume) = step.footstep_volume {
                    events.push(serde_json::json!(["footstep", f64::from(volume)]));
                }
                if let Some(sound) = step.start_sound {
                    events.push(serde_json::json!([
                        "play",
                        sound.name,
                        u8::from(!sound.looping)
                    ]));
                }
                if let Some(sound) = step.stop_sound {
                    events.push(serde_json::json!(["stop", sound]));
                }
                assert_eq!(
                    serde_json::Value::Array(events),
                    frame["events"],
                    "frame {count} events"
                );
                count += 1;
            }
        }
        assert!(count > 0);
        for contact in data["contacts"].as_array().unwrap() {
            let vector = |key: &str| {
                reflected(Vec3::new(
                    contact[key][0].as_f64().unwrap() as f32,
                    contact[key][1].as_f64().unwrap() as f32,
                    contact[key][2].as_f64().unwrap() as f32,
                ))
            };
            let result = reflected(
                attack_contact_point(
                    vector("start"),
                    vector("target"),
                    contact["radii"][0].as_f64().unwrap() as f32,
                    contact["radii"][1].as_f64().unwrap() as f32,
                    contact["doubled"].as_bool().unwrap(),
                )
                .unwrap(),
            );
            for (index, value) in [result.x, result.y, result.z].into_iter().enumerate() {
                let expected = contact["result"][index].as_f64().unwrap() as f32;
                assert!(
                    (value - expected).abs() < 0.0002,
                    "contact {index}: {value} != {expected}"
                );
            }
        }
    }
}
