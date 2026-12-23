//! PAL3 1.04 command 0x10c and central task group 18. The motion gate
//! (0x4eed60) and contact gate (0x4eee60) intentionally test different data.

use std::collections::VecDeque;

use anyhow::{Context, Result, bail};
use radiance::math::Vec3;

use super::{BattleState, TimedStatus};
use crate::openpal3::combat::{
    arena::rest_yaw,
    movement::{StandardTravel, TravelStep, finite, heading, length, normalize, reflected},
    timeline::ACTOR_SLOTS,
};

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::openpal3::combat) struct ProtectionFrame {
    /// Coordinates as stored by BattleArena. The travel code reflects them
    /// only where the native heading convention matters.
    pub positions: [Option<Vec3>; ACTOR_SLOTS],
    pub rest: [Option<Vec3>; ACTOR_SLOTS],
    pub hero_idle: bool,
    /// A different owner already holds the actor (0x4fe550).
    pub hero_protected: bool,
    /// The current animation event matches the identifier at actor +0x19f4.
    pub hold_marker: bool,
    /// Union of pending enemy group-11 attacks (0x4fcc50). A group with
    /// a direct target uses only that target; -1 selects the stored mask.
    pub incoming_mask: u16,
}

impl ProtectionFrame {
    fn at_rest(&self, slot: usize) -> bool {
        self.positions[slot]
            .zip(self.rest[slot])
            .is_some_and(|(p, r)| finite(p) && finite(r) && length(Vec3::sub(&p, &r)) <= 13.0)
    }

    fn point(&self, source: usize, target: usize, offset: f32) -> Option<Vec3> {
        let source = self.rest.get(source).copied().flatten()?;
        let target = self.rest.get(target).copied().flatten()?;
        if !finite(source) || !finite(target) {
            return None;
        }
        let direction = normalize(Vec3::sub(&source, &target));
        Some(shift(target, direction, offset))
    }
}

