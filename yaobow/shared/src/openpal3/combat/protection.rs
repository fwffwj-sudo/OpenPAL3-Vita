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

#[cfg(test)]
mod tests {
    use super::super::PhysicalActor;
    use super::*;
    use crate::openpal3::{
        combat::{CombatRng, commands::BattleCommands, timeline::Opening},
        states::stats::{Attributes, Resources},
    };
    use serde_json::{Value, json};

    fn party(hp: i32, qi: i32, mp: i32) -> PhysicalActor {
        PhysicalActor::new(
            20,
            Attributes {
                hp: 200,
                qi: 50,
                mp: 100,
                attack: 500,
                defense: 100,
                speed: 8,
                luck: 1,
                ..Default::default()
            },
            Resources { hp, qi, mp },
        )
    }

    fn battle() -> (BattleState, ProtectionFrame) {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(party(100, 10, 50));
        actors[1] = Some(party(20, 3, 7));
        let mut enemy = PhysicalActor::new(
            2,
            Attributes {
                hp: 350,
                mp: 26,
                attack: 250,
                defense: 8,
                speed: 3,
                luck: 10,
                ..Default::default()
            },
            Resources {
                hp: 350,
                qi: 0,
                mp: 26,
            },
        );
        enemy.normal_attack = 924;
        enemy.qi_gain = 8;
        actors[10] = Some(enemy);
        let mut b = BattleState::new(actors, Opening::PartyReady, 2, 0);
        b.formation_slots[0] = Some(6);
        b.formation_slots[1] = Some(2);
        assert!(b.set_protect_target(Some(1)));
        let mut f = ProtectionFrame {
            hero_idle: true,
            ..Default::default()
        };
        f.rest[0] = Some(native_x(-100.0));
        f.rest[1] = Some(native_x(0.0));
        f.rest[10] = Some(native_x(100.0));
        f.positions = f.rest;
        f.positions[10] = Some(native_x(80.0));
        (b, f)
    }

    fn native_x(x: f32) -> Vec3 {
        reflected(Vec3::new(x, 0.0, 0.0))
    }

    fn advance(b: &mut BattleState, f: &mut ProtectionFrame, dt: f64) -> ProtectionStep {
        let step = b.advance_protection(f, dt).unwrap();
        if let Some(p) = step.position {
            f.positions[0] = Some(p);
        }
        step
    }

    #[test]
    fn selection_is_limited_to_three_allies_and_cleared_by_their_death() {
        let (mut b, mut f) = battle();
        assert!(b.can_open_protect(0));
        assert!(!b.can_open_protect(1));
        for slot in [0, 2, 3, 4, 10, usize::MAX] {
            assert!(!b.set_protect_target(Some(slot)));
        }
        assert_eq!(b.protect_target(), Some(1));
        assert!(b.try_protect_approach(10, 1, 0, &f));
        b.clear_protect_on_death(1);
        assert_eq!(b.protect_target(), None);
        assert!(advance(&mut b, &mut f, 0.05).acquired);
        assert!(b.protection_owns_actor());
        b.actors[4] = b.actors[1].take();
        assert!(!b.can_open_protect(0));
        assert!(!b.set_protect_target(Some(4)));
    }

    #[test]
    fn only_a_changed_selection_uses_the_turn() {
        let (mut b, _) = battle();
        b.timeline.set_progress(0, 11500, 19, false);
        let mut commands = BattleCommands::new(b);
        assert!(commands.queue_protect(0, Some(1)).is_err());
        assert!(commands.queue_protect(0, Some(2)).is_err());
        commands.queue_protect(0, None).unwrap();
        assert_eq!(commands.battle().timeline.meter(0).unwrap().ready, 11500);
        assert_eq!(commands.battle().protect_target(), None);
        commands.advance_to(0.0).unwrap();
        assert_eq!(commands.battle().timeline.meter(0).unwrap().ready, 0);
        assert_eq!(commands.battle().timeline.meter(0).unwrap().action, 0);
        let b = commands.battle_mut_for_test();
        b.timeline.set_progress(0, 11500, 0, false);
        b.actors[1].as_mut().unwrap().vitals.enabled = false;
        assert!(b.can_open_protect(0));
        assert!(commands.queue_protect(0, Some(1)).is_err());
    }

