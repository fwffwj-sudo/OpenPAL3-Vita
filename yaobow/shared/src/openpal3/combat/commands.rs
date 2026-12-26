#[path = "escape.rs"]
pub(super) mod escape;
#[cfg(test)]
#[path = "handoff_tests.rs"]
mod handoff_tests;
#[path = "party_commands.rs"]
pub(super) mod party_commands;
#[path = "technique_commands.rs"]
mod technique_commands;

use super::{
    ai::{AiError, EnemyAction, EnemyAiProfile},
    battle::{AttackError, AttackReport, BattleState},
    casting::{
        SpellAnimationSignals, SpellPresentation, SpellPresentationPlan, SpellPresentationSignals,
        SpellPresentationStep, SpellTiming, begin_preparation, enemy_cast_animation,
        enemy_spell_rank,
    },
    magic::{SpellError, SpellReport, SpellTargets},
    poison::PoisonTick,
    timeline::{ACTOR_SLOTS, READY_THRESHOLD},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionId(u64);

impl ActionId {
    pub(super) fn task_owner(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttackMarkers {
    pub primary: i32,
    pub secondary: i32,
}

impl AttackMarkers {
    // Original gbengine.dll 0x100277e0, stored by PAL3 0x509390/0x50939d.
    pub const NATIVE: Self = Self {
        primary: 0x776f726b,
        secondary: 0x20766698, // gbGfxManager initializes the CRC table for work1.
    };

    pub fn event_id(name: &str) -> Option<i32> {
        match name {
            "work" => Some(Self::NATIVE.primary),
            "work1" => Some(Self::NATIVE.secondary),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    Ai(AiError),
    Attack(AttackError),
    Spell(SpellError),
    NotReady,
    Busy,
    UnsupportedMultiHit,
    UnsupportedMagicSword,
    InvalidClock,
    UnknownAction,
    NotStarted,
    HitAlreadyConsumed,
    GuardAlreadyActivated,
    PresentationAlreadyCompleted,
    WrongCommand,
    NotActive,
    QueueFull,
    IdExhausted,
    InvalidSpellTiming,
    UnknownEffectLink,
    UnsupportedPresentation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandEvent {
    Combined {
        original: ActionId,
        id: ActionId,
        source: usize,
        spell_id: u32,
    },
    Started {
        id: ActionId,
        source: usize,
        target: usize,
    },
    Cancelled {
        id: ActionId,
        reason: AttackError,
    },
    DefendStarted {
        id: ActionId,
        source: usize,
    },
    DefendEnded {
        id: ActionId,
        source: usize,
    },
    AttackItemSpent {
        source: usize,
        item_id: u32,
    },
    SpellPreparing {
        id: ActionId,
        source: usize,
        spell_id: u32,
    },
    SpellReady {
        id: ActionId,
        source: usize,
        spell_id: u32,
    },
    SpellCancelled {
        id: ActionId,
        reason: SpellCancelReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellCancelReason {
    EnemiesDefeated,
    Silenced,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastingReport {
    pub presentation: SpellPresentationStep,
    pub effect: Option<SpellReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnGates {
    pub actor_idle: [bool; ACTOR_SLOTS],
    pub ui_open: bool,
    pub external_mode_allows_turns: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnError {
    UnsupportedActor(usize),
    Order { slot: usize, error: CommandError },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedTurn {
    pub source: usize,
    pub processed: i32,
    pub poison: Vec<PoisonTick>,
    pub fire_hide_expired: bool,
    /// Group 21 was allocated. Actual removal waits for the actor callback.
    pub started_departure: bool,
    pub summoned: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnReport {
    pub turns: Vec<AcceptedTurn>,
    pub round_limit_reached: bool,
    pub departures: [bool; ACTOR_SLOTS],
}

impl TurnReport {
    // A later slot can replace an earlier actor in this same dispatch.
    pub(super) fn replaced(&self, slot: usize) -> bool {
        self.turns.iter().any(|turn| turn.summoned == Some(slot))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandKind {
    Attack,
    Defend,
    Confirm,
    Spell,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CastKind {
    Magic,
    Skill,
    Item,
    Sword,
    Combined,
}

// The PC separates the queue callback, the group and its first task.
// Replacing a slot has a different effect at each of these boundaries.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CastDispatch {
    #[default]
    Preparing,
    Handoff,
    Unclaimed,
    Claimed,
    CancelledBeforeClaim,
    ClaimedAfterCancellation,
}

impl CastDispatch {
    fn claim(&mut self) {
        *self = match self {
            Self::Unclaimed => Self::Claimed,
            Self::CancelledBeforeClaim => Self::ClaimedAfterCancellation,
            _ => *self,
        };
    }

    fn cancelled(self) -> bool {
        matches!(
            self,
            Self::CancelledBeforeClaim | Self::ClaimedAfterCancellation
        )
    }
}

impl PendingSpell {
    fn ready(&self) -> bool {
        !matches!(
            self.dispatch,
            CastDispatch::Preparing | CastDispatch::Handoff
        )
    }
}

#[derive(Clone, Copy)]
struct PendingSpell {
    profile: Option<EnemyAiProfile>,
    kind: CastKind,
    spell_id: u32,
    rank: u8,
    targets: SpellTargets,
    dispatch: CastDispatch,
    presentation: Option<SpellPresentation>,
}

#[derive(Clone, Copy)]
struct PendingCommand {
    id: ActionId,
    automatic: bool,
    target_was_dying: bool,
    retained_anchor: bool,
    attack_mask: u16,
    source: usize,
    target: usize,
    started: bool,
    hit_consumed: bool,
    kind: CommandKind,
    captured_turn: i32,
    presentation_done: bool,
    markers: Option<AttackMarkers>,
    consumed_markers: u8,
    spell: Option<PendingSpell>,
}

/// Command flow driven by native meter phases and explicit presentation signals.
pub struct BattleCommands {
    battle: BattleState,
    escape: escape::EscapeState,
    manual: party_commands::Manual,
    theft_notice_available: bool,
    target_at_rest: [bool; ACTOR_SLOTS],
    queue: [Option<PendingCommand>; 1024],
    next_id: u64,
    active: bool,
    processed_turns: [i32; ACTOR_SLOTS],
    rounds: i32,
    max_rounds: i32,
}

impl BattleCommands {
    pub fn new(battle: BattleState) -> Self {
        Self {
            battle,
            escape: escape::EscapeState::default(),
            manual: party_commands::Manual::default(),
            theft_notice_available: true,
            target_at_rest: [true; ACTOR_SLOTS],
            queue: [None; 1024],
            next_id: 0,
            active: true,
            processed_turns: [0; ACTOR_SLOTS],
            rounds: 0,
            max_rounds: i32::MAX,
        }
    }

    pub(super) fn install_staged_inventory(
        &mut self,
        settlement: &super::settlement::BattleSettlement,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) {
        settlement.install_staged_inventory(&mut self.battle, data);
    }

    pub(super) fn set_theft_notice_available(&mut self, available: bool) {
        self.theft_notice_available = available;
    }

    pub(super) fn begin_feedback(&mut self, now: f32, models: [bool; ACTOR_SLOTS]) {
        self.battle.feedback.resume(now, models);
    }

    pub(super) fn feedback_model(&mut self, slot: usize, enabled: bool) {
        self.battle.feedback.set_model(slot, enabled);
    }

    pub(super) fn take_revivals(&mut self) -> [bool; ACTOR_SLOTS] {
        std::mem::take(&mut self.battle.revival_requests)
    }

    pub(super) fn feedback_group(&mut self, slot: usize, active: bool) {
        if active {
            self.battle.feedback.claim(slot)
        } else {
            self.battle.feedback.release(slot)
        }
    }

    pub(super) fn scan_feedback(
        &mut self,
        arena: &super::arena::BattleArena,
        range: std::ops::Range<usize>,
        capacity: usize,
    ) -> anyhow::Result<Vec<(usize, bool)>> {
        self.battle.scan_feedback(arena, range, capacity)
    }

    pub(super) fn finish_feedback(&mut self, delta: f64) {
        self.battle.feedback.end_frame(delta);
    }

    pub fn battle(&self) -> &BattleState {
        &self.battle
    }

    pub(super) fn move_party_member(&mut self, source: usize, slot: usize, to: u8) -> bool {
        source < 5
            && self.ready_actors().any(|i| i == source)
            && self.battle.move_party_member(slot, to)
    }

    pub(super) fn confirm_formation(
        &mut self,
        source: usize,
        before: [Option<u8>; 5],
    ) -> Result<Option<ActionId>, CommandError> {
        if source >= 5 || !self.ready_actors().any(|i| i == source) {
            return Err(CommandError::NotReady);
        }
        // 0x4ddf4a compares positions on exit, not the number of drops.
        if self.battle.party_formation() == before {
            return Ok(None);
        }
        self.insert_command(source, source, CommandKind::Confirm)
            .map(Some)
    }

    pub(super) fn queue_protect(
        &mut self,
        source: usize,
        target: Option<usize>,
    ) -> Result<ActionId, CommandError> {
        if !self.ready_actors().any(|i| i == source) || !self.battle.can_open_protect(source) {
            return Err(CommandError::NotReady);
        }
        if self.battle.protect_target() == target
            || target.is_some_and(|slot| {
                !(1..=3).contains(&slot)
                    || !self
                        .battle
                        .actor(slot)
                        .is_some_and(|ally| ally.vitals.enabled)
            })
        {
            return Err(CommandError::Attack(AttackError::InvalidTarget));
        }
        let id = self.insert_command(source, target.unwrap_or(0), CommandKind::Confirm)?;
        // 0x4dec61 commits the selection before submitting 0x10c.
        self.battle.set_protect_target(target);
        Ok(id)
    }

    pub(super) fn protection_approach(
        &mut self,
        id: ActionId,
        frame: &super::battle::protection::ProtectionFrame,
    ) -> bool {
        let Some(cmd) = self.find(id).ok().and_then(|i| self.queue[i]) else {
            return false;
        };
        cmd.started
            && cmd.kind == CommandKind::Attack
            && self
                .battle
                .try_protect_approach(cmd.source, cmd.target, cmd.attack_mask, frame)
    }

    pub(super) fn melee_contact_mask(&self, id: ActionId) -> Option<u16> {
        let cmd = self.queue[self.find(id).ok()?]?;
        (!cmd.retained_anchor && !self.battle.single_weapon(cmd.source)).then_some(cmd.attack_mask)
    }

    pub(super) fn attack_targets_for_protection(&self, id: ActionId) -> u16 {
        let Some(cmd) = self.find(id).ok().and_then(|i| self.queue[i]) else {
            return 0;
        };
        // 0x4fcc50 uses the single index when present and only falls
        // back to +0x1d for a group. A captured pattern of one is equivalent.
        cmd.attack_mask
    }

    pub(super) fn interrupt_protection(&mut self) -> bool {
        self.battle.interrupt_protection()
    }

    pub(super) fn scan_protection(
        &mut self,
        frame: &super::battle::protection::ProtectionFrame,
        delta: f64,
    ) -> anyhow::Result<super::battle::protection::ProtectionStep> {
        self.battle.advance_protection(frame, delta)
    }

    pub(super) fn receive_stolen_item(
        &mut self,
        id: u32,
        count: i32,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) {
        self.battle.item_bag.receive(id, count, data);
    }

    pub(super) fn release_cast_meter(&mut self, slot: usize) {
        self.battle.timeline_mut().hold_actor(slot, false);
    }

    pub(super) fn set_party_group_active(&mut self, active: bool) {
        self.battle.party_group_active = active;
    }

    pub(super) fn set_target_positions(&mut self, at_rest: [bool; ACTOR_SLOTS]) {
        self.target_at_rest = at_rest;
    }

    #[cfg(test)]
    pub(super) fn battle_mut_for_test(&mut self) -> &mut BattleState {
        &mut self.battle
    }

    pub(super) fn normalize_resources(&mut self) -> [bool; ACTOR_SLOTS] {
        self.discard_replaced_actor_orders();
        self.battle.normalize_resources()
    }

    pub(super) fn refresh_enemy_priorities(&mut self) {
        self.battle.refresh_priorities(|id| {
            self.queue
                .iter()
                .flatten()
                .any(|command| command.id.task_owner() == id)
        });
    }

    // A replacement keeps the battle clock, rounds and target indices.
    // 0x5136d0 cancels existing groups, 0x509410 drops the old actor's
    // owner. The pre-group cases are handled separately below.
    fn discard_replaced_actor_orders(&mut self) {
        let mut changed = std::mem::take(&mut self.battle.zhonglou_changed);
        while changed != 0 {
            let slot = changed.trailing_zeros() as usize;
            changed &= changed - 1;
            self.discard_slot_orders(slot);
        }
    }

    fn discard_slot_orders(&mut self, slot: usize) {
        self.processed_turns[slot] = 0;
        self.target_at_rest[slot] = true;
        self.manual.replacement();
        let role = self.battle.actor(slot).and_then(|actor| actor.role_id);
        for entry in &mut self.queue {
            let Some(order) = entry.as_mut().filter(|order| order.source == slot) else {
                continue;
            };
            if let Some(role_id) = role.filter(|_| slot >= 5) {
                // 0x513fd0 does not recheck readiness before acquiring group 11.
                if order.kind == CommandKind::Attack && !order.started {
                    continue;
                }
                if let Some(spell) = order.spell.as_mut()
                    && let Some(profile) = spell.profile.as_mut()
                {
                    match spell.dispatch {
                        // A lower queue cell delays 0x514ae0 until the next scan.
                        CastDispatch::Handoff => {}
                        // 0x4fcd50 marks tasks +2b, but a pending 0x4fe550
                        // still acquires the new actor. A busy 0x500220 may
                        // wait past the effect mark before observing +2b.
                        CastDispatch::Unclaimed | CastDispatch::CancelledBeforeClaim => {
                            spell.dispatch = CastDispatch::CancelledBeforeClaim;
                        }
                        _ => {
                            *entry = None;
                            continue;
                        }
                    }
                    // The packet retains its spell, rank and captured recipients.
                    profile.role_id = role_id;
                    continue;
                }
            }
            *entry = None;
        }
    }

    /// 0x514870 sets model mode 4 only after admission. It returns
    /// to mode 2 before allocating 0x514ae0, even in a lower hole.
    pub(super) fn preparing_magic(&self, id: ActionId) -> bool {
        self.queue
            .iter()
            .flatten()
            .find(|cmd| cmd.id == id)
            .is_some_and(|cmd| {
                cmd.started
                    && cmd.spell.is_some_and(|s| {
                        s.kind == CastKind::Magic && s.dispatch == CastDispatch::Preparing
                    })
            })
    }

    pub(super) fn surviving_order(&self, source: usize) -> Option<ActionId> {
        self.queue
            .iter()
            .flatten()
            .find(|order| {
                order.source == source
                    && ((!order.started && order.kind == CommandKind::Attack)
                        || order
                            .spell
                            .is_some_and(|s| s.dispatch == CastDispatch::Handoff))
            })
            .map(|order| order.id)
    }

    pub(super) fn claim_cast(&mut self, id: ActionId) {
        if let Ok(index) = self.find(id)
            && let Some(spell) = self.queue[index].as_mut().and_then(|o| o.spell.as_mut())
        {
            spell.dispatch.claim();
        }
    }

    pub(super) fn cancelled_before_claim(&self, id: ActionId) -> bool {
        self.find(id)
            .ok()
            .and_then(|index| self.queue[index]?.spell)
            .is_some_and(|s| s.dispatch.cancelled())
    }

    pub(super) fn clear_victory_invulnerability(&mut self) {
        self.battle.clear_victory_invulnerability();
    }

    pub(super) fn take_deaths(&mut self) -> [bool; ACTOR_SLOTS] {
        self.battle.take_deaths()
    }

    pub(super) fn melee_presentation_slots(
        &self,
        id: ActionId,
    ) -> Result<(usize, usize), CommandError> {
        let command = self.queue[self.find(id)?].unwrap();
        if command.kind != CommandKind::Attack || command.markers != Some(AttackMarkers::NATIVE) {
            return Err(CommandError::WrongCommand);
        }
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        Ok((command.source, command.target))
    }

    pub fn set_running(&mut self, running: bool) {
        self.battle.timeline_mut().set_running(running);
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.battle.timeline_mut().set_paused(paused);
    }

    /// Native battle mode 2; distinct from pausing or stopping the meter clock.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn ready_actors(&self) -> impl Iterator<Item = usize> + '_ {
        (0..ACTOR_SLOTS).filter(|&source| {
            self.is_ready(source)
                && (source >= 5
                    || (!self.battle.tactics[source].automatic
                        && self
                            .battle
                            .actor(source)
                            .unwrap()
                            .automatic_control()
                            .is_none()))
        })
    }

    pub(super) fn is_ready(&self, source: usize) -> bool {
        self.active
            && self.battle.actor(source).is_some_and(|actor| {
                actor.vitals.enabled
                    && !actor.vitals.removed
                    && actor.vitals.current.hp > 0
                    && !actor.escaping
                    && !actor.cannot_act()
            })
            && self.battle.timeline().meter(source).is_some_and(|meter| {
                meter.ready >= READY_THRESHOLD && !meter.preparing && !meter.held()
            })
            && !self.source_busy(source)
    }

    pub(super) fn queue_automatic_party_order(
        &mut self,
        source: usize,
        rest: [bool; ACTOR_SLOTS],
        magic: &crate::openpal3::states::magic::MagicState,
        data: &crate::openpal3::loaders::stats::StatsData,
        timed: impl Fn(u32) -> bool,
    ) -> Result<Option<ActionId>, CommandError> {
        use super::automatic::Order;
        if source >= 5 || !self.is_ready(source) {
            return Ok(None);
        }
        let Some(order) = self.battle.party_order(source, rest, magic, data, timed) else {
            return Ok(None);
        };
        let id = match order {
            Order::Attack(target) => {
                self.queue_attack_internal(source, target, Some(AttackMarkers::NATIVE), true)?
            }
            Order::Cast { id, rank, targets } => {
                let spell = data.magic(id).ok_or(CommandError::UnknownEffectLink)?;
                self.insert_party_spell(source, spell, rank, targets, true)?
            }
            Order::Throw {
                id: item_id,
                targets,
            } => self.insert_item_command(source, item_id, targets)?,
        };
        let slot = self.find(id)?;
        self.queue[slot].as_mut().unwrap().automatic = true;
        self.battle.register_party_order(id.task_owner());
        Ok(Some(id))
    }

    pub(super) fn first_ready(&self, idle: [bool; ACTOR_SLOTS]) -> Option<usize> {
        let timeline = self.battle.timeline();
        self.ready_actors().filter(|&slot| idle[slot]).min_by(|&a, &b| {
            timeline.ready_since(a).total_cmp(&timeline.ready_since(b)).then(a.cmp(&b))
        })
    }

    // 0x513b17 opens a manual prompt and returns from the entire slot loop.
    pub(super) fn stop_for_manual_prompt(&mut self, slot: usize) -> bool {
        if slot < 5
            && !self.battle.tactics[slot].automatic
            && self
                .battle
                .actor(slot)
                .is_some_and(|a| a.automatic_control().is_none())
            && self.is_ready(slot)
        {
            self.battle.begin_party_decision();
            return true;
        }
        false
    }

    pub(super) fn first_manual(&self, idle: [bool; ACTOR_SLOTS]) -> Option<usize> {
        self.ready_actors().find(|&slot| slot < 5 && idle[slot])
    }

    #[cfg(test)]
    pub(super) fn consume_recovery_stack(&mut self, id: u32) {
        self.battle.item_bag.consume_one(id);
    }

    #[cfg(test)]
    pub(super) fn use_recovery(
        &mut self,
        source: usize,
        target: usize,
        effect: super::battle::RecoveryEffect,
    ) -> bool {
        if source >= 5
            || target >= 5
            || self
                .battle
                .actor(source)
                .is_none_or(|actor| actor.item_sealed())
            || effect.amounts.into_iter().any(|amount| amount < 0)
            || !self.ready_actors().any(|actor| actor == source)
            || !self.battle.can_receive_recovery(target, effect)
        {
            return false;
        }
        self.battle.apply_recovery(target, effect);
        self.battle.timeline_mut().reset_progress(source);
        true
    }

    // 0x500d50 removes issued commands for each other enabled party
    // member. Orders merely targeting a departing actor are left intact.
    pub(super) fn leave_for_escape(&mut self, slot: usize) {
        debug_assert!(slot < 5);
        for command in &mut self.queue {
            if command.is_some_and(|c| c.source == slot) {
                *command = None;
            }
        }
        self.battle.set_defending(slot, false);
        if slot == 0 {
            self.battle.cancel_protection();
        }
    }

    #[cfg(test)]
    pub(super) fn try_player_escape(&mut self, source: usize) -> Option<bool> {
        if source >= 5 || !self.ready_actors().any(|actor| actor == source) {
            return None;
        }
        let escaped = self.battle.roll_player_escape(source)?;
        self.battle.timeline_mut().reset_progress(source);
        Some(escaped)
    }

    pub fn queue_attack(&mut self, source: usize, target: usize) -> Result<ActionId, CommandError> {
        self.queue_attack_internal(source, target, None, false)
    }

    /// Markers are native actor+0x19f8/0x19fc action-event IDs, not frame
    /// indices, durations or a guessed hit count.
    pub fn queue_attack_with_markers(
        &mut self,
        source: usize,
        target: usize,
        markers: AttackMarkers,
    ) -> Result<ActionId, CommandError> {
        self.queue_attack_internal(source, target, Some(markers), false)
    }

    fn queue_attack_internal(
        &mut self,
        source: usize,
        target: usize,
        markers: Option<AttackMarkers>,
        automatic: bool,
    ) -> Result<ActionId, CommandError> {
        let target_was_dying = self.check_attack(source, target, markers, automatic)?;
        let id = self.insert_command(source, target, CommandKind::Attack)?;
        let slot = self.find(id)?;
        let command = self.queue[slot].as_mut().unwrap();
        command.markers = markers;
        command.automatic = automatic;
        command.target_was_dying = target_was_dying;
        command.attack_mask = self.battle.attack_mask(source, target);
        if !automatic {
            self.remember_melee(source, target);
        }
        Ok(id)
    }

    pub(super) fn validate_attack_command(
        &self,
        source: usize,
        target: usize,
        markers: Option<AttackMarkers>,
    ) -> Result<(), CommandError> {
        self.check_attack(source, target, markers, false).map(|_| ())
    }

    fn check_attack(
        &self,
        source: usize,
        target: usize,
        markers: Option<AttackMarkers>,
        automatic: bool,
    ) -> Result<bool, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        // 0x513fd0 can launch group 11 during the same native queue pass,
        // before HP normalization. Preserve only this already accepted target
        // across the host's deferred start. Hit markers still check enabled.
        let target_was_dying =
            markers == Some(AttackMarkers::NATIVE) && self.battle.pending_death(target);
        self.battle
            .validate_physical(source, target, automatic, target_was_dying)
            .map_err(CommandError::Attack)?;
        let recipient = self.battle.actor(target).unwrap();
        // 0x4f7820 follows the original index on confused single attacks.
        // The row/column filter has already removed departing targets.
        let confused_ally = source >= 5 && target >= 5 && automatic;
        if !recipient.vitals.enabled || (recipient.escaping && !confused_ally) {
            return Err(CommandError::Attack(AttackError::InvalidTarget));
        }
        let actor = self.battle.actor(source).unwrap();
        if source < 5
            && (actor.automatic_control().is_some() || self.battle.tactics[source].automatic)
                != automatic
        {
            return Err(CommandError::NotReady);
        }
        if markers.is_none() && source < 5 && actor.hit_divisor > 1 {
            return Err(CommandError::UnsupportedMultiHit);
        }
        if markers.is_some() {
            if actor.magic_sword && actor.magic_sword_charge.is_none() {
                return Err(CommandError::UnsupportedMagicSword);
            }
            // Seven is the maximum divisor in the shipped weapon catalog.
            if source == 2 && actor.hit_divisor > 7 {
                return Err(CommandError::UnsupportedMultiHit);
            }
        }
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        let meter = self.battle.timeline().meter(source).unwrap();
        if meter.ready < READY_THRESHOLD || meter.preparing || meter.held() {
            return Err(CommandError::NotReady);
        }
        Ok(target_was_dying)
    }

    pub fn queue_defend(&mut self, source: usize) -> Result<ActionId, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        self.validate_defend(source).map_err(CommandError::Attack)?;
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let id = self.insert_command(source, source, CommandKind::Defend)?;
        self.remember_defense(source);
        Ok(id)
    }

    pub fn queue_enemy_spell(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        spell_id: u32,
        targets: SpellTargets,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<ActionId, CommandError> {
        self.insert_enemy_spell(source, profile, spell_id, targets, data, false)
    }

    fn insert_enemy_spell(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        spell_id: u32,
        targets: SpellTargets,
        data: &crate::openpal3::loaders::stats::StatsData,
        confused: bool,
    ) -> Result<ActionId, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        self.battle
            .validate_enemy_spell(source, profile, spell_id, targets, data, true, confused)
            .map_err(CommandError::Spell)?;
        let rank =
            enemy_spell_rank(data, profile.role_id, spell_id).map_err(CommandError::Spell)?;
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let id = self.insert_command(source, source, CommandKind::Spell)?;
        let slot = self.find(id)?;
        let command = self.queue[slot].as_mut().unwrap();
        command.automatic = confused;
        command.spell = Some(PendingSpell {
            profile: Some(*profile),
            kind: CastKind::Magic,
            spell_id,
            rank,
            targets,
            dispatch: Default::default(),
            presentation: None,
        });
        Ok(id)
    }

    pub fn queue_enemy_offensive_with_rest(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<Option<ActionId>, CommandError> {
        self.queue_enemy_offensive_with_markers(source, profile, at_rest, data, None)
    }

    pub(super) fn queue_enemy_offensive_with_markers(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
        markers: Option<AttackMarkers>,
    ) -> Result<Option<ActionId>, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let choice = self
            .battle
            .choose_enemy_offensive_action(source, profile, at_rest, data)
            .map_err(CommandError::Ai)?;
        let control = self.battle.actor(source).unwrap().automatic_control();
        match choice {
            Some(EnemyAction::Physical { target }) => {
                self.queue_selected_enemy_attack(source, target, markers, control.is_some())
            }
            Some(EnemyAction::Spell { spell_id, target }) => {
                let recovering = data
                    .magic(spell_id)
                    .is_some_and(super::magic::enemy_hp_recovery);
                let targets = target.map_or_else(
                    || {
                        SpellTargets::Group(std::array::from_fn(|slot| {
                            // 0x4f0830 includes full and fallen allies too.
                            // They retain their position in the RNG sequence.
                            (slot >= 5) == recovering
                                && self.battle.actor(slot).is_some_and(|a| !a.vitals.removed)
                        }))
                    },
                    SpellTargets::Single,
                );
                // The original roster owns 7711, not its five outcomes.
                // Authorize the rolled spell on this pending order only.
                let mut order = *profile;
                if super::magic::POISON_CHOICES.contains(&spell_id)
                    && !order.spells.contains(&spell_id)
                    && let Some(slot) = order
                        .spells
                        .iter_mut()
                        .find(|id| **id == super::magic::POISON_SELECTOR)
                {
                    *slot = spell_id;
                }
                let confused = control == Some(super::automatic::Control::Confused);
                self.insert_enemy_spell(source, &order, spell_id, targets, data, confused)
                    .map(Some)
            }
            None => Ok(None),
        }
    }

    pub fn queue_enemy_physical(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
    ) -> Result<Option<ActionId>, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        if self
            .queue
            .iter()
            .flatten()
            .any(|command| command.started && !command.presentation_done)
        {
            return Err(CommandError::Ai(AiError::UnsupportedPresentation));
        }
        self.queue_enemy_physical_with_rest(source, profile, [true; ACTOR_SLOTS])
    }

    /// Rest predicates must come from current actor positions, not queue/busy flags.
    pub fn queue_enemy_physical_with_rest(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
    ) -> Result<Option<ActionId>, CommandError> {
        self.queue_enemy_physical_with_markers(source, profile, at_rest, None)
    }

    pub(super) fn queue_enemy_physical_with_markers(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
        markers: Option<AttackMarkers>,
    ) -> Result<Option<ActionId>, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let choice = self
            .battle
            .choose_enemy_physical_with_rest(source, profile, at_rest)
            .map_err(CommandError::Ai)?;
        let automatic = self
            .battle
            .actor(source)
            .unwrap()
            .automatic_control()
            .is_some();
        match choice {
            Some(target) => self.queue_selected_enemy_attack(source, target, markers, automatic),
            None => Ok(None),
        }
    }

    fn queue_selected_enemy_attack(
        &mut self,
        source: usize,
        target: usize,
        markers: Option<AttackMarkers>,
        automatic: bool,
    ) -> Result<Option<ActionId>, CommandError> {
        // 0x513fd0 refuses to build group 11 when an entire row or column
        // disappeared. The selection RNG stays consumed and the meter is full.
        if self.battle.attack_mask(source, target) == 0 {
            return Ok(None);
        }
        self.queue_attack_internal(source, target, markers, automatic)
            .map(Some)
    }

    /// Native command handlers run before the meter update (0x513060).
    /// Starting melee holds the actor and clears both meters (0x513fd0).
    pub fn advance_to(&mut self, now: f32) -> Result<Vec<CommandEvent>, CommandError> {
        self.advance_to_with_turns(now, self.processed_turns)
    }

    /// Host snapshots of native actor+0x590, NOT meter readiness-crossing counts.
    /// Full status/turn processing and its idle/UI/round-limit gates are separate.
    pub fn advance_to_with_turns(
        &mut self,
        now: f32,
        processed_turns: [i32; ACTOR_SLOTS],
    ) -> Result<Vec<CommandEvent>, CommandError> {
        self.advance_to_with_casting_signals(now, processed_turns, [false; ACTOR_SLOTS])
    }

    /// Silence is the host's actual native condition-15 snapshot, not an
    /// animation completion flag. Unsupported general status timing is separate.
    pub fn advance_to_with_casting_signals(
        &mut self,
        now: f32,
        processed_turns: [i32; ACTOR_SLOTS],
        silenced: [bool; ACTOR_SLOTS],
    ) -> Result<Vec<CommandEvent>, CommandError> {
        self.advance_clock(now, processed_turns, silenced, true)
    }

    pub(super) fn advance_trial_clock(
        &mut self,
        now: f32,
        advance_readiness: bool,
    ) -> Result<Vec<CommandEvent>, CommandError> {
        self.advance_clock(
            now,
            self.processed_turns,
            [false; ACTOR_SLOTS],
            advance_readiness,
        )
    }

    fn advance_clock(
        &mut self,
        now: f32,
        processed_turns: [i32; ACTOR_SLOTS],
        silenced: [bool; ACTOR_SLOTS],
        advance_readiness: bool,
    ) -> Result<Vec<CommandEvent>, CommandError> {
        if !now.is_finite() || now < self.battle.timeline().time() {
            return Err(CommandError::InvalidClock);
        }
        self.processed_turns = processed_turns;
        let mut events = vec![];
        for slot in 0..self.queue.len() {
            let Some(mut command) = self.queue[slot] else {
                continue;
            };
            if command.source == 0
                && self.battle.protection_owns_actor()
                && (!command.started || command.spell.is_some_and(|spell| !spell.ready()))
            {
                // Group 18 owns the actor's playback, not its meter.
                continue;
            }
            if command.kind == CommandKind::Spell {
                if self.try_combine(slot, command, &mut events)? {
                    continue;
                }
                self.advance_spell_preparation(
                    slot,
                    command,
                    silenced[command.source],
                    &mut events,
                );
                continue;
            }
            if command.started {
                if command.kind == CommandKind::Defend {
                    self.expire_defend(slot, command, &mut events);
                }
                continue;
            }
            if command.kind == CommandKind::Confirm {
                // 0x5158f0 consumes the turn on a changed selection only.
                self.battle.timeline_mut().reset_progress(command.source);
                self.queue[slot] = None;
                continue;
            }
            if command.kind == CommandKind::Attack {
                // The single index is authoritative. Rows and columns
                // carry -1 and require one eligible bit in the saved mask.
                let anchor = (command.retained_anchor || self.battle.single_weapon(command.source))
                    .then_some(command.target);
                let mask = std::array::from_fn(|i| command.attack_mask & (1 << i) != 0);
                if !self.battle.packet_has_target(anchor, mask) {
                    self.battle.timeline_mut().hold_actor(command.source, false);
                    self.queue[slot] = None;
                    events.push(CommandEvent::Cancelled {
                        id: command.id,
                        reason: AttackError::InvalidTarget,
                    });
                    continue;
                }
            }
            // 0x513fd0 tests the captured packet, then 0x4eea70 may
            // convert it to a combined action even if the victim moved.
            if self.try_combine(slot, command, &mut events)? {
                continue;
            }
            let validation =
                match command.kind {
                    // 0x4f7820 accepts a saved index even after the
                    // recipient has left. Hit gates still run at the marker.
                    CommandKind::Attack
                        if command.retained_anchor
                            || command.markers == Some(AttackMarkers::NATIVE) =>
                    {
                        if !self.battle.actor(command.source).is_some_and(|a| {
                            a.vitals.enabled && !a.cannot_act() && !a.vitals.removed
                        }) {
                            Err(AttackError::InvalidActor)
                        } else {
                            self.battle.validate_effect_pair(
                                command.source,
                                command.target,
                                command.automatic,
                            )
                        }
                    }
                    CommandKind::Attack => self.battle.validate_physical(
                        command.source,
                        command.target,
                        command.automatic,
                        command.target_was_dying,
                    ),
                    CommandKind::Defend => self.validate_defend(command.source),
                    CommandKind::Confirm | CommandKind::Spell => unreachable!(),
                };
            if let Err(reason) = validation {
                self.queue[slot] = None;
                events.push(CommandEvent::Cancelled {
                    id: command.id,
                    reason,
                });
                continue;
            }
            self.battle
                .timeline_mut()
                .hold_actor(command.source, command.kind == CommandKind::Attack);
            self.battle.timeline_mut().reset_progress(command.source);
            command.started = true;
            command.captured_turn = self.processed_turns[command.source];
            self.queue[slot] = Some(command);
            match command.kind {
                CommandKind::Attack => events.push(CommandEvent::Started {
                    id: command.id,
                    source: command.source,
                    target: command.target,
                }),
                CommandKind::Defend => {
                    events.push(CommandEvent::DefendStarted {
                        id: command.id,
                        source: command.source,
                    });
                    self.expire_defend(slot, command, &mut events);
                }
                CommandKind::Confirm | CommandKind::Spell => unreachable!(),
            }
        }
        let frozen = self.combination_active();
        let enabled = std::array::from_fn(|slot| {
            // 0x4db5c0 gates on +241 and +242. Leaving/removed do not
            // stop accumulation by themselves. The separate hold still does.
            !frozen
                && self
                    .battle
                    .actor(slot)
                    .is_some_and(|actor| actor.vitals.enabled)
        });
        assert!(
            self.battle
                .timeline_mut()
                .advance_with_readiness(now, enabled, advance_readiness)
        );
        // 0x5137f0 scans once, before 0x4db5c0. A charge filled by this
        // tick is eligible for dispatch on the next scan only.
        Ok(events)
    }

    fn advance_spell_preparation(
        &mut self,
        slot: usize,
        mut command: PendingCommand,
        silenced: bool,
        events: &mut Vec<CommandEvent>,
    ) {
        let mut spell = command.spell.unwrap();
        if spell.ready() {
            return;
        }
        if spell.dispatch == CastDispatch::Handoff {
            // 0x514ae0 owns the actor and clears the meters before this
            // scan's clock update. The external action handle stays stable.
            self.battle.timeline_mut().hold_actor(command.source, true);
            self.battle.timeline_mut().reset_progress(command.source);
            spell.dispatch = CastDispatch::Unclaimed;
            command.spell = Some(spell);
            self.queue[slot] = Some(command);
            events.push(CommandEvent::SpellReady {
                id: command.id,
                source: command.source,
                spell_id: spell.spell_id,
            });
            return;
        }
        if matches!(spell.kind, CastKind::Sword | CastKind::Combined) {
            self.start_technique(slot, command, spell, events);
            return;
        }
        if spell.kind == CastKind::Item {
            // 0x514fe0 creates group 17 before subtracting the item. Two
            // ready actors may both have chosen the last copy. The second
            // subtraction fails but does not cancel the already queued hit.
            let source = command.source;
            self.battle.timeline_mut().hold_actor(source, true);
            self.battle.timeline_mut().reset_progress(source);
            if self.battle.item_bag.spend_attack_item(spell.spell_id) {
                events.push(CommandEvent::AttackItemSpent {
                    source,
                    item_id: spell.spell_id,
                });
            }
            command.started = true;
            spell.dispatch = CastDispatch::Unclaimed;
            command.spell = Some(spell);
            self.queue[slot] = Some(command);
            events.push(CommandEvent::SpellReady {
                id: command.id,
                source,
                spell_id: spell.spell_id,
            });
            return;
        }
        // 0x514d60 goes straight to group 16 once the combination
        // test has failed. Only 0x514870 requires a charged meter.
        if spell.kind == CastKind::Skill {
            let source = command.source;
            self.battle.timeline_mut().hold_actor(source, true);
            self.battle.timeline_mut().reset_progress(source);
            command.started = true;
            spell.dispatch = CastDispatch::Unclaimed;
            command.spell = Some(spell);
            self.queue[slot] = Some(command);
            events.push(CommandEvent::SpellPreparing {
                id: command.id,
                source,
                spell_id: spell.spell_id,
            });
            events.push(CommandEvent::SpellReady {
                id: command.id,
                source,
                spell_id: spell.spell_id,
            });
            return;
        }
        // 0x514870 reads the meters and silence. Control and death
        // normally reset the meters upstream in 0x513840/0x4f3e20.
        // 0x500220 checks enabled and current MP when the group runs.
        if !command.started {
            let meter = self.battle.timeline().meter(command.source).unwrap();
            if meter.ready < READY_THRESHOLD {
                self.queue[slot] = None;
                events.push(CommandEvent::SpellCancelled {
                    id: command.id,
                    reason: SpellCancelReason::Interrupted,
                });
                return;
            }
            let speed = self
                .battle
                .actor(command.source)
                .unwrap()
                .effective_attributes()
                .speed;
            begin_preparation(
                self.battle.timeline_mut(),
                command.source,
                speed,
                spell.rank,
            );
            command.started = true;
            events.push(CommandEvent::SpellPreparing {
                id: command.id,
                source: command.source,
                spell_id: spell.spell_id,
            });
        }
        let reason = if self.enemies_disabled() {
            Some(SpellCancelReason::EnemiesDefeated)
        } else if spell.kind == CastKind::Magic
            && (silenced || self.battle.actor(command.source).unwrap().silenced())
        {
            self.battle.timeline_mut().reset_progress(command.source);
            self.battle.timeline_mut().hold_actor(command.source, false);
            Some(SpellCancelReason::Silenced)
        } else {
            let meter = self.battle.timeline().meter(command.source).unwrap();
            if spell.kind == CastKind::Magic && meter.action >= READY_THRESHOLD {
                // 0x515b20 allocates before 0x515c50 frees the old entry.
                // An earlier hole defers the handoff by one full callback scan.
                if let Some(next) = self.queue.iter().position(Option::is_none) {
                    spell.dispatch = CastDispatch::Handoff;
                    command.spell = Some(spell);
                    self.queue[next] = Some(command);
                } else {
                    events.push(CommandEvent::SpellCancelled {
                        id: command.id,
                        reason: SpellCancelReason::Interrupted,
                    });
                }
                self.queue[slot] = None;
                return;
            }
            if !meter.preparing {
                Some(SpellCancelReason::Interrupted)
            } else {
                None
            }
        };
        if let Some(reason) = reason {
            self.queue[slot] = None;
            events.push(CommandEvent::SpellCancelled {
                id: command.id,
                reason,
            });
        } else {
            command.spell = Some(spell);
            self.queue[slot] = Some(command);
        }
    }

    /// 0x4fd3d0 copies the highlighted recipients for both single and
    /// area commands. Automatic and rebuilt masks use 0x4f0830 separately.
    pub(super) fn queue_party_item(
        &mut self,
        source: usize,
        item: &fileformats::pal3::gdb::ItemDefinition,
        selected: Option<usize>,
    ) -> Result<ActionId, CommandError> {
        if !self.ready_actors().any(|slot| slot == source)
            || !self.battle.item_bag.usable_item(item.id)
        {
            return Err(CommandError::NotReady);
        }
        let highlighted = self
            .battle
            .party_item_targets(source, item)
            .ok_or(CommandError::Spell(SpellError::InvalidTarget))?;
        let targets = match (item.use_scope, selected) {
            (1 | 3, Some(slot)) if highlighted.get(slot) == Some(&true) => {
                SpellTargets::Single(slot)
            }
            (2 | 4, None) if highlighted.contains(&true) => SpellTargets::Group(highlighted),
            _ => return Err(CommandError::Spell(SpellError::InvalidTarget)),
        };
        let id = self.insert_item_command(source, item.id, targets)?;
        self.remember_cast(source, item.id, targets, true);
        Ok(id)
    }

    fn insert_item_command(
        &mut self,
        source: usize,
        item: u32,
        targets: SpellTargets,
    ) -> Result<ActionId, CommandError> {
        let id = self.insert_command(source, source, CommandKind::Spell)?;
        let slot = self.find(id)?;
        self.queue[slot].as_mut().unwrap().spell = Some(PendingSpell {
            profile: None,
            kind: CastKind::Item,
            spell_id: item,
            rank: 0,
            targets,
            dispatch: Default::default(),
            presentation: None,
        });
        Ok(id)
    }

    pub(super) fn queue_party_spell(
        &mut self,
        source: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        rank: u8,
        targets: SpellTargets,
    ) -> Result<ActionId, CommandError> {
        if source >= 5 || !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let id = self.insert_party_spell(source, spell, rank, targets, false)?;
        self.remember_cast(source, spell.id, targets, false);
        Ok(id)
    }

    fn insert_party_spell(
        &mut self,
        source: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        rank: u8,
        targets: SpellTargets,
        automatic: bool,
    ) -> Result<ActionId, CommandError> {
        let actor = self.battle.actor(source).unwrap();
        if spell.kind != 0 && actor.silenced() {
            return Err(CommandError::Spell(SpellError::Silenced));
        }
        if actor.vitals.current.mp < spell.mp_cost || actor.vitals.current.qi < spell.qi_cost {
            return Err(CommandError::Spell(SpellError::InsufficientMp));
        }
        if !self.battle.party_extra_available(source, spell) {
            return Err(CommandError::Spell(SpellError::UnsupportedPrerequisite));
        }
        let eligible = self.battle.manual_spell_targets(spell);
        let valid = match (spell.target_mode, targets) {
            // 0x4d8760 has already selected its recipient. A confused
            // caster can heal an opponent or use a reviver on a living ally.
            (1, SpellTargets::Single(target)) if automatic => self.battle.actor(target).is_some(),
            (2, SpellTargets::Group(mask)) if automatic => {
                mask.contains(&true)
                    && mask.iter().enumerate().all(|(i, &selected)| {
                        selected
                            == (i < 5 && self.battle.actor(i).is_some_and(|a| !a.vitals.removed))
                    })
            }
            (3, SpellTargets::Single(target)) if automatic => self
                .battle
                .actor(target)
                .is_some_and(|a| a.vitals.enabled && !a.vitals.removed && a.vitals.current.hp > 0),
            (4, SpellTargets::Group(mask)) if automatic => {
                mask.contains(&true)
                    && mask.iter().enumerate().all(|(i, &selected)| {
                        selected
                            == (i >= 5 && self.battle.actor(i).is_some_and(|a| !a.vitals.removed))
                    })
            }
            (1 | 3, SpellTargets::Single(target)) => eligible.get(target) == Some(&true),
            (2 | 4, SpellTargets::Group(mask)) => eligible.contains(&true) && mask == eligible,
            _ => false,
        };
        if !valid {
            return Err(CommandError::Spell(SpellError::InvalidTarget));
        }
        self.insert_preselected_spell(source, spell.id, spell.kind == 0, rank, targets)
    }

    pub(super) fn spell_action(&self, id: ActionId) -> Result<(usize, u32), CommandError> {
        let command = self.queue[self.find(id)?].unwrap();
        let spell = command.spell.ok_or(CommandError::WrongCommand)?;
        Ok((command.source, spell.spell_id))
    }

    pub(super) fn spell_targets(&self, id: ActionId) -> Option<SpellTargets> {
        Some(self.queue[self.find(id).ok()?]?.spell?.targets)
    }

    /// Start the timed presentation after SpellReady. The host
    /// must provide actual effect-cache timing, not infer it from animation length.
    pub fn start_spell_presentation(
        &mut self,
        id: ActionId,
        timing: SpellTiming,
    ) -> Result<(), CommandError> {
        let slot = self.find(id)?;
        let command = self.queue[slot].as_mut().unwrap();
        let spell = command.spell.as_mut().ok_or(CommandError::WrongCommand)?;
        if !spell.ready() {
            return Err(CommandError::NotStarted);
        }
        if spell.presentation.is_some() {
            return Err(CommandError::Busy);
        }
        if !timing.valid() {
            return Err(CommandError::InvalidSpellTiming);
        }
        let presentation = SpellPresentation::new(timing);
        spell.presentation = Some(match spell.kind {
            CastKind::Magic => presentation,
            CastKind::Combined => presentation.combined(),
            CastKind::Skill | CastKind::Item | CastKind::Sword => presentation.committed(),
        });
        self.battle.timeline_mut().hold_actor(command.source, true);
        self.battle.timeline_mut().reset_progress(command.source);
        Ok(())
    }

    pub fn start_authored_spell_presentation(
        &mut self,
        id: ActionId,
        links: &fileformats::pal3::effect_link::EffectLinks,
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<SpellPresentationPlan, CommandError> {
        let slot = self.find(id)?;
        let spell = self.queue[slot]
            .unwrap()
            .spell
            .ok_or(CommandError::WrongCommand)?;
        let link = links
            .get(spell.spell_id)
            .ok_or(CommandError::UnknownEffectLink)?;
        let animation = match spell.profile {
            Some(profile) => enemy_cast_animation(data, profile.role_id, spell.spell_id)
                .map_err(CommandError::Spell)?,
            None => match spell.kind {
                CastKind::Item if matches!(spell.spell_id, 6201..=6204 | 6209..=6213) => {
                    super::weapons::MEDICINE_CLIP
                }
                CastKind::Item => super::weapons::THROW_CLIP,
                CastKind::Skill if spell.spell_id == 4101 => super::weapons::STEAL_CLIP,
                CastKind::Skill => super::weapons::SKILL_CLIP,
                CastKind::Sword => super::weapons::SWORD_CLIP,
                CastKind::Combined => "",
                CastKind::Magic => "z06",
            },
        };
        self.start_spell_presentation(
            id,
            SpellTiming {
                first_visual: link.stages[0].start_time,
                second_visual: link.stages[1].start_time,
                // 0x4fff60 waits for the first visual handle to retire. The
                // link's ordinary +0x1c damage timestamp is never read there.
                effect: if spell.kind == CastKind::Sword {
                    link.stages[0].start_time
                } else {
                    link.effect_time
                },
            },
        )?;
        Ok(SpellPresentationPlan {
            animation,
            stages: link
                .stages
                .map(|stage| (stage.effect_id != -1).then_some(stage)),
        })
    }

    /// Forward the current group's callback with its real idle/validity signals.
    /// Magic costs and damage occur here. Group 17 already spent the item at dispatch.
    pub fn advance_spell_presentation(
        &mut self,
        id: ActionId,
        elapsed: f32,
        signals: SpellAnimationSignals,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<CastingReport, CommandError> {
        self.advance_cast_with_visual(id, elapsed, signals, at_rest, data, |_| false)
    }

    pub(super) fn advance_cast_with_visual(
        &mut self,
        id: ActionId,
        elapsed: impl Into<f64>,
        signals: SpellAnimationSignals,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
        wait_for_visual: impl FnOnce(bool) -> bool,
    ) -> Result<CastingReport, CommandError> {
        let slot = self.find(id)?;
        let command = self.queue[slot].unwrap();
        let mut spell = command.spell.ok_or(CommandError::WrongCommand)?;
        spell.dispatch.claim();
        let presentation = spell
            .presentation
            .as_mut()
            .ok_or(CommandError::NotStarted)?;
        let actor = self.battle.actor(command.source).unwrap();
        let definition = if matches!(spell.kind, CastKind::Item | CastKind::Combined) {
            None
        } else {
            Some(
                data.magic(spell.spell_id)
                    .ok_or(CommandError::Spell(SpellError::UnknownSpell))?,
            )
        };
        // During 0x4ffa90 the actor task is enqueued before the last idle
        // check. A zero link time for 4101 cannot steal in that same scan.
        let just_queued = !presentation.started();
        let step = presentation
            .advance_with_visual(
                elapsed,
                SpellPresentationSignals {
                    group_valid: signals.group_valid,
                    actor_idle: signals.actor_idle,
                    aborted: signals.aborted || spell.dispatch.cancelled(),
                    actor_enabled: actor.vitals.enabled,
                    affordable: spell.kind != CastKind::Magic
                        || definition.is_none_or(|definition| {
                            // 0x500220 rechecks MP and +242. Removed and
                            // manual prerequisites were tested at admission.
                            actor.vitals.current.mp >= definition.mp_cost
                        }),
                },
                |start| {
                    let waiting = wait_for_visual(start);
                    // 0x4ffa90 defers 4101 until both the effect mark and
                    // the end of the caster's motion. A steal is never retried.
                    waiting
                        || (spell.kind == CastKind::Skill
                            && spell.spell_id == 4101
                            && (just_queued || !signals.actor_idle))
                },
            )
            .ok_or(CommandError::InvalidClock)?;
        let effect = if !step.apply_effect {
            None
        } else if spell.kind == CastKind::Combined {
            let rule = self
                .battle
                .combinations
                .iter()
                .find(|rule| rule.id == spell.spell_id)
                .cloned()
                .ok_or(CommandError::UnknownEffectLink)?;
            Some(
                self.battle
                    .resolve_party_combined(command.source, &rule, spell.targets)
                    .map_err(CommandError::Spell)?,
            )
        } else if let Some(definition) = definition {
            Some(
                match &spell.profile {
                    Some(profile) => self.battle.resolve_enemy_spell_packet(
                        command.source,
                        profile,
                        spell.spell_id,
                        spell.targets,
                        at_rest,
                        data,
                        command.automatic,
                    ),
                    None if spell.kind == CastKind::Sword => self.battle.resolve_party_sword(
                        command.source,
                        definition,
                        spell.targets,
                        self.battle.sword_cultivation,
                    ),
                    None => self.battle.resolve_party_spell_with_notice(
                        command.source,
                        definition,
                        spell.targets,
                        at_rest,
                        command.automatic,
                        self.theft_notice_available,
                    ),
                }
                .map_err(CommandError::Spell)?,
            )
        } else {
            let item = data
                .item(spell.spell_id)
                .ok_or(CommandError::UnknownEffectLink)?;
            Some(
                self.battle
                    .resolve_attack_item(command.source, item, spell.targets, at_rest),
            )
        };
        if command.source < 5 && spell.kind == CastKind::Magic && effect.is_some() {
            self.battle
                .record_party_cast(command.source, spell.spell_id);
        }
        if let Some(report) = &effect {
            if spell.kind == CastKind::Item && spell.spell_id == 6114 {
                // 0x4f20e9 is called once for each resolved enemy slot.
                for target in report.targets.iter().filter(|t| !t.missed) {
                    self.queue_ghost_escape(command.source, target.target)?;
                }
            }
            if let Some((id, count)) = report.stolen_item {
                self.battle.item_bag.receive(id, count, data);
            }
            for &(slot, _) in &report.summons {
                self.discard_slot_orders(slot);
            }
        }
        self.queue[slot].as_mut().unwrap().spell = Some(spell);
        self.discard_replaced_actor_orders();
        Ok(CastingReport {
            presentation: step,
            effect,
        })
    }

    pub fn rounds(&self) -> i32 {
        self.rounds
    }

    pub fn processed_turns(&self) -> [i32; ACTOR_SLOTS] {
        self.processed_turns
    }

    pub fn set_max_rounds(&mut self, max_rounds: i32) {
        self.max_rounds = max_rounds;
    }

    /// The resident command sees the previous frame’s meter crossings.
    /// 0x513840/0x4ecb20 accept at most one crossing per idle present actor.
    /// The native round counter advances only on accepted slot-10 turns.
    pub fn accept_turns(&mut self, gates: TurnGates) -> Result<TurnReport, TurnError> {
        self.accept_turns_in_order(gates, |_, _| Ok(true))
    }

    // 0x5138a7 visits each slot once. Select before the next actor's
    // expiry, escape and summon checks can consume any random draws.
    pub(super) fn accept_turns_in_order(
        &mut self,
        gates: TurnGates,
        mut dispatch: impl FnMut(&mut Self, usize) -> Result<bool, CommandError>,
    ) -> Result<TurnReport, TurnError> {
        let mut report = TurnReport {
            turns: vec![],
            round_limit_reached: false,
            departures: [false; ACTOR_SLOTS],
        };
        if !self.active || !gates.external_mode_allows_turns || self.enemies_disabled() {
            return Ok(report);
        }
        if gates.ui_open {
            self.battle.timeline_mut().set_paused(true);
            return Ok(report);
        }
        for slot in 0..ACTOR_SLOTS {
            if gates.actor_idle[slot]
                && self.rounds < self.max_rounds
                && self
                    .battle
                    .timeline()
                    .meter(slot)
                    .is_some_and(|meter| self.processed_turns[slot] < meter.ready_crossings)
                && self.battle.actor(slot).is_some_and(|actor| {
                    !actor.vitals.removed
                        && (actor.unsupported_equipment || actor.unsupported_turn_effects)
                })
            {
                return Err(TurnError::UnsupportedActor(slot));
            }
        }
        for slot in 0..ACTOR_SLOTS {
            if !gates.actor_idle[slot]
                || self
                    .battle
                    .actor(slot)
                    .is_none_or(|actor| actor.vitals.removed)
            {
                continue;
            }
            // +597 prevents a second roll. +598 belongs to 0x50f590,
            // independently of older attacks still targeting this slot.
            if self.battle.actor(slot).unwrap().escaping {
                continue;
            }
            if self.rounds >= self.max_rounds {
                report.round_limit_reached = true;
                self.battle.timeline_mut().set_paused(true);
                break;
            }
            if self.processed_turns[slot]
                < self.battle.timeline().meter(slot).unwrap().ready_crossings
            {
                self.processed_turns[slot] = self.processed_turns[slot].wrapping_add(1);
                if slot == 10 {
                    self.rounds = self.rounds.wrapping_add(1);
                }
                let hidden = self.battle.actor(slot).unwrap().fire_hidden();
                let poison = self.battle.process_turn_effects(slot).unwrap();
                let fire_hide_expired = hidden && !self.battle.actor(slot).unwrap().fire_hidden();
                self.discard_replaced_actor_orders();
                self.battle.roll_enemy_departure(slot);
                let started_departure = self.battle.actor(slot).unwrap().escaping;
                if started_departure {
                    // 0x513aa3 -> 0x4db750 before 0x4db5c0, without a hold.
                    self.battle.timeline_mut().reset_progress(slot);
                    report.departures[slot] = true;
                }
                let processed = self.processed_turns[slot];
                let summoned = self.battle.special_turn(slot, processed);
                if let Some(destination) = summoned {
                    self.discard_slot_orders(destination);
                }
                report.turns.push(AcceptedTurn {
                    source: slot,
                    processed,
                    poison,
                    fire_hide_expired,
                    started_departure,
                    summoned,
                });
            }
            // 0x513925 tests 17/14 after expiry and poison. A new effect
            // can also land on an already full meter with no new crossing.
            if self.battle.actor(slot).unwrap().cannot_act()
                && self.battle.timeline().meter(slot).is_some_and(|meter| {
                    meter.ready >= READY_THRESHOLD && !meter.preparing && !meter.held()
                })
            {
                self.battle.timeline_mut().reset_progress(slot);
            }
            if !dispatch(self, slot).map_err(|error| TurnError::Order { slot, error })? {
                break;
            }
        }
        Ok(report)
    }

    pub(super) fn finish_enemy_departure(&mut self, slot: usize) -> bool {
        self.battle.finish_enemy_departure(slot)
    }

    fn enemies_disabled(&self) -> bool {
        !(5..ACTOR_SLOTS).any(|slot| {
            self.battle.actor(slot).is_some_and(|actor| actor.vitals.enabled && !actor.vitals.removed)
        })
    }

    /// The animation host calls this on the game thread at the native hit marker.
    /// IDs prevent late/duplicate callbacks from damaging a subsequent action.
    pub fn hit(&mut self, id: ActionId) -> Result<AttackReport, CommandError> {
        self.hit_with_theft_notice(id, || true)
    }

    pub fn hit_with_theft_notice(
        &mut self,
        id: ActionId,
        allocate_notice: impl FnMut() -> bool,
    ) -> Result<AttackReport, CommandError> {
        let slot = self.find(id)?;
        let mut command = self.queue[slot].unwrap();
        if command.kind != CommandKind::Attack {
            return Err(CommandError::WrongCommand);
        }
        if command.markers.is_some() {
            return Err(CommandError::WrongCommand);
        }
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        if command.hit_consumed {
            return Err(CommandError::HitAlreadyConsumed);
        }
        command.hit_consumed = true;
        self.queue[slot] = Some(command);
        let result = self.battle
            .resolve_command_hit(command.source, command.target, command.automatic, allocate_notice)
            .map_err(CommandError::Attack);
        self.discard_replaced_actor_orders();
        result
    }

    pub fn hit_frame(
        &mut self,
        id: ActionId,
        frame: i32,
    ) -> Result<Vec<AttackReport>, CommandError> {
        self.hit_frame_with_theft_notice(id, frame, || true)
    }

    /// Forward event IDs only from the currently active native animation group;
    /// its invalidation must cancel this action. A matching event dispatches
    /// its complete batch before delayed death/removal can run.
    pub fn hit_frame_with_theft_notice(
        &mut self,
        id: ActionId,
        frame: i32,
        allocate_notice: impl FnMut() -> bool,
    ) -> Result<Vec<AttackReport>, CommandError> {
        let slot = self.find(id)?;
        let mut command = self.queue[slot].unwrap();
        if command.kind != CommandKind::Attack {
            return Err(CommandError::WrongCommand);
        }
        let markers = command.markers.ok_or(CommandError::WrongCommand)?;
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        let matched =
            u8::from(frame == markers.primary) | (u8::from(frame == markers.secondary) << 1);
        if matched == 0 {
            return Ok(vec![]);
        }
        if command.consumed_markers & matched != 0 {
            return Err(CommandError::HitAlreadyConsumed);
        }
        command.consumed_markers |= matched;
        self.queue[slot] = Some(command);
        self.battle.advance_magic_sword_charge(command.source);
        let actor = self.battle.actor(command.source).unwrap();
        let count = if command.source >= 5 && frame != markers.primary {
            0
        } else if command.source == 2 {
            if frame == markers.primary && actor.weapon_subtype == 5 {
                0
            } else {
                actor.hit_divisor.max(1) as usize
            }
        } else {
            1
        };
        if count == 0 {
            return Ok(vec![]);
        }
        let result = self
            .battle
            .resolve_captured_hits(
                command.source,
                command.target,
                command.automatic,
                command.attack_mask,
                count,
                self.target_at_rest,
                allocate_notice,
            )
            .map_err(CommandError::Attack);
        self.discard_replaced_actor_orders();
        result
    }

    /// Native group completion releases the actor without resetting meters again.
    /// A completed/aborted animation need not have produced a hit.
    /// Defend completion ends presentation only; its guard command remains active.
    pub fn complete(&mut self, id: ActionId) -> Result<(), CommandError> {
        let slot = self.find(id)?;
        let mut command = self.queue[slot].unwrap();
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        if command.kind == CommandKind::Spell && command.spell.unwrap().presentation.is_none() {
            return Err(CommandError::NotStarted);
        }
        if command.kind == CommandKind::Defend {
            if command.presentation_done {
                return Err(CommandError::PresentationAlreadyCompleted);
            }
            command.presentation_done = true;
            self.queue[slot] = Some(command);
            return Ok(());
        }
        self.battle.timeline_mut().hold_actor(command.source, false);
        self.queue[slot] = None;
        Ok(())
    }

    pub fn cancel(&mut self, id: ActionId) -> Result<(), CommandError> {
        let slot = self.find(id)?;
        let command = self.queue[slot].unwrap();
        if command.kind == CommandKind::Defend && command.started {
            self.battle.set_defending(command.source, false);
        } else if command.kind == CommandKind::Spell && command.started {
            let spell = command.spell.unwrap();
            if spell.presentation.is_some() || spell.ready() {
                self.battle.timeline_mut().hold_actor(command.source, false);
            } else {
                self.battle.timeline_mut().cancel_action(command.source);
            }
        } else if command.kind == CommandKind::Attack && command.started {
            self.battle.timeline_mut().hold_actor(command.source, false);
        }
        self.queue[slot] = None;
        Ok(())
    }

    /// Called at the native defend animation's activation signal (0x50ee64).
    pub fn activate_defend(&mut self, id: ActionId) -> Result<(), CommandError> {
        let slot = self.find(id)?;
        let mut command = self.queue[slot].unwrap();
        if command.kind != CommandKind::Defend {
            return Err(CommandError::WrongCommand);
        }
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        if command.presentation_done {
            return Err(CommandError::PresentationAlreadyCompleted);
        }
        if command.hit_consumed {
            return Err(CommandError::GuardAlreadyActivated);
        }
        command.hit_consumed = true;
        self.queue[slot] = Some(command);
        self.battle.set_defending(command.source, true);
        Ok(())
    }

    pub(super) fn defend_presentation_source(&self, id: ActionId) -> Result<usize, CommandError> {
        let command = self.queue[self.find(id)?].unwrap();
        if command.kind != CommandKind::Defend {
            return Err(CommandError::WrongCommand);
        }
        if !command.started {
            return Err(CommandError::NotStarted);
        }
        if command.presentation_done {
            return Err(CommandError::PresentationAlreadyCompleted);
        }
        Ok(command.source)
    }

    pub(super) fn activate_defend_callback(
        &mut self,
        id: ActionId,
        source: usize,
    ) -> Result<(), CommandError> {
        // 0x515c50 removes the command, not group19. Its valid actor task can
        // still set guard at 0x50ee64 after readiness/turn/mode expiry.
        if self.find(id).is_ok() {
            if self.defend_presentation_source(id)? != source {
                return Err(CommandError::WrongCommand);
            }
            self.activate_defend(id)?;
        } else {
            self.battle.set_defending(source, true);
        }
        Ok(())
    }

    pub(super) fn complete_defend_presentation(
        &mut self,
        id: ActionId,
        source: usize,
    ) -> Result<(), CommandError> {
        if self.find(id).is_ok() {
            if self.defend_presentation_source(id)? != source {
                return Err(CommandError::WrongCommand);
            }
            self.complete(id)?;
        }
        Ok(())
    }
    fn expire_defend(
        &mut self,
        slot: usize,
        command: PendingCommand,
        events: &mut Vec<CommandEvent>,
    ) {
        if !self.active
            || self.battle.timeline().meter(command.source).unwrap().ready >= READY_THRESHOLD
            || self.processed_turns[command.source] > command.captured_turn
        {
            self.battle.set_defending(command.source, false);
            self.queue[slot] = None;
            events.push(CommandEvent::DefendEnded {
                id: command.id,
                source: command.source,
            });
        }
    }

    fn validate_defend(&self, source: usize) -> Result<(), AttackError> {
        let actor = self.battle.actor(source).ok_or(AttackError::InvalidActor)?;
        if !actor.vitals.enabled || actor.vitals.removed || actor.vitals.current.hp <= 0 || actor.cannot_act() {
            return Err(AttackError::InvalidActor);
        }
        if actor.unsupported_equipment {
            return Err(AttackError::UnsupportedEquipment);
        }
        Ok(())
    }

    pub(super) fn expire_defends_for_mode(&mut self, mode_allows: bool) -> Vec<CommandEvent> {
        let mut events = vec![];
        if !mode_allows {
            for slot in 0..self.queue.len() {
                if let Some(command) = self.queue[slot]
                    .filter(|command| command.kind == CommandKind::Defend && command.started)
                {
                    self.battle.set_defending(command.source, false);
                    self.queue[slot] = None;
                    events.push(CommandEvent::DefendEnded {
                        id: command.id,
                        source: command.source,
                    });
                }
            }
        }
        events
    }

    pub(super) fn has_pending_defend_presentations(&self) -> bool {
        self.queue
            .iter()
            .flatten()
            .any(|command| command.kind == CommandKind::Defend && !command.presentation_done)
    }

    fn source_busy(&self, source: usize) -> bool {
        self.escape_busy(source)
            || self
                .queue
                .iter()
                .flatten()
                .any(|command| command.source == source && !command.presentation_done)
    }

    fn insert_command(
        &mut self,
        source: usize,
        target: usize,
        kind: CommandKind,
    ) -> Result<ActionId, CommandError> {
        let slot = self
            .queue
            .iter()
            .position(Option::is_none)
            .ok_or(CommandError::QueueFull)?;
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(CommandError::IdExhausted)?;
        self.next_id = next;
        let id = ActionId(next);
        self.queue[slot] = Some(PendingCommand {
            id,
            automatic: false,
            target_was_dying: false,
            retained_anchor: false,
            attack_mask: 0,
            source,
            target,
            kind,
            started: false,
            hit_consumed: false,
            captured_turn: 0,
            presentation_done: false,
            markers: None,
            consumed_markers: 0,
            spell: None,
        });
        Ok(id)
    }

    fn find(&self, id: ActionId) -> Result<usize, CommandError> {
        self.queue
            .iter()
            .position(|command| command.is_some_and(|command| command.id == id))
            .ok_or(CommandError::UnknownAction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{
            battle::{AttackOutcome, PhysicalActor, RecoveryEffect},
            timeline::Opening,
        },
        states::stats::{Attributes, Resources},
    };

    fn battle() -> BattleState {
        let actor = || {
            let mut actor = PhysicalActor::new(
                20,
                Attributes {
                    hp: 10000,
                    qi: 100,
                    mp: 100,
                    attack: 350,
                    defense: 30,
                    speed: 3,
                    luck: 2,
                    ..Default::default()
                },
                Resources {
                    hp: 10000,
                    qi: 0,
                    mp: 100,
                },
            );
            actor.normal_attack = 924;
            actor.qi_gain = 8;
            actor
        };
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        BattleState::new(actors, Opening::PartyReady, 1, 0)
    }

    #[test]
    fn zhonglou_discards_first_form_actions_on_replacement() {
        let original = battle();
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = original.actor(0).cloned();
        let mut first = original.actor(5).unwrap().clone();
        first.role_id = Some(738);
        first.cannot_evade = true;
        first.vitals.current.hp = 1;
        actors[10] = Some(first);
        let mut second = original.actor(5).unwrap().clone();
        second.role_id = Some(739);
        let mut state = BattleState::new(actors, Opening::PartyReady, 1, 0);
        state.zhonglou_second_form = Some(Box::new((
            second, crate::openpal3::combat::battle::AttackPattern::Single,
        )));
        state.timeline_mut().set_progress(10, READY_THRESHOLD, 0, false);
        let mut commands = BattleCommands::new(state);
        commands.set_running(true);
        let old = commands.queue_attack(10, 0).unwrap();
        let hero = commands.queue_attack(0, 10).unwrap();
        commands.advance_to(0.0).unwrap();
        commands.hit(hero).unwrap();
        assert_eq!(commands.battle().actor(10).unwrap().role_id, Some(739));
        assert_eq!(commands.hit(old), Err(CommandError::UnknownAction));
        assert!(!commands.source_busy(10));
        assert!(commands.source_busy(0));
    }

    #[test]
    fn shared_ready_order_uses_crossing_time_before_slot_order() {
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        let timeline = commands.battle.timeline_mut();
        timeline.set_progress(0, READY_THRESHOLD - 90, 0, false);
        timeline.set_progress(5, READY_THRESHOLD - 30, 0, false);
        timeline.advance_to(0.1, [true; ACTOR_SLOTS]);
        assert_eq!(commands.ready_actors().count(), 2);
        assert_eq!(commands.first_ready([true; ACTOR_SLOTS]), Some(5));
        commands.battle.timeline_mut().reset_progress(5);
        assert_eq!(commands.first_ready([true; ACTOR_SLOTS]), Some(0));
        let timeline = commands.battle.timeline_mut();
        timeline.set_progress(0, READY_THRESHOLD - 30, 0, false);
        timeline.set_progress(5, READY_THRESHOLD - 30, 0, false);
        timeline.advance_to(0.2, [true; ACTOR_SLOTS]);
        assert_eq!(commands.first_ready([true; ACTOR_SLOTS]), Some(0));
    }

    #[test]
    fn manual_prompt_follows_slot_order_and_skips_busy_actors() {
        let original = battle();
        let actors = std::array::from_fn(|slot| match slot {
            1 => original.actor(0).cloned(),
            _ => original.actor(slot).cloned(),
        });
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        commands.set_running(true);
        let timeline = commands.battle.timeline_mut();
        timeline.set_progress(1, READY_THRESHOLD, 0, false);
        timeline.advance_to(0.1, [false; ACTOR_SLOTS]);
        timeline.set_progress(0, READY_THRESHOLD, 0, false);
        let mut idle = [true; ACTOR_SLOTS];
        assert_eq!(commands.first_ready(idle), Some(1));
        assert_eq!(commands.first_manual(idle), Some(0));
        idle[0] = false;
        assert_eq!(commands.first_manual(idle), Some(1));
        idle[0] = true;
        commands.queue_attack(0, 5).unwrap();
        assert_eq!(commands.first_manual(idle), Some(1));
    }

    #[test]
    fn trial_continues_charging_the_enemy_after_the_player_starts() {
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        commands.battle.timeline_mut().set_progress(0, READY_THRESHOLD, 0, false);
        commands.battle.timeline_mut().set_progress(5, READY_THRESHOLD - 1, 0, false);
        let player = commands.queue_attack_with_markers(0, 5, AttackMarkers::NATIVE).unwrap();
        assert!(commands.advance_trial_clock(0.1, true).unwrap().contains(
            &CommandEvent::Started { id: player, source: 0, target: 5 },
        ));
        assert_eq!(commands.first_ready([true; ACTOR_SLOTS]), Some(5));
        let enemy = commands.queue_attack_with_markers(5, 0, AttackMarkers::NATIVE).unwrap();
        commands.advance_trial_clock(0.2, true).unwrap();
        assert_eq!(commands.melee_presentation_slots(player), Ok((0, 5)));
        assert_eq!(commands.melee_presentation_slots(enemy), Ok((5, 0)));
    }

    fn encounter_with_fleeing_enemy() -> BattleCommands {
        let fixture = battle();
        let mut enemy = fixture.actor(5).unwrap().clone();
        enemy.turn_escape_chance = 20.;
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = fixture.actor(0).cloned();
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        battle.timeline_mut().set_progress(5, READY_THRESHOLD - 1, 0, false);
        let mut commands = BattleCommands::new(battle);
        commands.set_running(true);
        commands
    }

    #[test]
    fn player_escape_rolls_once_and_spends_the_turn_on_either_result() {
        for (seed, escaped) in [(1, true), (200, false)] {
            let fixture = battle();
            let actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
            let mut commands =
                BattleCommands::new(BattleState::new(actors, Opening::PartyReady, seed, 0));
            assert_eq!(commands.try_player_escape(5), None);
            assert_eq!(commands.battle().rng().draws(), 0);
            assert_eq!(commands.try_player_escape(0), Some(escaped));
            assert!(!commands.ready_actors().any(|slot| slot == 0));
            assert_eq!(commands.try_player_escape(0), None);
            assert_eq!(commands.battle().rng().draws(), 1);
            assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        }
    }

    #[test]
    fn enemy_escapes_once_at_an_accepted_turn_and_stays_alive_for_rewards() {
        let mut commands = encounter_with_fleeing_enemy();
        commands.advance_to(0.1).unwrap();
        let mut gates = idle_turns();
        gates.ui_open = true;
        assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
        assert_eq!(commands.battle().rng().draws(), 0);
        let report = commands.accept_turns(idle_turns()).unwrap();
        assert!(
            report
                .turns
                .iter()
                .any(|turn| turn.source == 5 && turn.started_departure)
        );
        assert!(!commands.battle().actor(5).unwrap().vitals.removed);
        assert!(commands.finish_enemy_departure(5));
        let escaped = commands.battle().actor(5).unwrap();
        assert!(escaped.vitals.enabled && escaped.vitals.removed);
        assert_eq!(escaped.vitals.current.hp, 10000);
        assert!(escaped.death_credit.is_none());
        assert!(!commands.take_deaths()[5]);
        assert!(!commands.ready_actors().any(|slot| slot == 5));
        assert_eq!(commands.battle().rng().draws(), 1);
        assert!(
            commands
                .accept_turns(idle_turns())
                .unwrap()
                .turns
                .is_empty()
        );
        assert_eq!(commands.battle().rng().draws(), 1);
    }

    #[test]
    fn a_pending_hit_does_not_delay_the_departure_order() {
        let mut commands = encounter_with_fleeing_enemy();
        let id = commands.queue_attack(0, 5).unwrap();
        commands.advance_to(0.1).unwrap();
        let report = commands.accept_turns(idle_turns()).unwrap();
        assert!(
            report
                .turns
                .iter()
                .any(|turn| turn.source == 5 && turn.started_departure)
        );
        assert!(!commands.battle().actor(5).unwrap().vitals.removed);
        assert!(commands.battle().actor(5).unwrap().escaping);
        assert_eq!(commands.battle().rng().draws(), 1);
        assert!(!commands.is_ready(5));
        commands.hit(id).unwrap();
        commands.complete(id).unwrap();
        let draws = commands.battle().rng().draws();
        assert!(commands.finish_enemy_departure(5));
        assert!(!commands.accept_turns(idle_turns()).unwrap().departures[5]);
        assert_eq!(commands.battle().rng().draws(), draws);
    }

    #[test]
    fn recovery_consumes_one_ready_turn_only_if_a_party_target_benefits() {
        let mut commands = BattleCommands::new(battle());
        let recovery = |amounts| RecoveryEffect { amounts, ..Default::default() };
        assert!(!commands.use_recovery(0, 5, recovery([0, 40, 0])));
        assert!(!commands.use_recovery(0, 0, recovery([40, 0, 0])));
        assert!(commands.ready_actors().any(|slot| slot == 0));
        assert!(commands.use_recovery(0, 0, recovery([0, 40, 0])));
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.qi, 40);
        assert!(!commands.use_recovery(0, 0, recovery([0, 40, 0])));
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.qi, 40);
    }

    #[test]
    fn party_spell_prepares_without_advancing_the_opposing_ready_meter() {
        let spell = fileformats::pal3::gdb::MagicDefinition {
            id: 301,
            kind: 2,
            target_mode: 3,
            mp_cost: 4,
            prerequisite: -1,
            resource_amounts: [-25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let data = crate::openpal3::loaders::stats::test_data_with_magic(&[spell.clone()]);
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        let initial = commands.battle().timeline().meter(5).unwrap().ready;
        commands.advance_trial_clock(1., false).unwrap();
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().ready,
            initial
        );
        assert!(
            commands
                .queue_party_spell(0, &spell, 1, SpellTargets::Single(0))
                .is_err()
        );
        let id = commands
            .queue_party_spell(0, &spell, 1, SpellTargets::Single(5))
            .unwrap();
        assert!(!commands.preparing_magic(id));
        assert!(matches!(
            commands.advance_trial_clock(2., false).unwrap().as_slice(),
            [CommandEvent::SpellPreparing { .. }]
        ));
        assert!(commands.battle().timeline().meter(0).unwrap().action > 0);
        assert!(commands.preparing_magic(id));
        assert!(commands.advance_trial_clock(10., false).unwrap().is_empty());
        assert_eq!(
            commands.battle().timeline().meter(0).unwrap().action,
            READY_THRESHOLD
        );
        assert_eq!(
            commands.advance_trial_clock(10., false).unwrap(),
            [CommandEvent::SpellReady {
                id,
                source: 0,
                spell_id: 301
            }],
        );
        assert!(!commands.preparing_magic(id));
        assert!(commands.advance_trial_clock(10., false).unwrap().is_empty());
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().ready,
            initial
        );

        commands
            .start_spell_presentation(id, spell_timing())
            .unwrap();
        let signals = SpellAnimationSignals {
            group_valid: true,
            actor_idle: true,
            aborted: false,
        };
        assert!(
            commands
                .advance_spell_presentation(id, 0., signals, [true; ACTOR_SLOTS], &data)
                .unwrap()
                .effect
                .is_none()
        );
        let animating = SpellAnimationSignals {
            actor_idle: false,
            ..signals
        };
        let report = commands
            .advance_spell_presentation(id, 1., animating, [true; ACTOR_SLOTS], &data)
            .unwrap()
            .effect
            .unwrap();
        assert_eq!(report.targets[0].hp_change, -49);
        assert_eq!(report.mp_change, -4);
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.mp, 96);
        assert!(
            commands
                .advance_spell_presentation(id, 1., signals, [true; ACTOR_SLOTS], &data)
                .unwrap()
                .effect
                .is_none()
        );
    }

    #[test]
    fn revival_item_restores_a_downed_ally_at_the_authored_hp_percentage() {
        let fixture = battle();
        let mut actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
        let mut downed = fixture.actor(0).unwrap().clone();
        downed.vitals.current.hp = 0;
        downed.vitals.enabled = false;
        actors[1] = Some(downed);
        let state = BattleState::new(actors, Opening::PartyReady, 1, 0);
        let mut commands = BattleCommands::new(state);
        let revive = RecoveryEffect {
            amounts: [10, 0, 0],
            percent_of_maximum: [true, false, false],
            revive: true,
            ..Default::default()
        };
        assert!(!commands.use_recovery(0, 0, revive));
        assert!(commands.use_recovery(0, 1, revive));
        let restored = commands.battle().actor(1).unwrap();
        assert!(restored.vitals.enabled);
        assert_eq!(restored.vitals.current.hp, 1000);
        assert_eq!(commands.battle().timeline().meter(1).unwrap().ready, 7666);
    }

    #[test]
    fn antidote_at_full_hp_consumes_a_turn_only_for_matching_poison() {
        let mut battle = battle();
        let water_antidote = RecoveryEffect {
            clear_poison: [false, false, true, false, false],
            ..Default::default()
        };
        battle.set_poison(0, 2, true).unwrap();
        let mut commands = BattleCommands::new(battle);
        let wind_antidote = RecoveryEffect {
            clear_poison: [true, false, false, false, false],
            ..Default::default()
        };
        assert!(!commands.use_recovery(0, 0, wind_antidote));
        assert!(commands.use_recovery(0, 0, water_antidote));
        assert!(!commands.battle().actor(0).unwrap().poison.active[2]);
        assert!(!commands.ready_actors().any(|slot| slot == 0));
    }

    fn caster() -> (
        BattleCommands,
        EnemyAiProfile,
        crate::openpal3::loaders::stats::StatsData,
    ) {
        use fileformats::pal3::gdb::{MagicDefinition, RoleDefinition};
        let profile = EnemyAiProfile {
            role_id: 706,
            spells: [207, 0, 0, 215],
            uses_items: false,
        };
        let mut spell = MagicDefinition {
            id: 207,
            kind: 2,
            target_mode: 3,
            mp_cost: 20,
            prerequisite: -1,
            ..Default::default()
        };
        spell.conditions[0] = 1;
        let instant = MagicDefinition {
            id: 215,
            ..spell.clone()
        };
        let data = crate::openpal3::loaders::stats::test_data_with_combat(
            &[RoleDefinition {
                id: 706,
                spells: profile.spells,
                spell_levels: [1, 0, 0, 0],
                ..Default::default()
            }],
            &[spell, instant],
        );
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(battle().actor(0).unwrap().clone());
        actors[5] = Some(battle().actor(5).unwrap().clone());
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::EnemiesReady, 1, 0));
        commands.set_running(true);
        (commands, profile, data)
    }

    fn idle_turns() -> TurnGates {
        TurnGates {
            actor_idle: [true; ACTOR_SLOTS],
            ui_open: false,
            external_mode_allows_turns: true,
        }
    }

    fn spell_timing() -> SpellTiming {
        SpellTiming {
            first_visual: 0.25,
            second_visual: 0.75,
            effect: 1.0,
        }
    }

    fn spell_signals() -> SpellAnimationSignals {
        SpellAnimationSignals {
            group_valid: true,
            actor_idle: true,
            aborted: false,
        }
    }

    #[test]
    fn invalid_timing_does_not_rewind_a_dispatched_group_and_can_be_retried() {
        use fileformats::pal3::effect_link::EffectLinks;
        let (mut commands, profile, data) = caster();
        let id = commands
            .queue_enemy_spell(5, &profile, 215, SpellTargets::Single(0), &data)
            .unwrap();
        commands.advance_to(0.0).unwrap();
        let mut bytes = vec![0; 384 * 60];
        let empty = EffectLinks::read(&bytes).unwrap();
        assert_eq!(
            commands.start_authored_spell_presentation(id, &empty, &data),
            Err(CommandError::UnknownEffectLink)
        );
        bytes[..4].copy_from_slice(&215u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&379i32.to_le_bytes());
        bytes[28..32].copy_from_slice(&f32::NAN.to_le_bytes());
        bytes[32..36].copy_from_slice(&(-1i32).to_le_bytes());
        let invalid = EffectLinks::read(&bytes).unwrap();
        assert_eq!(
            commands.start_authored_spell_presentation(id, &invalid, &data),
            Err(CommandError::InvalidSpellTiming)
        );
        let meter = commands.battle().timeline().meter(5).unwrap();
        assert!(meter.held() && !meter.preparing);
        assert_eq!((meter.ready, meter.action), (0, 0));
        assert!(
            commands.queue[commands.find(id).unwrap()]
                .unwrap()
                .spell
                .unwrap()
                .presentation
                .is_none()
        );
        bytes[28..32].copy_from_slice(&2.0f32.to_le_bytes());
        let links = EffectLinks::read(&bytes).unwrap();
        let plan = commands
            .start_authored_spell_presentation(id, &links, &data)
            .unwrap();
        assert_eq!(plan.animation, "x1");
        assert_eq!(plan.stages[0].unwrap().effect_id, 379);
        assert!(plan.stages[1].is_none());
        assert!(commands.battle().timeline().meter(5).unwrap().held());
    }

    #[test]
    #[ignore = "requires original assets and PAL3_EFFECT_LINK_ORACLE"]
    fn original_authored_effect_links_and_casting_assets_match() {
        use crate::openpal3::loaders::stats::StatsData;
        use common::store_ext::StoreExt2;
        use fileformats::pal3::effect_link::EffectLinks;
        let vfs = packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").expect("PAL3_ASSET_PATH"),
            None,
        );
        let bytes = vfs
            .read_to_end("/basedata/basedata/cbdata/efflinker.dat")
            .unwrap();
        let links = EffectLinks::read(&bytes).unwrap();
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &combat).unwrap();
        let fixtures: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                std::env::var("PAL3_EFFECT_LINK_ORACLE").expect("PAL3_EFFECT_LINK_ORACLE"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            links.iter().count(),
            fixtures["records"].as_array().unwrap().len()
        );
        for expected in fixtures["records"].as_array().unwrap() {
            let link = links
                .get(expected["action_id"].as_u64().unwrap() as u32)
                .unwrap();
            assert_eq!(
                link.effect_time.to_bits(),
                (expected["effect"].as_f64().unwrap() as f32).to_bits()
            );
            for (index, stage) in link.stages.iter().enumerate() {
                let expected = &expected["stages"][index];
                assert_eq!(
                    stage.effect_id,
                    expected["effect_id"].as_i64().unwrap() as i32
                );
                assert_eq!(
                    stage.start_time.to_bits(),
                    (expected["start"].as_f64().unwrap() as f32).to_bits()
                );
                for axis in 0..3 {
                    assert_eq!(
                        stage.position[axis].to_bits(),
                        (expected["position"][axis].as_f64().unwrap() as f32).to_bits()
                    );
                }
                for flag in 0..4 {
                    assert_eq!(
                        u64::from(stage.position_flags[flag]),
                        expected["flags"][flag].as_u64().unwrap()
                    );
                }
            }
        }
        for case in fixtures["callbacks"].as_array().unwrap() {
            let id = case["spell_id"].as_u64().unwrap() as u32;
            let link = links.get(id).unwrap();
            let mut presentation = SpellPresentation::new(SpellTiming {
                first_visual: link.stages[0].start_time,
                second_visual: link.stages[1].start_time,
                effect: link.effect_time,
            });
            let step = presentation
                .advance(
                    case["elapsed"].as_f64().unwrap() as f32,
                    SpellPresentationSignals {
                        group_valid: case["group_valid"].as_bool().unwrap(),
                        actor_idle: case["idle"].as_bool().unwrap(),
                        actor_enabled: true,
                        affordable: true,
                        aborted: false,
                    },
                )
                .unwrap();
            assert_eq!(
                u64::from(step.apply_effect),
                case["dispatches"].as_u64().unwrap(),
                "{case}"
            );
            assert_eq!(step.ended, case["ended"].as_bool().unwrap(), "{case}");
            let shown: Vec<_> = [step.first_visual, step.second_visual]
                .into_iter()
                .enumerate()
                .filter_map(|(index, shown)| shown.then_some(index as u64 + 1))
                .collect();
            let expected: Vec<_> = case["visuals"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap())
                .collect();
            assert_eq!(shown, expected, "{case}");
            if let Some(parameter) = case["parameter"].as_f64() {
                let expected = fixtures["motions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|motion| {
                        motion["slot"] == 5 && motion["parameter"].as_f64() == Some(parameter)
                    })
                    .unwrap();
                assert_eq!(
                    enemy_cast_animation(&data, 706, id).unwrap(),
                    expected["name"].as_str().unwrap(),
                    "{case}"
                );
            }
        }
        let profile = EnemyAiProfile::from_role(data.combat_role(706).unwrap());
        for spell_id in [207, 215] {
            let (mut commands, _, _) = caster();
            let id = commands
                .queue_enemy_spell(5, &profile, spell_id, SpellTargets::Single(0), &data)
                .unwrap();
            commands.advance_to(0.0).unwrap();
            commands.advance_to(4.0).unwrap();
            commands.advance_to(4.0).unwrap();
            let plan = commands
                .start_authored_spell_presentation(id, &links, &data)
                .unwrap();
            let motion = vfs
                .read_to_end(format!(
                    "/basedata/basedata/ROLE/B06/{}.mv3",
                    plan.animation
                ))
                .unwrap();
            let model = fileformats::mv3::read_mv3(&mut std::io::Cursor::new(motion)).unwrap();
            assert!(model.duration > 0);
            assert!(
                model
                    .models
                    .iter()
                    .any(|model| model.frame_count > 0 && model.vertex_per_frame > 0)
            );
            let first = commands
                .advance_spell_presentation(id, 0.0, spell_signals(), [true; ACTOR_SLOTS], &data)
                .unwrap();
            assert!(first.presentation.start_animation && first.presentation.first_visual);
            assert!(first.effect.is_none());
            assert!(
                commands
                    .advance_spell_presentation(
                        id,
                        1.99,
                        spell_signals(),
                        [true; ACTOR_SLOTS],
                        &data
                    )
                    .unwrap()
                    .effect
                    .is_none()
            );
            let effect = commands
                .advance_spell_presentation(id, 2.0, spell_signals(), [true; ACTOR_SLOTS], &data)
                .unwrap();
            assert_eq!(effect.effect.unwrap().mp_change, -20);
            assert!(
                commands
                    .battle()
                    .actor(0)
                    .unwrap()
                    .poison
                    .active
                    .contains(&true)
            );
        }
    }

    #[test]
    fn casting_prepares_then_applies_poison_and_costs_only_at_effect_time() {
        let (mut commands, profile, data) = caster();
        let id = commands
            .queue_enemy_spell(5, &profile, 207, SpellTargets::Single(0), &data)
            .unwrap();
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            vec![CommandEvent::SpellPreparing {
                id,
                source: 5,
                spell_id: 207
            }]
        );
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().action_rate,
            70
        );
        assert!(!commands.battle().timeline().meter(5).unwrap().held());
        commands.advance_to(4.0).unwrap();
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.mp, 100);
        assert_eq!(
            commands.advance_to(4.0).unwrap(),
            vec![CommandEvent::SpellReady {
                id,
                source: 5,
                spell_id: 207
            }]
        );
        commands
            .start_spell_presentation(id, spell_timing())
            .unwrap();
        assert!(commands.battle().timeline().meter(5).unwrap().held());
        let first = commands
            .advance_spell_presentation(id, 0.0, spell_signals(), [true; ACTOR_SLOTS], &data)
            .unwrap();
        assert!(first.presentation.start_animation && first.effect.is_none());
        let visual = commands
            .advance_spell_presentation(id, 0.5, spell_signals(), [true; ACTOR_SLOTS], &data)
            .unwrap();
        assert!(visual.presentation.first_visual && !visual.presentation.ended);
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.mp, 100);
        let effect = commands
            .advance_spell_presentation(id, 1.0, spell_signals(), [true; ACTOR_SLOTS], &data)
            .unwrap();
        assert!(effect.presentation.ended);
        assert_eq!(effect.effect.unwrap().mp_change, -20);
        assert!(commands.battle().actor(0).unwrap().poison.active[0]);
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.hp, 10000);
        commands.complete(id).unwrap();
        assert!(!commands.battle().timeline().meter(5).unwrap().held());
        assert_eq!(
            commands.advance_spell_presentation(
                id,
                2.0,
                spell_signals(),
                [true; ACTOR_SLOTS],
                &data
            ),
            Err(CommandError::UnknownAction)
        );
    }

    #[test]
    fn zhonglou_priority_wave_checks_silence_then_charges_once_at_four_seconds() {
        use fileformats::pal3::gdb::{MagicDefinition, RoleDefinition};
        let profile = EnemyAiProfile {
            role_id: 739, spells: [0, 0, 0, 7709], uses_items: false,
        };
        let mut wave = MagicDefinition {
            id: 7709, kind: 2, target_mode: 4, base_effect: -360, mp_cost: 80,
            prerequisite: -1, ..Default::default()
        };
        wave.resource_amounts[0] = -360;
        let data = crate::openpal3::loaders::stats::test_data_with_combat(
            &[RoleDefinition { id: 739, spells: profile.spells, ..Default::default() }],
            &[wave],
        );
        for (sealed, fallen, moving) in [
            (true, false, false),
            (false, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = battle().actor(0).cloned();
            actors[1] = actors[0].clone();
            actors[4] = actors[0].clone();
            if fallen {
                let target = actors[1].as_mut().unwrap();
                target.vitals.current.hp = 0;
                target.vitals.enabled = false;
            }
            let mut boss = battle().actor(5).unwrap().clone();
            boss.role_id = Some(739);
            boss.level = 9;
            boss.vitals.maximum.mp = 500;
            boss.vitals.current.mp = 500;
            actors[10] = Some(boss);
            let mut commands = BattleCommands::new(BattleState::new(
                actors, Opening::EnemiesReady, 1, 0,
            ));
            let mut rest = [true; ACTOR_SLOTS];
            rest[1] = !moving;
            let id = commands.queue_enemy_offensive_with_rest(10, &profile, rest, &data)
                .unwrap().unwrap();
            assert_eq!(commands.spell_action(id), Ok((10, 7709)));
            assert_eq!(commands.battle.rng().draws(), 0);
            let mut silence = [false; ACTOR_SLOTS];
            silence[10] = sealed;
            let events = commands.advance_to_with_casting_signals(0., [0; ACTOR_SLOTS], silence).unwrap();
            assert!(matches!(events[0], CommandEvent::SpellPreparing { spell_id: 7709, .. }));
            if sealed {
                assert_eq!(events[1], CommandEvent::SpellCancelled { id, reason: SpellCancelReason::Silenced });
                assert_eq!(commands.battle.actor(10).unwrap().vitals.current.mp, 500);
                continue;
            }
            assert!(matches!(events[1], CommandEvent::SpellReady { spell_id: 7709, .. }));
            commands.start_spell_presentation(id, SpellTiming { effect: 4., ..spell_timing() }).unwrap();
            for (elapsed, damage) in [(3.999, false), (4., true), (4.001, false)] {
                let signals = SpellAnimationSignals { actor_idle: elapsed != 4., ..spell_signals() };
                let step = commands.advance_spell_presentation(id, elapsed, signals, rest, &data).unwrap();
                assert_eq!(step.effect.is_some(), damage);
                let applied = elapsed >= 4.;
                assert_eq!(commands.battle.actor(10).unwrap().vitals.current.mp, if applied { 420 } else { 500 });
                assert_eq!(commands.battle.actor(0).unwrap().vitals.current.hp, if applied { 9803 } else { 10000 });
                if applied {
                    let hp1 = if fallen { 0 } else if moving { 10000 } else { 9788 };
                    assert_eq!(commands.battle.actor(1).unwrap().vitals.current.hp, hp1);
                    assert_eq!(commands.battle.actor(4).unwrap().vitals.current.hp, if moving { 9788 } else { 9811 });
                }
                assert_eq!(commands.battle.rng().draws(), if !applied { 0 } else if moving { 4 } else { 6 });
            }
        }
    }

    #[test]
    fn magic_handoff_into_a_lower_slot_waits_one_scan_and_does_not_repeat_validation() {
        let (mut commands, profile, data) = caster();
        let hole = commands.insert_command(0, 0, CommandKind::Defend).unwrap();
        let id = commands
            .queue_enemy_spell(5, &profile, 215, SpellTargets::Single(0), &data)
            .unwrap();
        assert_eq!(commands.find(id), Ok(1));
        commands.cancel(hole).unwrap();
        assert!(matches!(
            commands.advance_trial_clock(0., true).unwrap().as_slice(),
            [CommandEvent::SpellPreparing { .. }]
        ));
        assert_eq!(commands.find(id), Ok(0));
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().action,
            READY_THRESHOLD
        );
        assert!(!commands.battle().timeline().meter(5).unwrap().held());
        let events = commands
            .advance_to_with_casting_signals(0.1, [0; ACTOR_SLOTS], [true; ACTOR_SLOTS])
            .unwrap();
        assert_eq!(
            events,
            [CommandEvent::SpellReady {
                id,
                source: 5,
                spell_id: 215
            }]
        );
        assert!(commands.battle().timeline().meter(5).unwrap().held());
        assert!(commands.advance_trial_clock(0.2, true).unwrap().is_empty());
    }

    #[test]
    fn fourth_spell_is_instant_but_interrupted_preparation_keeps_half_readiness() {
        let (mut commands, profile, data) = caster();
        let id = commands
            .queue_enemy_spell(5, &profile, 215, SpellTargets::Single(0), &data)
            .unwrap();
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            vec![
                CommandEvent::SpellPreparing {
                    id,
                    source: 5,
                    spell_id: 215
                },
                CommandEvent::SpellReady {
                    id,
                    source: 5,
                    spell_id: 215
                },
            ]
        );
        assert_eq!(commands.complete(id), Err(CommandError::NotStarted));
        // Instant casting already passed 0x514ae0. Only cancellation
        // while still preparing (below) returns half of readiness.
        commands.cancel(id).unwrap();
        let meter = commands.battle().timeline().meter(5).unwrap();
        assert_eq!((meter.ready, meter.action, meter.held()), (0, 0, false));
        commands
            .battle
            .timeline_mut()
            .set_progress(5, READY_THRESHOLD, 0, false);
        let id = commands
            .queue_enemy_spell(5, &profile, 207, SpellTargets::Single(0), &data)
            .unwrap();
        commands.advance_to(0.0).unwrap();
        commands.battle.timeline_mut().cancel_action(5);
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            vec![CommandEvent::SpellCancelled {
                id,
                reason: SpellCancelReason::Interrupted
            }]
        );
        assert_eq!(commands.battle().timeline().meter(5).unwrap().ready, 5750);
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.mp, 100);
    }

    #[test]
    fn dead_preparing_caster_is_retired_even_when_another_enemy_survives() {
        let (original, profile, data) = caster();
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = original.battle.actor(0).cloned();
        actors[5] = original.battle.actor(5).cloned();
        actors[5].as_mut().unwrap().vitals.current.hp = 1;
        actors[10] = original.battle.actor(5).cloned();
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::EnemiesReady, 1, 0));
        commands.set_running(true);
        let id = commands
            .queue_enemy_spell(5, &profile, 207, SpellTargets::Single(0), &data)
            .unwrap();
        commands.advance_to(0.).unwrap();
        assert!(commands.battle.timeline().meter(5).unwrap().preparing);
        commands.battle.resolve_physical(0, 5).unwrap();
        commands.normalize_resources();
        assert!(!commands.enemies_disabled());
        assert_eq!(
            commands.advance_to(0.).unwrap(),
            vec![CommandEvent::SpellCancelled {
                id,
                reason: SpellCancelReason::Interrupted,
            }]
        );
        assert_eq!(commands.spell_action(id), Err(CommandError::UnknownAction));
        assert_eq!(commands.battle.actor(5).unwrap().vitals.current.mp, 100);
        assert!(!commands.battle.timeline().meter(5).unwrap().held());
    }

    #[test]
    fn lost_casting_group_never_spends_resources_or_installs_poison() {
        let (mut commands, profile, data) = caster();
        let id = commands
            .queue_enemy_spell(5, &profile, 215, SpellTargets::Single(0), &data)
            .unwrap();
        commands.advance_to(0.0).unwrap();
        commands
            .start_spell_presentation(id, spell_timing())
            .unwrap();
        let signals = SpellAnimationSignals {
            group_valid: false,
            ..spell_signals()
        };
        let result = commands
            .advance_spell_presentation(id, 2.0, signals, [true; ACTOR_SLOTS], &data)
            .unwrap();
        assert!(result.presentation.ended && result.effect.is_none());
        commands.complete(id).unwrap();
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.mp, 100);
        assert!(
            !commands
                .battle()
                .actor(0)
                .unwrap()
                .poison
                .active
                .contains(&true)
        );
    }

    #[test]
    fn offensive_ai_queues_real_casting_commands_without_spending_at_submission() {
        let mut saw_spell = false;
        for seed in 0..64 {
            let (mut commands, profile, data) = caster();
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(commands.battle().actor(0).unwrap().clone());
            actors[5] = Some(commands.battle().actor(5).unwrap().clone());
            commands.battle = BattleState::new(actors.clone(), Opening::EnemiesReady, seed, 0);
            let mut expected = BattleState::new(actors, Opening::EnemiesReady, seed, 0);
            let proposal = expected
                .choose_enemy_offensive_action(5, &profile, [true; ACTOR_SLOTS], &data)
                .unwrap();
            let queued = commands
                .queue_enemy_offensive_with_rest(5, &profile, [true; ACTOR_SLOTS], &data)
                .unwrap();
            assert_eq!(*commands.battle().rng(), *expected.rng());
            assert_eq!(commands.battle().actor(5).unwrap().vitals.current.mp, 100);
            match (proposal, queued) {
                (None, None) => {}
                (Some(EnemyAction::Physical { .. }), Some(id)) => {
                    assert!(
                        commands.queue[commands.find(id).unwrap()]
                            .unwrap()
                            .spell
                            .is_none()
                    );
                }
                (Some(EnemyAction::Spell { spell_id, target }), Some(id)) => {
                    saw_spell = true;
                    let spell = commands.queue[commands.find(id).unwrap()]
                        .unwrap()
                        .spell
                        .unwrap();
                    assert_eq!(spell.spell_id, spell_id);
                    assert_eq!(spell.targets, SpellTargets::Single(target.unwrap()));
                    assert!(matches!(
                        commands.advance_to(0.0).unwrap()[0],
                        CommandEvent::SpellPreparing { .. }
                    ));
                }
                _ => panic!("proposal and queued action differ"),
            }
        }
        assert!(saw_spell);
    }

    #[test]
    fn unsupported_accepted_turn_effects_reject_before_processing_other_actors() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(battle().actor(0).unwrap().clone());
        let mut enemy = battle().actor(5).unwrap().clone();
        enemy.unsupported_turn_effects = true;
        actors[5] = Some(enemy);
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::EnemiesReady, 1, 0));
        commands.set_running(true);
        commands.battle.set_poison(0, 3, true).unwrap();
        // Merely existing is not a reason to reject a non-due actor.
        assert!(
            commands
                .accept_turns(idle_turns())
                .unwrap()
                .turns
                .is_empty()
        );
        for source in [0, 5] {
            commands
                .battle
                .timeline_mut()
                .set_progress(source, READY_THRESHOLD - 1, 0, false);
        }
        commands.advance_to(1.0).unwrap();
        assert_eq!(
            commands.accept_turns(idle_turns()),
            Err(TurnError::UnsupportedActor(5))
        );
        assert_eq!(commands.processed_turns(), [0; ACTOR_SLOTS]);
        assert_eq!(
            commands.battle().actor(0).unwrap().poison.remaining[3],
            32767
        );
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.hp, 10000);
    }

    #[test]
    fn sword_boost_starts_on_the_third_accepted_turn_and_expires_on_the_eighth() {
        use crate::openpal3::combat::battle::TurnEffects;
        for blocked in [false, true] {
            let mut enemy = battle().actor(5).unwrap().clone();
            enemy.role_id = Some(7372);
            enemy.attributes.attack = 230;
            enemy.vitals.invulnerable = blocked;
            let mut flags = [false; 23];
            flags[6] = !blocked;
            enemy.turn_effects = TurnEffects::from_initial(&flags).unwrap();
            let mut actors = std::array::from_fn(|_| None);
            actors[5] = Some(enemy);
            let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
            commands.set_running(true);
            for turn in 1..=9 {
                commands.battle.timeline_mut().set_progress(5, READY_THRESHOLD - 1, 0, false);
                commands.advance_to(turn as f32).unwrap();
                let mut gates = idle_turns();
                gates.actor_idle[5] = false;
                assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
                let report = commands.accept_turns(idle_turns()).unwrap();
                assert_eq!(report.turns[0].processed, turn);
                assert!(commands.accept_turns(idle_turns()).unwrap().turns.is_empty());
                let expected = match turn {
                    _ if blocked => 230,
                    1 | 2 => 172,
                    3..=7 => 288,
                    _ => 230,
                };
                assert_eq!(commands.battle().actor(5).unwrap().effective_attributes().attack, expected);
            }
            assert_eq!(commands.battle().rng().draws(), 0);
        }
    }

    #[test]
    fn lethal_poison_does_not_cancel_a_summon_before_normalization() {
        let mut swamp = battle().actor(5).unwrap().clone();
        swamp.role_id = Some(7378);
        swamp.vitals.current.hp = 1;
        let mut actors = std::array::from_fn(|_| None);
        actors[5] = Some(swamp);
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        commands.set_running(true);
        for turn in 1..=3 {
            commands.battle.timeline_mut().set_progress(5, READY_THRESHOLD - 1, 0, false);
            commands.advance_to(turn as f32).unwrap();
            if turn == 3 {
                assert!(commands.battle.set_poison(5, 3, true).unwrap());
            }
            let report = commands.accept_turns(idle_turns()).unwrap();
            if turn == 3 {
                assert_eq!(report.turns[0].poison[0].hp_change, -1);
                assert_eq!(report.turns[0].summoned, Some(6));
            }
        }
        assert!(commands.normalize_resources()[5]);
        assert!(commands.battle().actor(6).unwrap().vitals.enabled);
        assert!(!commands.enemies_disabled());
    }

    #[test]
    fn swamp_replacement_keeps_undispatched_orders_and_resets_the_occupied_clock() {
        let fixture = battle();
        let mut actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
        let mut swamp = fixture.actor(5).unwrap().clone();
        swamp.role_id = Some(7378);
        swamp.attributes.speed = 5;
        actors[10] = Some(swamp);
        let dead = actors[5].as_mut().unwrap();
        dead.vitals.current.hp = 0;
        dead.vitals.enabled = false;
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        commands.set_running(true);
        for turn in 1..=3 {
            commands
                .battle
                .timeline_mut()
                .set_progress(10, READY_THRESHOLD - 1, 0, false);
            commands.advance_to(turn as f32).unwrap();
            if turn < 3 {
                assert_eq!(
                    commands.accept_turns(idle_turns()).unwrap().turns[0].summoned,
                    None
                );
            }
        }
        let old = commands.insert_command(5, 0, CommandKind::Attack).unwrap();
        let incoming = commands.insert_command(0, 5, CommandKind::Attack).unwrap();
        commands.processed_turns[5] = 6;
        commands.battle.timeline_mut().set_progress(5, 0, 500, true);
        commands.battle.timeline_mut().hold_actor(5, true);
        let report = commands.accept_turns(idle_turns()).unwrap();
        assert_eq!(report.turns[0].summoned, Some(5));
        assert_eq!(commands.surviving_order(5), Some(old));
        assert!(commands.find(incoming).is_ok());
        assert_eq!((commands.processed_turns()[5], commands.rounds()), (0, 3));
        let meter = commands.battle().timeline().meter(5).unwrap();
        assert_eq!(
            (meter.ready, meter.action, meter.ready_crossings),
            (0, 0, 0)
        );
        assert_eq!((meter.ready_rate, meter.action_rate), (45, 45));
        assert!(!meter.held() && !meter.preparing);
        assert!(
            commands
                .accept_turns(idle_turns())
                .unwrap()
                .turns
                .is_empty()
        );
        assert_eq!(commands.battle().rng().draws(), 1);
    }

    #[test]
    fn initial_speed_expires_only_on_the_fifth_accepted_turn() {
        use crate::openpal3::combat::battle::TurnEffects;
        let mut flags = [false; 23];
        flags[11] = true;
        let mut enemy = battle().actor(5).unwrap().clone();
        enemy.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        actors[5] = Some(enemy);
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::Normal, 1, 0));
        commands.set_running(true);
        let mut gates = idle_turns();
        for turn in 1..=5 {
            commands.battle.timeline_mut().set_progress(5, READY_THRESHOLD - 1, 0, false);
            commands.advance_to(turn as f32).unwrap();
            gates.actor_idle[5] = false;
            assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
            gates.actor_idle[5] = true;
            assert_eq!(commands.battle.timeline().meter(5).unwrap().ready_rate, 40);
            assert_eq!(commands.accept_turns(gates).unwrap().turns.len(), 1);
            assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
        }
        assert_eq!(commands.battle.timeline().meter(5).unwrap().ready_rate, 35);
        assert_eq!(commands.processed_turns()[5], 5);
    }

    #[test]
    fn item_seal_allows_attacks_and_spells_but_requires_another_item_user() {
        let fixture = battle();
        let mut actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
        actors[1] = fixture.actor(0).cloned();
        let enemy = actors[5].as_mut().unwrap();
        enemy.normal_attack = 928;
        enemy.attributes.luck = 200;
        let mut state = BattleState::new(actors, Opening::PartyReady, 1, 0);
        state.resolve_physical(5, 0).unwrap();
        let mut commands = BattleCommands::new(state);
        let cure = RecoveryEffect { clear_control: [false, false, true, false, false, false], ..Default::default() };
        let other = RecoveryEffect { clear_control: [false, true, false, false, false, false], ..Default::default() };
        assert!(commands.battle().actor(0).unwrap().item_sealed());
        assert!(!commands.use_recovery(0, 0, cure));
        assert!(!commands.use_recovery(1, 0, other));
        assert!(commands.validate_attack_command(0, 5, None).is_ok());
        let spell = fileformats::pal3::gdb::MagicDefinition {
            kind: 2, target_mode: 3, prerequisite: -1,
            resource_amounts: [-25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(commands.queue_party_spell(0, &spell, 1, SpellTargets::Single(5)).is_ok());
        assert!(commands.use_recovery(1, 0, cure));
        assert!(!commands.battle().actor(0).unwrap().item_sealed());
        assert!(!commands.ready_actors().any(|slot| slot == 1));
    }

    #[test]
    fn silence_blocks_magic_but_not_skills_and_immobilization_expires_before_selection() {
        let attacked = |id| {
            let fixture = battle();
            let mut actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
            let enemy = actors[5].as_mut().unwrap();
            enemy.normal_attack = id;
            enemy.attributes.luck = 200;
            let mut state = BattleState::new(actors, Opening::PartyReady, 1, 0);
            state.resolve_physical(5, 0).unwrap();
            BattleCommands::new(state)
        };
        let mut commands = attacked(907);
        let mut spell = fileformats::pal3::gdb::MagicDefinition {
            kind: 2, target_mode: 3, prerequisite: -1,
            resource_amounts: [-25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let targets = SpellTargets::Single(5);
        assert_eq!(commands.queue_party_spell(0, &spell, 1, targets), Err(CommandError::Spell(SpellError::Silenced)));
        spell.kind = 0;
        assert!(commands.queue_party_spell(0, &spell, 1, targets).is_ok());

        let mut commands = attacked(906);
        assert!(commands.queue_attack(0, 5).is_err());
        commands.set_running(true);
        assert!(commands.accept_turns(idle_turns()).unwrap().turns.is_empty());
        assert_eq!(commands.battle().timeline().meter(0).unwrap().ready, 0);
        for turn in 1..=4 {
            commands.battle.timeline_mut().set_progress(0, READY_THRESHOLD - 1, 0, false);
            commands.advance_to(turn as f32).unwrap();
            commands.accept_turns(idle_turns()).unwrap();
            assert_eq!(commands.ready_actors().any(|slot| slot == 0), turn == 4);
        }
    }

    #[test]
    fn accepted_turns_gate_poison_and_do_not_drain_crossing_backlog_in_one_call() {
        let (mut commands, _, _) = caster();
        commands.battle.set_poison(0, 0, true).unwrap();
        for tick in 1..=3 {
            commands
                .battle
                .timeline_mut()
                .set_progress(0, READY_THRESHOLD - 1, 0, false);
            commands.advance_to(tick as f32).unwrap();
        }
        assert_eq!(
            commands
                .battle()
                .timeline()
                .meter(0)
                .unwrap()
                .ready_crossings,
            3
        );
        let mut gates = idle_turns();
        gates.actor_idle[0] = false;
        assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
        gates.actor_idle[0] = true;
        gates.ui_open = true;
        assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
        assert_eq!(commands.battle().actor(0).unwrap().poison.delay[0], 3);
        gates.ui_open = false;
        for accepted in 1..=3 {
            let report = commands.accept_turns(gates).unwrap();
            assert_eq!(report.turns.len(), 1);
            assert_eq!(report.turns[0].processed, accepted);
            assert_eq!(
                commands.battle().actor(0).unwrap().poison.delay[0],
                3 - accepted as i16
            );
        }
        assert!(commands.accept_turns(gates).unwrap().turns.is_empty());
        commands.set_paused(false);
        commands
            .battle
            .timeline_mut()
            .set_progress(0, READY_THRESHOLD - 1, 0, false);
        commands.advance_to(4.0).unwrap();
        commands.accept_turns(gates).unwrap();
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.hp, 2500);
    }

    #[test]
    fn round_limit_counts_only_slot_ten_and_stops_before_the_next_actor_phase() {
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 5, 10] {
            actors[slot] = Some(battle().actor(0).unwrap().clone());
        }
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        commands.set_running(true);
        commands.set_max_rounds(1);
        for slot in [0, 5, 10] {
            commands
                .battle
                .timeline_mut()
                .set_progress(slot, READY_THRESHOLD - 1, 0, false);
        }
        commands.advance_to(1.0).unwrap();
        let report = commands.accept_turns(idle_turns()).unwrap();
        assert_eq!(
            report.turns.iter().map(|t| t.source).collect::<Vec<_>>(),
            [0, 5, 10]
        );
        assert!(!report.round_limit_reached);
        assert_eq!(commands.rounds(), 1);
        assert!(
            commands
                .accept_turns(idle_turns())
                .unwrap()
                .round_limit_reached
        );
        assert!(commands.battle().timeline().paused());
    }

    #[test]
    #[ignore = "requires original instruction fixtures via PAL3_CASTING_TURN_ORACLE"]
    fn original_turn_acceptance_and_spell_command_phases_match() {
        let fixtures: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                std::env::var("PAL3_CASTING_TURN_ORACLE").expect("PAL3_CASTING_TURN_ORACLE"),
            )
            .unwrap(),
        )
        .unwrap();
        for case in fixtures["turns"].as_array().unwrap() {
            let slot = case["slot"].as_u64().unwrap() as usize;
            let crossings = case["crossings"].as_i64().unwrap() as i32;
            let processed = case["processed"].as_i64().unwrap() as i32;
            let mut actor = battle().actor(0).unwrap().clone();
            actor.vitals.current.hp = 100;
            actor.vitals.maximum.hp = 100;
            actor.vitals.enabled = case["enabled"].as_bool().unwrap();
            let mut actors = std::array::from_fn(|_| None);
            actors[slot] = Some(actor);
            actors[6] = Some(battle().actor(5).unwrap().clone());
            let mut commands =
                BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
            commands.set_running(true);
            for tick in 1..=crossings {
                commands
                    .battle
                    .timeline_mut()
                    .set_progress(slot, READY_THRESHOLD - 1, 0, false);
                let mut enabled = [false; ACTOR_SLOTS];
                enabled[slot] = true;
                commands
                    .battle
                    .timeline_mut()
                    .advance_to(tick as f32, enabled);
            }
            commands.battle.set_poison(slot, 3, true).unwrap();
            commands.processed_turns[slot] = processed;
            commands.rounds = case["rounds"].as_i64().unwrap() as i32;
            commands.max_rounds = case["limit"].as_i64().unwrap() as i32;
            commands.active = case["mode"].as_i64().unwrap() == 2;
            let mut gates = idle_turns();
            gates.actor_idle = [false; ACTOR_SLOTS];
            gates.actor_idle[slot] = case["idle"].as_bool().unwrap();
            gates.actor_idle[6] = gates.actor_idle[slot];
            gates.ui_open = case["ui"].as_bool().unwrap();
            commands.accept_turns(gates).unwrap();
            let result = &case["result"];
            assert_eq!(
                commands.processed_turns[slot],
                result["processed"].as_i64().unwrap() as i32,
                "{case}"
            );
            assert_eq!(
                commands.rounds,
                result["rounds"].as_i64().unwrap() as i32,
                "{case}"
            );
            assert_eq!(
                commands.battle().actor(slot).unwrap().vitals.current.hp,
                result["hp"].as_i64().unwrap() as i32,
                "{case}"
            );
            assert_eq!(
                commands.battle().actor(slot).unwrap().poison.remaining[3],
                result["remaining"].as_i64().unwrap() as i16,
                "{case}"
            );
            assert_eq!(
                commands.battle().timeline().paused(),
                result["paused"].as_bool().unwrap(),
                "{case}"
            );
        }
        for case in fixtures["preparations"].as_array().unwrap() {
            let (mut commands, profile, data) = caster();
            let mut actor = commands.battle().actor(5).unwrap().clone();
            actor.attributes.speed = case["speed"].as_i64().unwrap() as i32;
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(commands.battle().actor(0).unwrap().clone());
            actors[5] = Some(actor);
            commands.battle = BattleState::new(actors, Opening::EnemiesReady, 1, 0);
            let id = commands
                .queue_enemy_spell(5, &profile, 207, SpellTargets::Single(0), &data)
                .unwrap();
            let slot = commands.find(id).unwrap();
            commands.queue[slot]
                .as_mut()
                .unwrap()
                .spell
                .as_mut()
                .unwrap()
                .rank = case["rank"].as_u64().unwrap() as u8;
            commands.battle.timeline_mut().set_progress(
                5,
                READY_THRESHOLD,
                case["action"].as_i64().unwrap() as i32,
                false,
            );
            commands.advance_to(0.0).unwrap();
            if !commands.queue[slot].unwrap().spell.unwrap().ready() {
                match case["phase"].as_str().unwrap() {
                    "ready" => {
                        commands
                            .battle
                            .timeline_mut()
                            .set_progress(5, 0, READY_THRESHOLD, true);
                    }
                    "interrupted" => {
                        commands
                            .battle
                            .timeline_mut()
                            .set_progress(5, 5750, 0, false);
                    }
                    "defeated" => {
                        let meter = *commands.battle().timeline().meter(5).unwrap();
                        let mut actor = commands.battle().actor(5).unwrap().clone();
                        actor.vitals.enabled = false;
                        let mut actors = std::array::from_fn(|_| None);
                        actors[0] = Some(commands.battle().actor(0).unwrap().clone());
                        actors[5] = Some(actor);
                        commands.battle = BattleState::new(actors, Opening::EnemiesReady, 1, 0);
                        commands
                            .battle
                            .timeline_mut()
                            .begin_action(5, meter.action_rate);
                        commands.battle.timeline_mut().set_progress(
                            5,
                            meter.ready,
                            meter.action,
                            meter.preparing,
                        );
                    }
                    _ => {}
                }
                let mut silenced = [false; ACTOR_SLOTS];
                silenced[5] = case["phase"] == "silenced";
                commands
                    .advance_to_with_casting_signals(0.0, [0; ACTOR_SLOTS], silenced)
                    .unwrap();
            }
            let meter = commands.battle().timeline().meter(5).unwrap();
            let expected = &case["result"];
            assert_eq!(
                meter.ready,
                expected["ready"].as_i64().unwrap() as i32,
                "{case}"
            );
            assert_eq!(
                meter.action,
                expected["action"].as_i64().unwrap() as i32,
                "{case}"
            );
            assert_eq!(
                meter.preparing,
                expected["preparing"].as_bool().unwrap(),
                "{case}"
            );
            let active = commands.queue[slot].is_some_and(|c| !c.spell.unwrap().ready());
            assert_eq!(active, case["active"].as_bool().unwrap(), "{case}");
        }
        for case in fixtures["presentations"].as_array().unwrap() {
            let (mut commands, profile, data) = caster();
            let id = commands
                .queue_enemy_spell(5, &profile, 215, SpellTargets::Single(0), &data)
                .unwrap();
            commands.advance_to(0.0).unwrap();
            commands
                .start_spell_presentation(id, spell_timing())
                .unwrap();
            if case["done"].as_bool().unwrap() {
                commands.complete(id).unwrap();
            }
            assert_eq!(
                commands.battle().timeline().meter(5).unwrap().held(),
                case["meter"]["held"].as_bool().unwrap()
            );
        }
    }

    #[test]
    fn twin_markers_apply_independent_hits_and_reject_duplicates_until_completion() {
        let mut actors = std::array::from_fn(|_| None);
        let mut attacker = battle().actor(0).unwrap().clone();
        attacker.hit_divisor = 2;
        attacker.weapon_subtype = 6;
        actors[1] = Some(attacker);
        actors[5] = Some(battle().actor(5).unwrap().clone());
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 200));
        assert_eq!(
            commands.queue_attack(1, 5),
            Err(CommandError::UnsupportedMultiHit)
        );
        let id = commands
            .queue_attack_with_markers(
                1,
                5,
                AttackMarkers {
                    primary: 10,
                    secondary: 20,
                },
            )
            .unwrap();
        assert_eq!(commands.hit_frame(id, 10), Err(CommandError::NotStarted));
        commands.advance_to(0.0).unwrap();
        assert_eq!(commands.hit(id), Err(CommandError::WrongCommand));
        let before = *commands.battle().rng();
        assert!(commands.hit_frame(id, 15).unwrap().is_empty());
        assert_eq!(*commands.battle().rng(), before);
        let first = commands.hit_frame(id, 10).unwrap();
        let second = commands.hit_frame(id, 20).unwrap();
        assert_eq!((first.len(), second.len()), (1, 1));
        assert_eq!(
            commands.battle().actor(5).unwrap().vitals.current.hp,
            10000 + first[0].hp_change + second[0].hp_change
        );
        let rng = *commands.battle().rng();
        assert_eq!(
            commands.hit_frame(id, 10),
            Err(CommandError::HitAlreadyConsumed)
        );
        assert_eq!(*commands.battle().rng(), rng);
        assert!(commands.battle().timeline().meter(1).unwrap().held());
        commands.complete(id).unwrap();
        assert_eq!(commands.hit_frame(id, 20), Err(CommandError::UnknownAction));
        assert!(!commands.battle().timeline().meter(1).unwrap().held());
    }

    #[test]
    fn suppressed_primary_and_batched_secondary_preserve_hits_after_zero_hp() {
        let mut actors = std::array::from_fn(|_| None);
        let mut attacker = battle().actor(0).unwrap().clone();
        attacker.hit_divisor = 3;
        attacker.weapon_subtype = 5;
        let mut target = battle().actor(5).unwrap().clone();
        target.vitals.current.hp = 1;
        actors[2] = Some(attacker);
        actors[5] = Some(target);
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 200));
        let id = commands
            .queue_attack_with_markers(
                2,
                5,
                AttackMarkers {
                    primary: 10,
                    secondary: 20,
                },
            )
            .unwrap();
        commands.advance_to(0.0).unwrap();
        let before = *commands.battle().rng();
        assert!(commands.hit_frame(id, 10).unwrap().is_empty());
        assert_eq!(*commands.battle().rng(), before);
        let hits = commands.hit_frame(id, 20).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(
            hits.iter().map(|hit| hit.hp_change).collect::<Vec<_>>(),
            [-1, 0, 0]
        );
        assert!(commands.battle().actor(5).unwrap().vitals.enabled);
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 0);
        assert_eq!(
            commands.hit_frame(id, 20),
            Err(CommandError::HitAlreadyConsumed)
        );
    }

    #[test]
    fn unsupported_sword_charge_and_unbounded_batches_reject_before_admission() {
        let mut actors = std::array::from_fn(|_| None);
        let mut sword = battle().actor(0).unwrap().clone();
        sword.magic_sword = true;
        let mut oversized = battle().actor(0).unwrap().clone();
        oversized.hit_divisor = 8;
        actors[0] = Some(sword);
        actors[2] = Some(oversized);
        actors[5] = Some(battle().actor(5).unwrap().clone());
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 200));
        let markers = AttackMarkers {
            primary: 10,
            secondary: 20,
        };
        let rng = *commands.battle().rng();
        assert_eq!(
            commands.queue_attack_with_markers(0, 5, markers),
            Err(CommandError::UnsupportedMagicSword)
        );
        assert_eq!(
            commands.queue_attack_with_markers(2, 5, markers),
            Err(CommandError::UnsupportedMultiHit)
        );
        assert_eq!(commands.next_id, 0);
        assert_eq!(*commands.battle().rng(), rng);
    }

    #[test]
    fn magic_sword_charge_advances_on_matching_markers_even_when_attack_misses() {
        use super::super::sword::MagicSwordCharge;
        let mut attacker = battle().actor(0).unwrap().clone();
        attacker.attributes.attack = 0;
        attacker.magic_sword = true;
        attacker.magic_sword_charge = Some(MagicSwordCharge::new(2224, 10));
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(attacker);
        actors[5] = Some(battle().actor(5).unwrap().clone());
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 200));
        let id = commands
            .queue_attack_with_markers(
                0,
                5,
                AttackMarkers {
                    primary: 10,
                    secondary: 20,
                },
            )
            .unwrap();
        commands.advance_to(0.0).unwrap();
        assert_eq!(
            commands.hit_frame(id, 10).unwrap()[0].outcome,
            AttackOutcome::Miss
        );
        let charge = |commands: &BattleCommands| {
            commands
                .battle()
                .actor(0)
                .unwrap()
                .magic_sword_charge
                .unwrap()
                .charge
        };
        assert_eq!(charge(&commands), 10.0);
        assert!(commands.hit_frame(id, 15).unwrap().is_empty());
        assert_eq!(
            commands.hit_frame(id, 10),
            Err(CommandError::HitAlreadyConsumed)
        );
        assert_eq!(charge(&commands), 10.0);
        commands.hit_frame(id, 20).unwrap();
        assert_eq!(charge(&commands), 20.0);
    }

    #[test]
    #[ignore = "requires PAL3_MULTIHIT_ORACLE"]
    fn native_markers_match_routing_repeated_effects_and_rng() {
        use super::super::loot::StealPool;
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct Step {
            frame: i32,
            dispatches: Vec<[i32; 4]>,
            hp: [i32; 2],
            enabled: [bool; 2],
            money: i32,
            pool: [i32; 3],
            grants: Vec<(u32, i32)>,
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            source: usize,
            target: usize,
            subtype: u8,
            divisor: i32,
            markers: [i32; 2],
            variant: String,
            steps: Vec<Step>,
        }
        #[derive(Deserialize)]
        struct Oracle {
            routing: Vec<Case>,
            effects: Vec<Case>,
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_MULTIHIT_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.routing.is_empty() && !oracle.effects.is_empty());
        for (effects, cases) in [(false, &oracle.routing), (true, &oracle.effects)] {
            for (index, case) in cases.iter().enumerate() {
                let mut attacker = battle().actor(0).unwrap().clone();
                attacker.hit_divisor = case.divisor;
                attacker.weapon_subtype = case.subtype;
                let mut target = battle().actor(5).unwrap().clone();
                match case.variant.as_str() {
                    "lethal_target" => target.vitals.current.hp = 1,
                    "lethal_reflect" => {
                        attacker.vitals.current.hp = 1;
                        target.reflect = true;
                    }
                    "shield" => target.vitals.money_shield = true,
                    "theft" => {
                        attacker.steal_chance_percent = 100;
                        target.steal_pool = StealPool {
                            money: 37,
                            item_id: 6119,
                            item_count: 11,
                        };
                    }
                    _ => {}
                }
                let mut actors = std::array::from_fn(|_| None);
                actors[case.source] = Some(attacker);
                actors[case.target] = Some(target);
                let opening = if case.source < 5 {
                    Opening::PartyReady
                } else {
                    Opening::EnemiesReady
                };
                let mut commands = BattleCommands::new(BattleState::new(actors, opening, 6, 200));
                commands
                    .battle
                    .timeline_mut()
                    .set_progress(case.target, 1000, 0, false);
                let id = commands
                    .queue_attack_with_markers(
                        case.source,
                        case.target,
                        AttackMarkers {
                            primary: case.markers[0],
                            secondary: case.markers[1],
                        },
                    )
                    .unwrap();
                commands.advance_to(0.0).unwrap();
                for step in &case.steps {
                    let reports = commands.hit_frame(id, step.frame).unwrap();
                    assert_eq!(
                        reports.len(),
                        step.dispatches.len(),
                        "routing {effects}:{index}"
                    );
                    for packet in &step.dispatches {
                        assert_eq!(*packet, [0x103, 0, case.source as i32, case.target as i32]);
                    }
                    if effects {
                        for (side, slot) in [case.source, case.target].into_iter().enumerate() {
                            let actor = commands.battle().actor(slot).unwrap();
                            assert_eq!(
                                actor.vitals.current.hp, step.hp[side],
                                "HP {index}:{}:{slot}",
                                step.frame
                            );
                            assert_eq!(actor.vitals.enabled, step.enabled[side]);
                        }
                        let pool = commands.battle().actor(case.target).unwrap().steal_pool;
                        assert_eq!(
                            [pool.money, pool.item_id as i32, pool.item_count],
                            step.pool,
                            "pool {index}"
                        );
                        let grants: Vec<_> = reports
                            .iter()
                            .filter_map(|report| report.theft.and_then(|theft| theft.item))
                            .collect();
                        assert_eq!(grants, step.grants, "grants {index}");
                        assert_eq!(
                            (
                                commands.battle().money(),
                                commands.battle().rng().state(),
                                commands.battle().rng().draws()
                            ),
                            (step.money, step.seed, step.draws),
                            "RNG {index}:{}",
                            step.frame
                        );
                    }
                }
            }
        }
        eprintln!(
            "Compared {} native marker routes and {} multi-hit effect traces",
            oracle.routing.len(),
            oracle.effects.len()
        );
    }

    #[test]
    fn timed_turns_apply_damage_only_at_the_marker_and_reject_duplicate_callbacks() {
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        let id = commands.queue_attack(0, 5).unwrap();
        assert_eq!(commands.hit(id), Err(CommandError::NotStarted));
        assert_eq!(commands.queue_attack(0, 5), Err(CommandError::Busy));
        assert_eq!(
            commands.advance_to(0.125).unwrap(),
            [CommandEvent::Started {
                id,
                source: 0,
                target: 5
            },]
        );
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        commands.advance_to(1.0).unwrap();
        assert_eq!(commands.battle().timeline().meter(0).unwrap().ready, 0);
        assert_eq!(commands.hit(id).unwrap().outcome, AttackOutcome::Hit);
        let hp = commands.battle().actor(5).unwrap().vitals.current.hp;
        let rng = *commands.battle().rng();
        assert_eq!(commands.hit(id), Err(CommandError::HitAlreadyConsumed));
        assert_eq!(*commands.battle().rng(), rng);
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, hp);
        commands.complete(id).unwrap();
        commands.advance_to(1.125).unwrap();
        assert_eq!(commands.battle().timeline().meter(0).unwrap().ready, 218);
        assert_eq!(commands.hit(id), Err(CommandError::UnknownAction));
    }

    #[test]
    fn clock_errors_and_cancelled_or_reused_slots_do_not_execute_stale_commands() {
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        let old = commands.queue_attack(0, 5).unwrap();
        assert_eq!(
            commands.advance_to(f32::NAN),
            Err(CommandError::InvalidClock)
        );
        assert!(!commands.battle().timeline().meter(0).unwrap().held());
        commands.cancel(old).unwrap();
        let new = commands.queue_attack(0, 5).unwrap();
        assert_ne!(old, new);
        commands.advance_to(0.125).unwrap();
        assert_eq!(commands.complete(old), Err(CommandError::UnknownAction));
        commands.complete(new).unwrap();
        assert_eq!(commands.battle().actor(5).unwrap().vitals.current.hp, 10000);
        assert_eq!(commands.queue_attack(0, 5), Err(CommandError::NotReady));
    }

    #[test]
    fn headless_host_exchanges_timed_turns_with_a_critically_wounded_enemy_ai() {
        let mut actor = battle().actor(0).unwrap().clone();
        actor.vitals.current.hp = 1200;
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor.clone());
        actors[5] = Some(actor);
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 1, 0));
        commands.set_running(true);
        let profile = EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        };
        let mut hits = 0;
        for frame in 1..=2000 {
            let ready: Vec<_> = commands.ready_actors().collect();
            for source in ready {
                let target = if source == 0 { 5 } else { 0 };
                if commands.battle().actor(target).unwrap().vitals.current.hp > 0 {
                    if source < 5 {
                        commands.queue_attack(source, target).unwrap();
                    } else {
                        commands.queue_enemy_physical(source, &profile).unwrap();
                    }
                }
            }
            let events = commands.advance_to(frame as f32 / 60.0).unwrap();
            // This test host supplies animation signals immediately; the game
            // renderer must supply real markers/completion, not guessed delays.
            for event in events {
                if let CommandEvent::Started { id, .. } = event {
                    if commands.hit(id).is_ok() {
                        hits += 1;
                    }
                    commands.complete(id).unwrap();
                }
            }
            if [0, 5]
                .iter()
                .any(|&slot| commands.battle().actor(slot).unwrap().vitals.current.hp == 0)
            {
                break;
            }
        }
        assert!(hits >= 3);
        assert!(
            [0, 5]
                .iter()
                .all(|&slot| commands.battle().actor(slot).unwrap().vitals.current.hp < 1200)
        );
        assert!(
            [0, 5]
                .iter()
                .any(|&slot| commands.battle().actor(slot).unwrap().vitals.current.hp == 0)
        );
    }

    #[test]
    fn enemy_ai_no_choice_preserves_readiness_and_caster_rejection_is_atomic() {
        let mut actor = battle().actor(0).unwrap().clone();
        actor.normal_attack = 924;
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor.clone());
        actors[5] = Some(actor);
        let state = BattleState::new(actors, Opening::EnemiesReady, 0, 0);
        let mut commands = BattleCommands::new(state);
        let profile = EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        };
        assert_eq!(commands.queue_enemy_physical(5, &profile), Ok(None));
        assert_eq!(commands.battle().rng().draws(), 8);
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().ready,
            READY_THRESHOLD
        );
        let mut caster = profile.clone();
        caster.spells[0] = 210;
        let before = *commands.battle().rng();
        assert_eq!(
            commands.queue_enemy_physical(5, &caster),
            Err(CommandError::Ai(AiError::UnsupportedCasting))
        );
        assert_eq!(*commands.battle().rng(), before);
        let mut queued = None;
        for _ in 0..64 {
            queued = commands.queue_enemy_physical(5, &profile).unwrap();
            if queued.is_some() {
                break;
            }
        }
        let id = queued.expect("the native retry path eventually proposes an attack");
        commands.set_running(true);
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            [CommandEvent::Started {
                id,
                source: 5,
                target: 0
            },]
        );
        assert!(commands.hit(id).unwrap().hp_change < 0);
        commands.complete(id).unwrap();
    }

    #[test]
    fn marker_aware_physical_ai_preserves_no_choice_and_requires_authored_hit() {
        let actor = battle().actor(0).unwrap().clone();
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor.clone());
        actors[5] = Some(actor);
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::EnemiesReady, 0, 0));
        let profile = EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        };
        let queue = |commands: &mut BattleCommands| {
            commands.queue_enemy_physical_with_markers(
                5,
                &profile,
                [true; ACTOR_SLOTS],
                Some(AttackMarkers::NATIVE),
            )
        };
        assert_eq!(queue(&mut commands), Ok(None));
        assert_eq!(
            commands.battle().timeline().meter(5).unwrap().ready,
            READY_THRESHOLD
        );
        assert_eq!(commands.battle().rng().draws(), 8);
        let id = (0..64).find_map(|_| queue(&mut commands).unwrap()).unwrap();
        commands.set_running(true);
        assert_eq!(
            commands.advance_to(0.).unwrap(),
            [CommandEvent::Started {
                id,
                source: 5,
                target: 0
            }]
        );
        assert_eq!(commands.hit(id), Err(CommandError::WrongCommand));
        let hp = commands.battle().actor(0).unwrap().vitals.current.hp;
        assert!(commands.hit_frame(id, 0).unwrap().is_empty());
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.hp, hp);
        assert!(
            commands
                .hit_frame(id, AttackMarkers::NATIVE.primary)
                .unwrap()[0]
                .hp_change
                < 0
        );
        assert_eq!(
            commands.hit_frame(id, AttackMarkers::NATIVE.primary),
            Err(CommandError::HitAlreadyConsumed)
        );
    }

    #[test]
    fn verified_rest_snapshot_allows_enemy_choice_during_another_actors_animation() {
        let mut actor = battle().actor(0).unwrap().clone();
        actor.vitals.current.hp = 1200;
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 1, 5] {
            actors[slot] = Some(actor.clone());
        }
        let mut commands = BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 0));
        commands.set_running(true);
        let party_action = commands.queue_attack(0, 5).unwrap();
        commands.advance_to(10.0).unwrap();
        let profile = EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        };
        let before = *commands.battle().rng();
        assert_eq!(
            commands.queue_enemy_physical(5, &profile),
            Err(CommandError::Ai(AiError::UnsupportedPresentation))
        );
        assert_eq!(*commands.battle().rng(), before);
        let mut rest = [true; ACTOR_SLOTS];
        rest[0] = false;
        let enemy_action = commands
            .queue_enemy_physical_with_rest(5, &profile, rest)
            .unwrap()
            .unwrap();
        assert_eq!(commands.battle().rng().draws(), 3);
        assert_eq!(
            commands.advance_to(10.0).unwrap(),
            [CommandEvent::Started {
                id: enemy_action,
                source: 5,
                target: 1
            }]
        );
        assert_eq!(commands.battle().actor(1).unwrap().vitals.current.hp, 1200);
        commands.complete(enemy_action).unwrap();
        commands.complete(party_action).unwrap();
    }

    #[test]
    fn defend_activates_at_its_marker_and_completion_retains_guard_until_readiness() {
        let mut baseline = battle();
        let expected_damage = baseline.resolve_physical(5, 0).unwrap().hp_change;
        let mut commands = BattleCommands::new(battle());
        commands.set_running(true);
        commands.set_paused(true);
        let guard = commands.queue_defend(0).unwrap();
        assert_eq!(
            commands.activate_defend(guard),
            Err(CommandError::NotStarted)
        );
        assert_eq!(commands.hit(guard), Err(CommandError::WrongCommand));
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            [CommandEvent::DefendStarted {
                id: guard,
                source: 0
            }]
        );
        assert!(!commands.battle().timeline().meter(0).unwrap().held());
        assert_eq!(commands.battle().timeline().meter(0).unwrap().ready, 0);
        assert!(!commands.battle().actor(0).unwrap().vitals.defending);
        let rng = *commands.battle().rng();
        commands.activate_defend(guard).unwrap();
        assert_eq!(
            commands.activate_defend(guard),
            Err(CommandError::GuardAlreadyActivated)
        );
        assert_eq!(*commands.battle().rng(), rng);
        commands
            .battle
            .timeline_mut()
            .set_progress(5, READY_THRESHOLD, 0, false);
        let enemy = commands.queue_attack(5, 0).unwrap();
        commands.advance_to(1.0).unwrap();
        assert_eq!(
            commands.activate_defend(enemy),
            Err(CommandError::WrongCommand)
        );
        assert_eq!(commands.hit(enemy).unwrap().hp_change, expected_damage / 2);
        commands.complete(guard).unwrap();
        assert!(commands.battle().actor(0).unwrap().vitals.defending);
        assert_eq!(
            commands.complete(guard),
            Err(CommandError::PresentationAlreadyCompleted)
        );
        commands
            .battle
            .timeline_mut()
            .set_progress(0, READY_THRESHOLD, 0, false);
        let attack = commands.queue_attack(0, 5).unwrap();
        assert_eq!(
            commands.advance_to(1.0).unwrap(),
            [
                CommandEvent::DefendEnded {
                    id: guard,
                    source: 0
                },
                CommandEvent::Started {
                    id: attack,
                    source: 0,
                    target: 5
                },
            ]
        );
        assert!(!commands.battle().actor(0).unwrap().vitals.defending);
        assert_eq!(
            commands.activate_defend(guard),
            Err(CommandError::UnknownAction)
        );
        assert_eq!(commands.complete(guard), Err(CommandError::UnknownAction));
        assert!(commands.battle().timeline().meter(0).unwrap().held());
        commands.complete(attack).unwrap();
        commands.complete(enemy).unwrap();
    }

    #[test]
    fn defend_expiry_uses_processed_turn_snapshots_and_active_mode_not_clock_pause() {
        let mut commands = BattleCommands::new(battle());
        commands.set_paused(true);
        let guard = commands.queue_defend(0).unwrap();
        let mut turns = [0; ACTOR_SLOTS];
        turns[0] = 3;
        commands.advance_to_with_turns(0.0, turns).unwrap();
        commands.activate_defend(guard).unwrap();
        turns[0] = 4;
        assert_eq!(
            commands.advance_to_with_turns(f32::NAN, turns),
            Err(CommandError::InvalidClock)
        );
        assert_eq!(commands.processed_turns[0], 3);
        assert!(commands.battle().actor(0).unwrap().vitals.defending);
        assert_eq!(
            commands.advance_to_with_turns(0.0, turns).unwrap(),
            [CommandEvent::DefendEnded {
                id: guard,
                source: 0
            }]
        );
        assert_eq!(commands.battle().timeline().meter(0).unwrap().ready, 0);
        commands
            .battle
            .timeline_mut()
            .set_progress(0, READY_THRESHOLD, 0, false);
        let guard = commands.queue_defend(0).unwrap();
        commands.advance_to(0.0).unwrap();
        commands.activate_defend(guard).unwrap();
        commands.set_active(false);
        assert_eq!(commands.queue_defend(5), Err(CommandError::NotActive));
        assert_eq!(commands.queue_attack(0, 5), Err(CommandError::NotActive));
        let profile = EnemyAiProfile {
            role_id: 701,
            spells: [0; 4],
            uses_items: false,
        };
        assert_eq!(
            commands.queue_enemy_physical(5, &profile),
            Err(CommandError::NotActive)
        );
        assert_eq!(
            commands.queue_enemy_physical_with_rest(5, &profile, [true; ACTOR_SLOTS]),
            Err(CommandError::NotActive)
        );
        assert_eq!(commands.ready_actors().next(), None);
        assert!(commands.battle().actor(0).unwrap().vitals.defending);
        assert_eq!(
            commands.advance_to(0.0).unwrap(),
            [CommandEvent::DefendEnded {
                id: guard,
                source: 0
            }]
        );
        assert!(!commands.battle().actor(0).unwrap().vitals.defending);
    }

    #[test]
    fn full_command_queue_rejects_without_consuming_an_id_or_readiness() {
        let mut commands = BattleCommands::new(battle());
        commands.queue.fill(Some(PendingCommand {
            id: ActionId(42),
            automatic: false,
            target_was_dying: false,
            retained_anchor: false,
            attack_mask: 0,
            source: 4,
            target: 5,
            kind: CommandKind::Attack,
            started: false,
            hit_consumed: false,
            captured_turn: 0,
            presentation_done: false,
            markers: None,
            consumed_markers: 0,
            spell: None,
        }));
        let rng = *commands.battle().rng();
        assert_eq!(commands.queue_attack(0, 5), Err(CommandError::QueueFull));
        assert_eq!(commands.queue_defend(0), Err(CommandError::QueueFull));
        assert_eq!(commands.next_id, 0);
        assert_eq!(*commands.battle().rng(), rng);
        assert_eq!(
            commands.battle().timeline().meter(0).unwrap().ready,
            READY_THRESHOLD
        );
    }

    #[test]
    fn attack_914_consumes_one_primary_marker_only() {
        use crate::openpal3::{
            loaders::stats::test_data_with_combat_items, states::inventory::InventoryState,
        };
        use fileformats::pal3::gdb::ItemDefinition;
        let mut herb = ItemDefinition {
            id: 6201,
            category: 1,
            ..Default::default()
        };
        herb.amounts[0] = 100;
        let data = test_data_with_combat_items(&[], &[], &[herb]);
        let mut bag = InventoryState::default();
        bag.add_stack(42, 7);
        bag.add_stack(6201, 8);
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = battle().actor(0).cloned();
        let mut thief = battle().actor(5).unwrap().clone();
        thief.normal_attack = 914;
        thief.attributes.luck = 200;
        actors[5] = Some(thief);
        let mut b = BattleState::new(actors, Opening::EnemiesReady, 0, 300);
        b.item_bag.load(&bag, &data);
        let mut commands = BattleCommands::new(b);
        let id = commands.queue_attack_with_markers(
            5, 0, AttackMarkers { primary: 10, secondary: 20 },
        ).unwrap();
        commands.advance_to(0.).unwrap();
        let hits = commands.hit_frame(id, 10).unwrap();
        let loss = hits[0].stack_loss.unwrap();
        assert_eq!((loss.id, loss.count), (42, 7));
        let rng = *commands.battle().rng();
        assert_eq!(commands.hit_frame(id, 10), Err(CommandError::HitAlreadyConsumed));
        assert!(commands.hit_frame(id, 20).unwrap().is_empty());
        assert_eq!(*commands.battle().rng(), rng);
    }

    #[test]
    fn theft_hit_publishes_inventory_once_and_does_not_repeat_pool_depletion() {
        use super::super::loot::StealPool;
        let mut party = battle().actor(0).unwrap().clone();
        party.steal_chance_percent = 100;
        let mut enemy = battle().actor(5).unwrap().clone();
        enemy.steal_pool = StealPool {
            money: 37,
            item_id: 6119,
            item_count: 11,
        };
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(party);
        actors[5] = Some(enemy);
        let mut commands =
            BattleCommands::new(BattleState::new(actors, Opening::PartyReady, 6, 200));
        let id = commands.queue_attack(0, 5).unwrap();
        commands.advance_to(0.0).unwrap();
        let mut allocations = 0;
        let theft = commands
            .hit_with_theft_notice(id, || {
                allocations += 1;
                true
            })
            .unwrap()
            .theft
            .unwrap();
        let pool = commands.battle().actor(5).unwrap().steal_pool;
        assert_eq!(allocations, 1);
        assert_eq!(theft.money, 37 - pool.money);
        assert_eq!(theft.item, Some((6119, 11 - pool.item_count)));
        assert_eq!(commands.battle().money(), 200 + theft.money);
        let rng = *commands.battle().rng();
        assert_eq!(
            commands.hit_with_theft_notice(id, || panic!("duplicate hit")),
            Err(CommandError::HitAlreadyConsumed)
        );
        assert_eq!(commands.battle().actor(5).unwrap().steal_pool, pool);
        assert_eq!(*commands.battle().rng(), rng);
    }

    #[test]
    #[ignore = "requires PAL3_DEFEND_ORACLE"]
    fn original_defend_start_activation_and_expiry_match() {
        use serde::Deserialize;
        #[derive(Debug, Deserialize, PartialEq)]
        struct Snapshot {
            ready: i32,
            action: i32,
            held: bool,
            preparing: bool,
            defending: bool,
            active: bool,
            captured_turn: i32,
        }
        #[derive(Deserialize)]
        struct Case {
            source: usize,
            held: bool,
            ready: i32,
            turn: i32,
            marker: bool,
            mode: i32,
            later_ready: i32,
            later_turn: i32,
            initial: Snapshot,
            activation: Snapshot,
            #[serde(rename = "final")]
            final_state: Snapshot,
            callbacks: Vec<u32>,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_DEFEND_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let actor = battle().actor(0).unwrap().clone();
            let mut actors = std::array::from_fn(|_| None);
            actors[case.source] = Some(actor);
            let mut state = BattleState::new(actors, Opening::Normal, 6, 0);
            state
                .timeline_mut()
                .set_progress(case.source, case.ready, 500, true);
            state.timeline_mut().hold_actor(case.source, case.held);
            let mut commands = BattleCommands::new(state);
            let id = commands
                .insert_command(case.source, case.source, CommandKind::Defend)
                .unwrap();
            let snapshot = |commands: &BattleCommands| {
                let meter = commands.battle().timeline().meter(case.source).unwrap();
                let command = commands
                    .queue
                    .iter()
                    .flatten()
                    .find(|command| command.id == id);
                Snapshot {
                    ready: meter.ready,
                    action: meter.action,
                    held: meter.held(),
                    preparing: meter.preparing,
                    defending: commands
                        .battle()
                        .actor(case.source)
                        .unwrap()
                        .vitals
                        .defending,
                    active: command.is_some(),
                    captured_turn: command.map_or(0, |command| command.captured_turn),
                }
            };
            let rng = *commands.battle().rng();
            let mut turns = [0; ACTOR_SLOTS];
            turns[case.source] = case.turn;
            commands.advance_to_with_turns(0.0, turns).unwrap();
            assert_eq!(snapshot(&commands), case.initial, "start {index}");
            if case.marker {
                commands.activate_defend(id).unwrap();
            }
            assert_eq!(snapshot(&commands), case.activation, "activation {index}");
            commands
                .battle
                .timeline_mut()
                .set_progress(case.source, case.later_ready, 0, false);
            turns[case.source] = case.later_turn;
            commands.set_active(case.mode == 2);
            commands.advance_to_with_turns(0.0, turns).unwrap();
            assert_eq!(snapshot(&commands), case.final_state, "expiry {index}");
            assert_eq!(*commands.battle().rng(), rng);
            assert_eq!(case.callbacks, [0x4fe550, 0x5014e0, 0x4fe600]);
        }
        eprintln!(
            "Compared {} native defend lifecycle traces",
            oracle.cases.len()
        );
    }

    #[test]
    #[ignore = "requires PAL3_COMMAND_ORACLE"]
    fn original_melee_start_and_completion_match_meter_transitions() {
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct Input {
            source: usize,
            ready: i32,
            action: i32,
            held: bool,
            done: bool,
        }
        #[derive(Deserialize)]
        struct ResultState {
            ready: i32,
            action: i32,
            preparing: bool,
            held: bool,
            active: bool,
            callbacks: Vec<u32>,
        }
        #[derive(Deserialize)]
        struct Case {
            input: Input,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_COMMAND_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let mut battle = battle();
            // These fixtures exercise the handler after command admission; its
            // meter reset is unconditional even for non-ready raw input.
            let source = case.input.source;
            let target = if source < 5 { 5 } else { 0 };
            let template = battle.actor(0).unwrap().clone();
            // Rebuild the roster to cover all native party/enemy slot boundaries.
            let mut actors = std::array::from_fn(|_| None);
            actors[source] = Some(template.clone());
            actors[target] = Some(template);
            battle = BattleState::new(actors, Opening::Normal, 1, 0);
            battle
                .timeline_mut()
                .set_progress(source, case.input.ready, case.input.action, true);
            battle.timeline_mut().hold_actor(source, case.input.held);
            let mut commands = BattleCommands::new(battle);
            let id = ActionId(1);
            commands.queue[0] = Some(PendingCommand {
                id,
                automatic: false,
                target_was_dying: false,
                retained_anchor: false,
                attack_mask: 0,
                source,
                target,
                started: false,
                hit_consumed: false,
                kind: CommandKind::Attack,
                captured_turn: 0,
                presentation_done: false,
                markers: None,
                consumed_markers: 0,
                spell: None,
            });
            commands.advance_to(0.0).unwrap();
            if case.input.done {
                commands.complete(id).unwrap();
            }
            let meter = commands.battle().timeline().meter(source).unwrap();
            assert_eq!(
                (
                    meter.ready,
                    meter.action,
                    meter.preparing,
                    meter.held(),
                    commands.find(id).is_ok()
                ),
                (
                    case.result.ready,
                    case.result.action,
                    case.result.preparing,
                    case.result.held,
                    case.result.active
                ),
                "native command {index}"
            );
            assert_eq!(
                case.result.callbacks,
                [0x4fe550, 0x4fe660, 0x4fece0, 0x4fefb0, 0x4fe600,],
                "native callback sequence {index}"
            );
        }
        eprintln!(
            "Compared {} native ordinary-command lifecycle cases",
            oracle.cases.len()
        );
    }
}