fn shift(position: Vec3, direction: Vec3, distance: f32) -> Vec3 {
    Vec3::new(
        position.x + direction.x * distance,
        position.y + direction.y * distance,
        position.z + direction.z * distance,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::openpal3::combat) enum ProtectionAnimation {
    Run,
    Rest,
    Guard,
    Return,
}

#[derive(Debug, Default)]
pub(in crate::openpal3::combat) struct ProtectionStep {
    pub position: Option<Vec3>,
    pub yaw_degrees: Option<f32>,
    pub animation: Option<ProtectionAnimation>,
    pub travel: Option<TravelStep>,
    pub acquired: bool,
    pub released: bool,
    pub finished: bool,
    pub cancelled: bool,
}

#[derive(Default)]
pub(in crate::openpal3::combat) struct ProtectionState {
    selected: Option<usize>,
    groups: VecDeque<ProtectionGroup>,
    contact: [bool; ACTOR_SLOTS],
}

struct ProtectionGroup {
    source: usize,
    target: usize,
    cancelled: bool,
    interrupted: bool,
    return_destination: Option<Vec3>,
    phase: Phase,
}

enum Phase {
    Acquire,
    Approach(Option<Approach>),
    ApproachRest,
    GuardStart,
    Hold,
    Return(Option<StandardTravel>),
    ReturnRest,
    Release,
    Retire,
}

/// The intercept callback 0x50da90 differs from ordinary travel. Its
/// nominal goal is 32 units in front of the protected actor, offset 10
/// units back towards the hero before movement begins.
struct Approach {
    goal: Vec3,
    velocity: Vec3,
    yaw: f32,
}

impl Approach {
    fn start(position: Vec3, point: Vec3) -> Option<Self> {
        let toward_hero = Vec3::sub(&position, &point);
        if length(toward_hero) < 4.0 {
            return None;
        }
        let goal = shift(point, normalize(toward_hero), 10.0);
        let direction = normalize(Vec3::sub(&goal, &position));
        let velocity = Vec3::new(
            direction.x * 480.0,
            direction.y * 480.0,
            direction.z * 480.0,
        );
        Some(Self {
            goal,
            velocity,
            yaw: heading(reflected(direction)),
        })
    }

    fn advance(&self, position: Vec3, dt: f64, enabled: bool) -> Result<(Vec3, bool)> {
        let next = Vec3::new(
            position.x + (f64::from(self.velocity.x) * dt) as f32,
            position.y + (f64::from(self.velocity.y) * dt) as f32,
            (f64::from(position.z) + f64::from(self.velocity.z) * dt) as f32,
        );
        if !finite(next) {
            bail!("Invalid protection movement");
        }
        let remaining = Vec3::sub(&self.goal, &next);
        if length(remaining) < 4.0
            || (f64::from(heading(reflected(normalize(remaining)))) - f64::from(self.yaw)).abs()
                >= f64::from(std::f32::consts::FRAC_PI_2)
        {
            return Ok((self.goal, true));
        }
        Ok((next, !enabled))
    }
}

impl BattleState {
    /// 0x4dc8bb checks party presence at +0x241. Slot 4 is never offered.
    pub(in crate::openpal3::combat) fn can_open_protect(&self, source: usize) -> bool {
        source == 0
            && self.actor(0).is_some()
            && self.formation_slots[0] == Some(6)
            && (1..=3).any(|slot| self.actor(slot).is_some())
    }

    pub(in crate::openpal3::combat) fn set_protect_target(
        &mut self,
        target: Option<usize>,
    ) -> bool {
        if let Some(slot) = target
            && (!(1..=3).contains(&slot) || self.actor(slot).is_none())
        {
            return false;
        }
        if self.protection.selected != target {
            self.protection.selected = target;
            self.protection.contact.fill(false);
        }
        true
    }

    pub(in crate::openpal3::combat) fn protect_target(&self) -> Option<usize> {
        self.protection.selected
    }

    /// 0x5136d0 clears the choice only on the protected character's
    /// death. Death of the group owner cancels the group's callbacks.
    pub(in crate::openpal3::combat) fn clear_protect_on_death(&mut self, slot: usize) {
        if self.protection.selected == Some(slot) {
            self.set_protect_target(None);
        }
        if slot == 0 {
            self.cancel_protection();
        }
    }

    /// 0x4fea43. The caller consumes the approach's one-shot flag only
    /// after successful allocation. A direct target or a mask bit suffices.
    pub(in crate::openpal3::combat) fn try_protect_approach(
        &mut self,
        source: usize,
        target: usize,
        mask: u16,
        frame: &ProtectionFrame,
    ) -> bool {
        let Some(ally) = self.protection.selected else {
            return false;
        };
        if !(5..ACTOR_SLOTS).contains(&source)
            || (target != ally && mask & (1 << ally) == 0)
            || self.formation_slots[0] != Some(6)
            || !frame.hero_idle
            || !frame.at_rest(0)
            || !frame.at_rest(ally)
            || self.protection.groups.len() >= 256
        {
            return false;
        }
        let (Some(hero), Some(partner)) = (self.actor(0), self.actor(ally)) else {
            return false;
        };
        if !hero.vitals.enabled
            || hero.vitals.current.hp < hero.vitals.maximum.hp / 2
            || partner.vitals.current.hp > partner.vitals.maximum.hp / 10
        {
            return false;
        }
        let Some(origin) = frame.positions[source] else {
            return false;
        };
        let distance = length(Vec3::sub(&frame.positions[ally].unwrap(), &origin));
        if !(distance > 50.0 && distance < 120.0) || frame.point(source, ally, 32.0).is_none() {
            return false;
        }
        self.protection.groups.push_back(ProtectionGroup {
            source,
            target: ally,
            cancelled: false,
            interrupted: false,
            return_destination: None,
            phase: Phase::Acquire,
        });
        self.refresh_protection(frame);
        true
    }

    pub(in crate::openpal3::combat) fn protection_active(&self) -> bool {
        !self.protection.groups.is_empty()
    }

    pub(in crate::openpal3::combat) fn protection_owns_actor(&self) -> bool {
        self.protection
            .groups
            .iter()
            .any(|g| !matches!(g.phase, Phase::Acquire | Phase::Retire))
    }

    pub(in crate::openpal3::combat) fn cancel_protection(&mut self) -> bool {
        let mut changed = false;
        for group in &mut self.protection.groups {
            if !group.cancelled && !matches!(group.phase, Phase::Retire) {
                group.cancelled = true;
                changed = true;
            }
        }
        changed
    }

    /// 0x50b070 mode 3 moves the active callback to the second slot and
    /// clears its +0x5a initialization byte. Its group and payload survive.
    pub(in crate::openpal3::combat) fn interrupt_protection(&mut self) -> bool {
        let Some(group) = self.protection.groups.iter_mut().find(|g| {
            !g.cancelled
                && matches!(
                    g.phase,
                    Phase::Approach(Some(_)) | Phase::Hold | Phase::Return(Some(_))
                )
        }) else {
            return false;
        };
        group.interrupted = true;
        true
    }

    /// 0x50a770 uses the original rest-to-rest direction with a 40-unit
    /// offset and a 20-unit tolerance. The ally must still be at rest.
    pub(in crate::openpal3::combat) fn refresh_protection(&mut self, frame: &ProtectionFrame) {
        self.protection.contact.fill(false);
        let Some(ally) = self.protection.selected else {
            return;
        };
        let Some(hero) = frame.positions[0] else {
            return;
        };
        if !self.protection_active() || !frame.at_rest(ally) {
            return;
        }
        self.protection.contact = std::array::from_fn(|slot| {
            frame
                .point(slot, ally, 40.0)
                .is_some_and(|point| length(Vec3::sub(&hero, &point)) <= 20.0)
        });
    }

    /// 0x4eee60 rechecks formation, enabled state, immobilization and
    /// contact. It does not re-test either HP threshold. Reflection takes
    /// precedence in the caller. Any active group 18 qualifies.
    pub(in crate::openpal3::combat) fn protects_hit(&self, source: usize, target: usize) -> bool {
        self.protection.selected == Some(target)
            && self.formation_slots[0] == Some(6)
            && self.actor(0).is_some_and(|hero| {
                hero.vitals.enabled && hero.status() != Some(TimedStatus::Immobilized)
            })
            && self.protection_active()
            && self.protection.contact.get(source) == Some(&true)
    }

    /// One central scan (0x4fca80) followed by one actor scan (0x50b430).
    /// A released group still participates in 0x4fca00 until the next
    /// central scan. A later group may acquire slot 0 in the same scan.
    pub(in crate::openpal3::combat) fn advance_protection(
        &mut self,
        frame: &ProtectionFrame,
        delta: f64,
    ) -> Result<ProtectionStep> {
        if !delta.is_finite() || delta < 0.0 {
            bail!("Invalid protection delta");
        }
        let mut step = ProtectionStep::default();
        while self
            .protection
            .groups
            .front()
            .is_some_and(|g| matches!(g.phase, Phase::Retire))
        {
            self.protection.groups.pop_front();
            step.finished = true;
        }
        let hero_enabled = self.actor(0).is_some_and(|a| a.vitals.enabled);
        for group in &mut self.protection.groups {
            if matches!(group.phase, Phase::Acquire) {
                if frame.hero_protected {
                    break;
                }
                step.acquired = true;
                group.phase = Phase::Approach(None);
            }
            if group.cancelled || matches!(group.phase, Phase::Release) {
                step.cancelled |= group.cancelled;
                step.released = true;
                group.phase = Phase::Retire;
                continue;
            }
            let ally_enabled = self.actors[group.target]
                .as_ref()
                .is_some_and(|a| a.vitals.enabled);
            group.advance(frame, delta, hero_enabled, ally_enabled, &mut step)?;
            break;
        }
        let mut current = *frame;
        if let Some(position) = step.position {
            current.positions[0] = Some(position);
        }
        self.refresh_protection(&current);
        Ok(step)
    }
}

impl ProtectionGroup {
    fn advance(
        &mut self,
        frame: &ProtectionFrame,
        delta: f64,
        hero_enabled: bool,
        ally_enabled: bool,
        step: &mut ProtectionStep,
    ) -> Result<()> {
        if self.interrupted {
            if !frame.hero_idle {
                return Ok(());
            }
            self.interrupted = false;
            // Approach retains the two actor indices and reads both rest
            // positions again. Return retains the destination copied by
            // 0x500b54, even if formation positions have since changed.
            self.phase = match self.phase {
                Phase::Approach(_) => Phase::Approach(None),
                Phase::Hold => Phase::GuardStart,
                Phase::Return(_) => Phase::Return(None),
                _ => unreachable!(),
            };
        }
        match &mut self.phase {
            Phase::Acquire | Phase::Release | Phase::Retire => unreachable!(),
            Phase::Approach(travel) => {
                if travel.is_none() && !frame.hero_idle {
                    // 0x500840 skips this move on a busy actor. The next
                    // callback waits for the actor queue to become idle.
                    self.phase = Phase::GuardStart;
                    return Ok(());
                }
                let position = frame.positions[0]
                    .filter(|&v| finite(v))
                    .context("Missing protector position")?;
                if travel.is_none() {
                    let point = frame
                        .point(self.source, self.target, 32.0)
                        .context("Missing intercept point")?;
                    *travel = Approach::start(position, point);
                    if travel.is_none() {
                        step.position = Some(point);
                        self.phase = Phase::ApproachRest;
                        return Ok(());
                    }
                    step.animation = Some(ProtectionAnimation::Run);
                }
                let travel = travel.as_ref().unwrap();
                let (next, arrived) = travel.advance(position, delta, hero_enabled)?;
                step.position = Some(next);
                step.yaw_degrees = Some(travel.yaw);
                if arrived {
                    self.phase = Phase::ApproachRest;
                }
            }
            Phase::ApproachRest | Phase::ReturnRest => {
                step.animation = Some(ProtectionAnimation::Rest);
                step.yaw_degrees = Some(rest_yaw(0));
                self.phase = if matches!(self.phase, Phase::ApproachRest) {
                    Phase::GuardStart
                } else {
                    Phase::Release
                };
            }
            Phase::GuardStart => {
                if frame.hero_idle {
                    step.animation = Some(ProtectionAnimation::Guard);
                    self.phase = Phase::Hold;
                }
            }
            Phase::Hold => {
                // 0x50f310/0x4fcc50. A pending attack on this ally
                // extends the hold even when the clip reaches its marker.
                let pending = ally_enabled
                    && frame.at_rest(self.target)
                    && frame.incoming_mask & (1 << self.target) != 0;
                if (!hero_enabled || frame.hold_marker) && !pending {
                    self.phase = Phase::Return(None);
                }
            }
            Phase::Return(travel) => {
                if travel.is_none() {
                    if !frame.hero_idle {
                        return Ok(());
                    }
                    let destination = self
                        .return_destination
                        .or(frame.rest[0])
                        .context("Missing protector rest position")?;
                    self.return_destination = Some(destination);
                    *travel = Some(StandardTravel::new(
                        0,
                        frame.positions[0].context("Missing protector position")?,
                        destination,
                    )?);
                }
                let value = travel.as_mut().unwrap().advance(delta, hero_enabled)?;
                step.position = Some(value.position);
                step.yaw_degrees = value.yaw_degrees;
                if value.start_animation {
                    step.animation = Some(ProtectionAnimation::Return);
                }
                step.travel = Some(value);
                if value.finished {
                    self.phase = Phase::ReturnRest;
                }
            }
        }
        Ok(())
    }
}