    #[test]
    fn launch_and_contact_have_different_boundaries() {
        let (mut b, mut f) = battle();
        for x in [50.0, 120.0] {
            f.positions[10] = Some(native_x(x));
            assert!(!b.try_protect_approach(10, 1, 0, &f));
        }
        f.positions[10] = Some(native_x(51.0));
        b.actors[0].as_mut().unwrap().vitals.current.hp = 99;
        assert!(!b.try_protect_approach(10, 1, 0, &f));
        b.actors[0].as_mut().unwrap().vitals.current.hp = 100;
        b.actors[1].as_mut().unwrap().vitals.current.hp = 21;
        assert!(!b.try_protect_approach(10, 1, 0, &f));
        b.actors[1].as_mut().unwrap().vitals.current.hp = 20;
        b.actors[0].as_mut().unwrap().turn_effects.status = Some((TimedStatus::Immobilized, 4));
        assert!(b.try_protect_approach(10, 2, 1 << 1, &f));
        f.positions[0] = Some(native_x(20.0));
        b.refresh_protection(&f);
        assert!(!b.protects_hit(10, 1));
        let hero = b.actors[0].as_mut().unwrap();
        hero.turn_effects.status = Some((TimedStatus::Asleep, 3));
        hero.vitals.current.hp = 0;
        b.actors[1].as_mut().unwrap().vitals.current.hp = 200;
        assert!(b.protects_hit(10, 1));
        f.positions[0] = Some(native_x(19.99));
        b.refresh_protection(&f);
        assert!(!b.protects_hit(10, 1));
    }

    #[test]
    fn a_pending_attack_keeps_the_guard_until_a_later_marker() {
        let (mut b, mut f) = battle();
        assert!(b.try_protect_approach(10, 1, 0, &f));
        for x in [-76., -52., -28., -4., 22.] {
            let step = advance(&mut b, &mut f, 0.05);
            assert_eq!(step.acquired, x == -76.);
            assert_eq!(step.position.unwrap().x, -x);
        }
        assert!(b.protects_hit(10, 1));
        assert_eq!(
            advance(&mut b, &mut f, 0.05).animation,
            Some(ProtectionAnimation::Rest)
        );
        assert_eq!(
            advance(&mut b, &mut f, 0.05).animation,
            Some(ProtectionAnimation::Guard)
        );
        f.hold_marker = true;
        f.incoming_mask = 2;
        for _ in 0..50 {
            assert!(advance(&mut b, &mut f, 0.05).position.is_none());
            assert!(b.protects_hit(10, 1));
        }
        f.incoming_mask = 4;
        f.hold_marker = false;
        assert!(advance(&mut b, &mut f, 0.05).position.is_none());
        f.hold_marker = true;
        assert!(advance(&mut b, &mut f, 0.05).position.is_none());
        for x in [3., -16., -35., -54., -73., -92., -100.] {
            let step = advance(&mut b, &mut f, 0.05);
            assert_eq!(step.position.unwrap().x, -x);
            assert_eq!(step.travel.unwrap().start_sound.is_some(), x == 3.);
            assert!(!b.protects_hit(10, 1));
        }
        assert_eq!(
            advance(&mut b, &mut f, 0.05).animation,
            Some(ProtectionAnimation::Rest)
        );
        assert!(advance(&mut b, &mut f, 0.05).released);
        assert!(!b.protection_owns_actor());
        assert!(b.protection_active());
        assert!(advance(&mut b, &mut f, 0.05).finished);
        assert!(!b.protection_active());
    }

    #[test]
    fn cancellation_waits_for_ownership_then_releases_without_teleporting() {
        let (mut b, mut f) = battle();
        assert!(b.try_protect_approach(10, 1, 0, &f));
        f.hero_protected = true;
        assert!(b.cancel_protection());
        assert!(!b.cancel_protection());
        assert!(!advance(&mut b, &mut f, 0.05).released);
        f.hero_protected = false;
        let step = advance(&mut b, &mut f, 0.05);
        assert!(step.cancelled && step.released && step.position.is_none());
        assert!(advance(&mut b, &mut f, 0.05).finished);
        assert!(b.try_protect_approach(10, 1, 0, &f));
        advance(&mut b, &mut f, 0.05);
        b.clear_protect_on_death(0);
        let step = advance(&mut b, &mut f, 0.05);
        assert!(step.cancelled && step.released);
        assert_eq!(b.protect_target(), Some(1));
        assert_eq!(f.positions[0].unwrap().x, 76.);
        assert!(advance(&mut b, &mut f, 0.05).finished);
    }

    fn read<T: serde::de::DeserializeOwned>(value: &Value) -> T {
        serde_json::from_value(value.clone()).unwrap()
    }

    fn original() -> Value {
        let path = std::env::var("PAL3_PROTECTION_TRACE").expect("PAL3_PROTECTION_TRACE");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn populate(row: &Value, b: &mut BattleState, f: &mut ProtectionFrame) {
        b.formation_slots[0] = Some(read(&row["formation"]));
        let selection = read::<i32>(&row["selected"]);
        if selection == 2 {
            b.actors[2] = Some(party(20, 3, 7));
        }
        assert!(b.set_protect_target((selection > 0).then_some(selection as usize)));
        for (slot, role, enabled) in [(0, "hero", "enabled"), (1, "ally", "ally_enabled")] {
            let actor = b.actors[slot].as_mut().unwrap();
            actor.vitals.current.hp = read(&row[role]);
            actor.vitals.enabled = read(&row[enabled]);
        }
        let status: usize = read(&row["status"]);
        if status > 0 {
            b.apply_equipment_condition(0, status);
        }
        f.positions[0] = Some(native_x(read(&row["hero_x"])));
        f.positions[1] = Some(native_x(read(&row["ally_x"])));
        let source: usize = read(&row["source"]);
        if source < ACTOR_SLOTS {
            f.positions[source] = Some(native_x(read(&row["enemy_x"])));
            f.rest[source] = Some(native_x(row["enemy_rest"].as_f64().unwrap_or(100.) as f32));
        }
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_menu_approach_and_contact_match_pc() {
        let trace = original();
        for row in trace["menu"].as_array().unwrap() {
            let (mut b, _) = battle();
            b.formation_slots[0] = Some(read(&row["formation"]));
            let mask: u16 = read(&row["mask"]);
            for slot in 1..5 {
                b.actors[slot] = (mask & (1 << slot) != 0).then(|| party(0, 0, 0));
            }
            assert_eq!(
                b.can_open_protect(read(&row["actor"])),
                read::<bool>(&row["visible"]),
                "{row}"
            );
        }
        for row in trace["choice"].as_array().unwrap() {
            let (mut b, _) = battle();
            let mask: u16 = read(&row["mask"]);
            assert!(b.set_protect_target(None));
            for slot in 1..=3 {
                if mask & (1 << slot) != 0 {
                    b.actors[slot] = Some(party(20, 3, 7));
                    assert!(b.set_protect_target(Some(slot)));
                }
            }
            assert_eq!(
                b.protect_target().map_or(-1, |v| v as i32),
                read::<i32>(&row["choice"])
            );
        }
        for row in trace["approaches"].as_array().unwrap() {
            let (mut b, mut f) = battle();
            populate(row, &mut b, &mut f);
            b.actors[0].as_mut().unwrap().vitals.maximum.hp = read(&row["hero_max"]);
            b.actors[1].as_mut().unwrap().vitals.maximum.hp = read(&row["ally_max"]);
            f.hero_idle = read(&row["idle"]);
            let target = read::<i32>(&row["target"]) as usize;
            let launch = row["mode"] == 1
                && b.try_protect_approach(read(&row["source"]), target, read(&row["mask"]), &f);
            assert_eq!(launch, read::<bool>(&row["accepted"]), "{row}");
            assert_eq!(b.protection_active(), launch);
        }
        for row in trace["contacts"].as_array().unwrap() {
            let (mut b, mut f) = battle();
            if read::<bool>(&row["active"]) {
                assert!(b.try_protect_approach(10, 1, 0, &f));
            }
            populate(row, &mut b, &mut f);
            b.refresh_protection(&f);
            assert_eq!(
                b.protects_hit(read(&row["source"]), read(&row["target"])),
                read::<bool>(&row["protects"]),
                "{row}"
            );
        }
    }

    fn world(v: &Value) -> Vec3 {
        let [x, y, z] = read(v);
        reflected(Vec3::new(x, y, z))
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_motion_and_cancellation_match_pc() {
        let trace = original();
        let motions = trace["motions"].as_array().unwrap();
        assert_eq!(motions.len(), 31);
        let mut total = 0;
        for row in motions {
            let (mut b, mut f) = battle();
            f.rest[0] = Some(world(&row["start"]));
            f.positions[0] = f.rest[0];
            f.rest[10] = Some(world(&row["home"]));
            assert!(b.try_protect_approach(10, 1, 0, &f));
            if row["case"] == "parallel" {
                assert!(b.try_protect_approach(10, 1, 0, &f));
            }
            let mut clip = 0;
            let mut yaw = 0.;
            for (index, frame) in row["frames"].as_array().unwrap().iter().enumerate() {
                total += 1;
                let info = format!("{} at {index}, dt={}, {frame}", row["case"], row["dt"]);
                if row["cancel"] == index {
                    b.cancel_protection();
                }
                f.hero_protected = read(&frame["external"]);
                f.hold_marker = frame["marker"] == 9;
                f.incoming_mask = read(&frame["incoming"]);
                f.positions[1] = Some(native_x(read(&frame["ally_x"])));
                b.actors[1].as_mut().unwrap().vitals.enabled = read(&frame["ally_enabled"]);
                let step = advance(&mut b, &mut f, read(&row["dt"]));
                if let Some(a) = step.animation {
                    clip = match a {
                        ProtectionAnimation::Run | ProtectionAnimation::Return => 31,
                        ProtectionAnimation::Rest => 32,
                        ProtectionAnimation::Guard => 42,
                    };
                }
                yaw = step.yaw_degrees.unwrap_or(yaw);
                let position = f.positions[0].unwrap();
                let error = length(Vec3::sub(&position, &world(&frame["pos"])));
                assert!(error < 0.0003, "{info}, got {position:?}, error={error}");
                assert!(
                    (yaw - read::<f32>(&frame["yaw"])).abs() < 0.0003,
                    "{info}, yaw={yaw}"
                );
                assert_eq!(clip, read::<i32>(&frame["clip"]), "{info}");
                assert_eq!(
                    b.protection_active(),
                    read::<bool>(&frame["active"]),
                    "{info}"
                );
                assert_eq!(
                    b.protection_owns_actor(),
                    read::<bool>(&frame["owner"]),
                    "{info}"
                );
                assert_eq!(
                    b.protects_hit(10, 1),
                    read::<bool>(&frame["protects"]),
                    "{info}"
                );
            }
        }
        assert_eq!(total, 650);
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_defense_reflection_and_multiple_hits_match_pc() {
        let trace = original();
        let rows = trace["physical"].as_array().unwrap();
        assert_eq!(rows.len(), 104);
        let mut total = 0;
        for row in rows {
            let (mut b, mut f) = battle();
            let seed = read(&row["seed"]);
            b.rng = CombatRng::new(seed);
            b.actors[0].as_mut().unwrap().vitals.current.hp = read(&row["hero"]);
            for slot in 0..2 {
                let actor = b.actors[slot].as_mut().unwrap();
                actor.attributes.luck = read(&row["luck"][slot]);
                actor.attributes.defense = read(&row["defense"][slot]);
                actor.vitals.defending = read(&row["guard"][slot]);
                actor.counter = read(&row["counter"][slot]);
                let status = read(&row["status"][slot]);
                if status != 0 {
                    b.apply_equipment_condition(slot, status);
                }
            }
            let enemy = b.actors[10].as_mut().unwrap();
            enemy.attributes.attack = read(&row["attack"]);
            enemy.normal_attack = read(&row["normal"]);
            let poison: [bool; 5] = read(&row["poison"]);
            enemy.normal_attack_poison = poison.contains(&true).then_some(poison);
            assert!(b.try_protect_approach(10, 1, 0, &f));
            f.positions[0] = Some(native_x(read(&row["x"])));
            b.refresh_protection(&f);
            b.rng = CombatRng::new(seed);
            for sample in row["hits"].as_array().unwrap() {
                total += 1;
                let hit = b.resolve_physical(10, 1).unwrap();
                assert_eq!(
                    hit.recipient,
                    read::<Option<usize>>(&sample["recipient"]),
                    "{row}"
                );
                for (slot, label) in [(0, "hero"), (1, "ally"), (10, "enemy")] {
                    let actor = b.actor(slot).unwrap();
                    let Resources { hp, qi, mp } = actor.vitals.current;
                    assert_eq!(json!([hp, qi, mp]), sample[label], "{label} {row}");
                    if slot < 2 {
                        let mut effects = Vec::new();
                        for (index, &active) in actor.poison.active.iter().enumerate() {
                            if active {
                                effects.push([
                                    index as i32 + 1,
                                    i32::from(actor.poison.remaining[index]),
                                ]);
                            }
                        }
                        if let Some((kind, turns)) = actor.turn_effects.status {
                            effects.push([kind as i32, i32::from(turns)]);
                        }
                        assert_eq!(json!(effects), sample["status"][slot], "{row}");
                    }
                }
                let before: i32 = read(&row["favor"]);
                assert_eq!(
                    (before + b.protection_favor[1]).clamp(0, 999),
                    read::<i32>(&sample["favor"]),
                    "{row}"
                );
                assert_eq!(
                    json!([b.rng.draws(), b.rng.state()]),
                    sample["rng"],
                    "{row}"
                );
            }
        }
        assert_eq!(total, 110);
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_menu_commands_and_normalization_match_pc() {
        let trace = original();
        let menus = trace["menu_commands"].as_array().unwrap();
        assert_eq!(menus.len(), 32);
        for row in menus {
            let (mut b, _) = battle();
            for slot in [2, 3] {
                b.actors[slot] = Some(party(20, 3, 7));
            }
            let choice = |s: &str| {
                let slot = read::<i32>(&row[s]);
                (slot > 0).then_some(slot as usize)
            };
            let [ready, action, preparing, _] = read::<[i32; 4]>(&row["before"]);
            b.timeline.set_progress(0, 11500, 0, false);
            assert!(b.set_protect_target(choice("old")));
            let mut commands = BattleCommands::new(b);
            let issued = !read::<bool>(&row["cancel"])
                && commands.queue_protect(0, choice("choice")).is_ok();
            assert_eq!(issued, read::<bool>(&row["issued"]), "{row}");
            assert_eq!(
                commands.battle().protect_target(),
                choice("selected"),
                "{row}"
            );
            commands
                .battle_mut_for_test()
                .timeline
                .set_progress(0, ready, action, preparing != 0);
            commands.advance_to(0.0).unwrap();
            let meter = commands.battle().timeline.meter(0).unwrap();
            let [r, a, p, _] = read::<[i32; 4]>(&row["after"]);
            assert_eq!(
                (meter.ready, meter.action, meter.preparing),
                (r, a, p != 0),
                "{row}"
            );
        }
        let rows = trace["normalize_only"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for row in rows {
            let (mut b, mut f) = battle();
            assert!(b.try_protect_approach(10, 1, 0, &f));
            f.positions[0] = Some(native_x(40.));
            b.refresh_protection(&f);
            let slot: usize = read(&row["slot"]);
            b.actors[slot].as_mut().unwrap().vitals.current.hp = 0;
            assert!(b.normalize_resources()[slot]);
            assert_eq!(b.protect_target(), Some(read(&row["choice"])));
            assert_eq!(b.protects_hit(10, 1), read::<bool>(&row["protects"]));
            assert!(!b.protection.groups[0].cancelled);
        }
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_interrupted_tasks_reread_only_the_approach_positions() {
        let trace = original();
        let rows = trace["interruptions"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        for row in rows {
            let (mut b, mut f) = battle();
            assert!(b.try_protect_approach(10, 1, 0, &f));
            for n in 0..read::<usize>(&row["stage"]) {
                f.hold_marker = n >= 10;
                advance(&mut b, &mut f, 0.05);
            }
            assert!(b.interrupt_protection());
            if read::<bool>(&row["shift"]) {
                f.rest[0] = Some(native_x(200.));
                f.rest[10] = Some(native_x(-100.));
            }
            let mut clip = 33;
            for (n, frame) in row["frames"].as_array().unwrap().iter().enumerate() {
                f.hero_idle = n >= 2;
                f.hold_marker = true;
                let step = advance(&mut b, &mut f, 0.05);
                if n < 2 {
                    assert!(step.animation.is_none() && step.position.is_none());
                }
                if let Some(a) = step.animation {
                    clip = match a {
                        ProtectionAnimation::Run | ProtectionAnimation::Return => 31,
                        ProtectionAnimation::Rest => 32,
                        ProtectionAnimation::Guard => 42,
                    };
                }
                let position = f.positions[0].unwrap();
                assert!(
                    length(Vec3::sub(&position, &world(&frame["pos"]))) < 0.0003,
                    "{row}"
                );
                assert_eq!(clip, read::<i32>(&frame["clip"]), "{row}");
                assert_eq!(
                    b.protection_owns_actor(),
                    read::<bool>(&frame["owner"]),
                    "{row}"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_PROTECTION_TRACE"]
    fn original_protection_lethal_cleanup_cancels_only_the_owner() {
        let trace = original();
        let rows = trace["deaths"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        for row in rows {
            let (mut b, mut f) = battle();
            assert!(b.try_protect_approach(10, 1, 0, &f));
            for index in 0..read::<usize>(&row["scans"]) {
                f.hold_marker = index >= 10;
                advance(&mut b, &mut f, 0.05);
            }
            b.apply_hp(read(&row["slot"]), -999, 10);
            assert_eq!(
                b.protect_target().map_or(-1, |v| v as i32),
                read::<i32>(&row["choice"]),
                "{row}"
            );
            assert_eq!(
                b.protects_hit(10, 1),
                read::<bool>(&row["protects"]),
                "{row}"
            );
            assert_eq!(
                b.protection.groups[0].cancelled,
                read::<bool>(&row["interrupted"][0]),
                "{row}"
            );
            f.hold_marker = true;
            for frame in row["frames"].as_array().unwrap() {
                advance(&mut b, &mut f, 0.05);
                assert_eq!(
                    b.protection_active(),
                    read::<bool>(&frame["active"]),
                    "{row}"
                );
                assert_eq!(
                    b.protection_owns_actor(),
                    read::<bool>(&frame["owner"]),
                    "{row}"
                );
                let p = f.positions[0].unwrap();
                assert!(
                    length(Vec3::sub(&p, &world(&frame["pos"]))) < 0.0003,
                    "{row}"
                );
            }
        }
    }
}
