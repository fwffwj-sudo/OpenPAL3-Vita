use crate::openpal3::states::magic::MagicState;
use crate::openpal3::states::stats::{Attributes, Resources};

#[path = "battle_items.rs"]
mod battle_items;
#[path = "enemy_effects.rs"]
pub(super) mod enemy_effects;
#[path = "equipment.rs"]
pub(super) mod equipment;
#[path = "feedback.rs"]
pub(super) mod feedback;
#[path = "party_effects.rs"]
pub(super) mod party_effects;
#[path = "protection.rs"]
pub(super) mod protection;

use super::{
    CombatRng,
    ai::{AiError, EnemyAction, EnemyAiProfile, EnemyPriorities, choose_noncasting},
    loot::{BattleBag, StackLoss, StealPool, TheftReport, enemy_money_attempt},
    magic::{
        SpellError, SpellReport, SpellStatus, SpellTargetReport, SpellTargets, condition_packet,
        enemy_hp_recovery, enemy_spell_delta, party_hp_effect, party_spell_delta,
    },
    modified_attribute, native_integer, physical_base_delta,
    poison::{PoisonState, PoisonTick},
    resources::CombatVitals,
    settlement::DeathCredit,
    sword::MagicSwordCharge,
    timeline::{ACTOR_SLOTS, InitiativeTimeline, Opening, READY_THRESHOLD},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum TimedStatus {
    Immobilized = 14,
    Silenced = 15,
    ItemSealed = 16,
    Asleep = 17,
    Confused = 18,
    Berserk = 19,
    Mirror = 20,
    PhysicalBarrier = 21,
    MagicBarrier = 22,
    Hidden = 23,
}

impl TimedStatus {
    // Native 0x4f1cc0 dispatches by attack ID, not the magic-table flags.
    fn from_attack(id: u32) -> Option<Self> {
        match id {
            906 => Some(Self::Immobilized),
            907 | 919 | 921 => Some(Self::Silenced),
            908 | 928 => Some(Self::ItemSealed),
            909 => Some(Self::Asleep),
            910 | 916 => Some(Self::Confused),
            911 | 917 => Some(Self::Berserk),
            _ => None,
        }
    }

    fn stops_action(self) -> bool {
        matches!(self, Self::Immobilized | Self::Asleep)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TurnEffects {
    /// Conditions 6..=13 in attack, defense, luck, speed order. The sign
    /// selects the effect, the magnitude counts remaining accepted turns.
    attributes: [i8; 4],
    // Control effects and barriers share a single mutually exclusive slot.
    status: Option<(TimedStatus, u16)>,
}

impl TurnEffects {
    pub(super) fn from_initial(flags: &[bool; 23]) -> Option<Self> {
        let mut effects = Self::default();
        // 0x4ed250 applies flags in ascending order, so the later flag wins.
        for (index, &enabled) in flags.iter().enumerate() {
            if !enabled {
                continue;
            }
            match index + 1 {
                condition @ 6..=13 => {
                    effects.attributes[(condition - 6) / 2] = if condition % 2 == 0 { 5 } else { -5 };
                }
                21 => effects.status = Some((TimedStatus::PhysicalBarrier, 4)),
                22 => effects.status = Some((TimedStatus::MagicBarrier, 4)),
                _ => return None,
            }
        }
        Some(effects)
    }

    fn apply(self, mut base: Attributes) -> Attributes {
        let [attack, defense, luck, speed] = self.attributes;
        base.attack = modified_attribute(base.attack, attack > 0, attack < 0);
        base.defense = modified_attribute(base.defense, defense > 0, defense < 0);
        base.luck = modified_attribute(base.luck, luck > 0, luck < 0);
        base.speed = modified_attribute(base.speed, speed > 0, speed < 0);
        base
    }

    /// Only expiring speed effects reset the two cached meter rates.
    fn advance(&mut self) -> bool {
        // 0x4f48c0 visits attributes before flag 23. While hidden, the
        // clear is refused even on the final turn. Retain the signed last
        // tick until the next unprotected visit can actually clear it.
        let hidden = matches!(self.status, Some((TimedStatus::Hidden, _)));
        let speed_expires = !hidden && self.attributes[3].abs() == 1;
        for turns in &mut self.attributes {
            if !hidden || turns.abs() > 1 {
                *turns -= turns.signum();
            }
        }
        if let Some((_, turns)) = &mut self.status {
            *turns -= 1;
            if *turns == 0 {
                self.status = None;
            }
        }
        speed_expires
    }
}

#[derive(Debug, Clone)]
pub struct PhysicalActor {
    pub role_id: Option<u32>,
    pub death_credit: Option<DeathCredit>,
    pub experience_bonus_percent: f32,
    pub money_bonus_percent: f32,
    pub(super) item_heal_bonus_percent: f32,
    pub(super) equipment: equipment::EquipmentEffects,
    pub extra_drop: u32,
    pub level: i32,
    pub attributes: Attributes,
    pub(super) turn_effects: TurnEffects,
    pub vitals: CombatVitals,
    pub normal_attack: u32,
    pub(super) normal_attack_poison: Option<[bool; 5]>,
    pub(super) enemy_cues: super::enemy_cues::EnemyCues,
    pub qi_gain: i32,
    pub hit_divisor: i32,
    pub weapon_subtype: u8,
    pub magic_sword: bool,
    pub magic_sword_charge: Option<MagicSwordCharge>,
    pub poison: PoisonState,
    pub poison_immune: bool,
    /// Native condition 24 is latched by 0x4f7880, even across ordinary heals.
    pub(super) low_hp_latched: bool,
    /// 0x4f3e20 may set 25 while the slot remains enabled. Conversely,
    /// ordinary lethal damage clears it until 0x4f7880 normalizes the slot.
    pub(super) death_condition: bool,
    pub(super) leech_turns: Option<u8>,
    /// Native actor +0x244, set by the model name independently of immunity.
    pub(super) boss_model: bool,
    pub(super) turn_escape_chance: f32,
    /// Native +597 is set before the movement callback sets +598 (removed).
    pub(super) escaping: bool,
    pub unsupported_turn_effects: bool,
    pub reduced_pattern: bool,
    pub double_damage: bool,
    pub reflect: bool,
    pub cannot_evade: bool,
    pub counter: bool,
    pub critical_bonus_percent: f32,
    pub unsupported_equipment: bool,
    pub unsupported_weapon_on_hit: bool,
    pub steal_chance_percent: i32,
    pub steal_pool: StealPool,
    pub(super) corpse_drop: super::loot::CorpseDrop,
    pub(super) skill_hit_bonus_percent: f32,
    /// Native packed formation/element flags, not the GDB stat affinities.
    pub element_table: [u32; 5],
}

impl PhysicalActor {
    pub fn new(level: i32, attributes: Attributes, current: Resources) -> Self {
        Self {
            role_id: None,
            death_credit: None,
            experience_bonus_percent: 0.0,
            money_bonus_percent: 0.0,
            item_heal_bonus_percent: 0.0,
            equipment: Default::default(),
            extra_drop: 0,
            level,
            attributes,
            turn_effects: TurnEffects::default(),
            vitals: CombatVitals::new(
                Resources {
                    hp: attributes.hp,
                    qi: attributes.qi,
                    mp: attributes.mp,
                },
                current,
            ),
            normal_attack: 0,
            normal_attack_poison: None,
            enemy_cues: Default::default(),
            qi_gain: 0,
            hit_divisor: 1,
            weapon_subtype: 0,
            magic_sword: false,
            magic_sword_charge: None,
            poison: PoisonState::default(),
            poison_immune: false,
            low_hp_latched: false,
            death_condition: false,
            leech_turns: None,
            boss_model: false,
            turn_escape_chance: 0.,
            escaping: false,
            unsupported_turn_effects: false,
            reduced_pattern: false,
            double_damage: false,
            reflect: false,
            cannot_evade: false,
            counter: false,
            critical_bonus_percent: 0.0,
            unsupported_equipment: false,
            unsupported_weapon_on_hit: false,
            steal_chance_percent: 0,
            steal_pool: StealPool::default(),
            corpse_drop: Default::default(),
            skill_hit_bonus_percent: 0.,
            element_table: [0; 5],
        }
    }

    pub(super) fn effective_attributes(&self) -> Attributes {
        self.turn_effects.apply(self.attributes)
    }

    fn status(&self) -> Option<TimedStatus> {
        self.turn_effects.status.map(|(status, _)| status)
    }

    pub(super) fn control_label(&self) -> Option<&'static str> {
        match self.status()? {
            TimedStatus::Immobilized => Some("定"),
            TimedStatus::Silenced => Some("封"),
            TimedStatus::ItemSealed => Some("禁"),
            TimedStatus::Asleep => Some("眠"),
            TimedStatus::Confused => Some("乱"),
            TimedStatus::Berserk => Some("狂"),
            _ => None,
        }
    }

    pub(super) fn automatic_control(&self) -> Option<super::automatic::Control> {
        match self.status()? {
            TimedStatus::Confused => Some(super::automatic::Control::Confused),
            TimedStatus::Berserk => Some(super::automatic::Control::Berserk),
            _ => None,
        }
    }

    pub(super) fn immobilized(&self) -> bool {
        self.status() == Some(TimedStatus::Immobilized)
    }

    pub(super) fn cannot_act(&self) -> bool {
        self.status().is_some_and(TimedStatus::stops_action)
    }

    pub(super) fn silenced(&self) -> bool {
        self.status() == Some(TimedStatus::Silenced)
    }

    pub(super) fn item_sealed(&self) -> bool {
        self.status() == Some(TimedStatus::ItemSealed)
    }

    pub(super) fn has_attribute_penalty(&self) -> bool {
        self.turn_effects.attributes.iter().any(|&turns| turns < 0)
    }

    pub(super) fn can_cleanse(&self, spell: SpellStatus) -> bool {
        self.status().is_some_and(|old| spell.clears().is_some_and(|range| range.contains(&(old as usize - 1))))
    }

    pub(super) fn has_physical_barrier(&self) -> bool {
        self.status() == Some(TimedStatus::PhysicalBarrier)
    }

    pub(super) fn reflects_physical(&self) -> bool {
        self.reflect || self.status() == Some(TimedStatus::Mirror)
    }

    fn can_receive_status_order(&self) -> bool {
        self.vitals.enabled && !self.vitals.removed && self.vitals.current.hp > 0
    }

    pub(super) fn spell_statuses(&self) -> impl Iterator<Item = (SpellStatus, u16)> {
        let [attack, defense, luck, speed] = self.turn_effects.attributes;
        let timed = match self.turn_effects.status {
            Some((TimedStatus::Silenced, turns)) => Some((SpellStatus::Silenced, turns)),
            Some((TimedStatus::ItemSealed, turns)) => Some((SpellStatus::ItemSealed, turns)),
            Some((TimedStatus::Asleep, turns)) => Some((SpellStatus::Asleep, turns)),
            Some((TimedStatus::Confused, turns)) => Some((SpellStatus::Confused, turns)),
            Some((TimedStatus::Berserk, turns)) => Some((SpellStatus::Berserk, turns)),
            Some((TimedStatus::Hidden, turns)) => Some((SpellStatus::Hidden, turns)),
            Some((TimedStatus::Mirror, turns)) => Some((SpellStatus::Mirror, turns)),
            Some((TimedStatus::PhysicalBarrier, turns)) => Some((SpellStatus::PhysicalBarrier, turns)),
            Some((TimedStatus::MagicBarrier, turns)) => Some((SpellStatus::MagicBarrier, turns)),
            _ => None,
        };
        [
            (SpellStatus::AttackUp, attack.max(0) as u16),
            (SpellStatus::AttackDown, (-attack).max(0) as u16),
            (SpellStatus::DefenseUp, defense.max(0) as u16),
            (SpellStatus::DefenseDown, (-defense).max(0) as u16),
            (SpellStatus::LuckUp, luck.max(0) as u16),
            (SpellStatus::LuckDown, (-luck).max(0) as u16),
            (SpellStatus::SpeedUp, speed.max(0) as u16),
            (SpellStatus::SpeedDown, (-speed).max(0) as u16),
        ].into_iter().filter(|&(_, turns)| turns > 0).chain(timed)
    }

    // 0x4f3c70 scans the harmful flags before an enemy attempts support.
    pub(super) fn has_negative_status(&self) -> bool {
        self.poison.active.contains(&true)
            || self.has_attribute_penalty()
            || self.control_label().is_some()
    }

    pub(super) fn first_harmful_control(&self) -> Option<usize> {
        if self.poison.active.contains(&true) || self.has_attribute_penalty() {
            return None;
        }
        self.status().map(|status| status as usize - 1).filter(|index| (13..19).contains(index))
    }

    pub(super) fn has_magic_barrier(&self) -> bool {
        self.status() == Some(TimedStatus::MagicBarrier)
    }

    pub(super) fn fire_hidden(&self) -> bool {
        self.status() == Some(TimedStatus::Hidden)
    }

    pub(super) fn supports_enemy_normal_attack(&self) -> bool {
        !(901..=929).contains(&self.normal_attack)
            || matches!(self.normal_attack, 912..=915 | 922..=925 | 929)
            || TimedStatus::from_attack(self.normal_attack).is_some()
            || self.normal_attack_poison.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackOutcome {
    Hit,
    Miss,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackError {
    InvalidActor,
    InvalidTarget,
    UnsupportedOnHitEffect,
    UnsupportedEquipment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttackReport {
    pub target: usize,
    pub outcome: AttackOutcome,
    /// The action-wide critical roll can succeed even when the target evades.
    pub critical: bool,
    pub evaded: bool,
    pub reflected: bool,
    pub recipient: Option<usize>,
    /// Signed hit before the HP gauge caps the actual change.
    pub hp_delta: i32,
    pub hp_change: i32,
    /// Net changes on the target, including the ordinary hit gain before 912.
    pub qi_change: i32,
    pub mp_change: i32,
    pub charge_interrupted: bool,
    pub theft: Option<TheftReport>,
    /// Party inventory loss from enemy attack 914, distinct from player loot.
    pub stack_loss: Option<StackLoss>,
}

impl AttackReport {
    fn blocked(target: usize) -> Self {
        Self {
            target, outcome: AttackOutcome::Blocked, critical: false, evaded: false,
            reflected: false, recipient: None, hp_delta: 0, hp_change: 0,
            qi_change: 0, mp_change: 0, charge_interrupted: false, theft: None, stack_loss: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AttackPattern {
    #[default]
    Single,
    Row,
    Column,
}

#[cfg(test)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct RecoveryEffect {
    pub amounts: [i32; 3],
    pub clear_poison: [bool; 5],
    pub clear_control: [bool; 6],
    pub percent_of_maximum: [bool; 3],
    pub revive: bool,
}

/// Headless ordinary physical combat state. Command scheduling, enemy decisions,
/// special/on-hit effects and SCE/world lifecycle are separate integration layers.
pub struct BattleState {
    pub(super) feedback: feedback::Feedback,
    pub(super) revival_requests: [bool; ACTOR_SLOTS],
    pub(super) zhonglou_second_form: Option<Box<(PhysicalActor, AttackPattern)>>,
    pub(super) zhonglou_changed: u16,
    summon_templates: Vec<PhysicalActor>,
    actors: [Option<PhysicalActor>; ACTOR_SLOTS],
    formation_slots: [Option<u8>; ACTOR_SLOTS],
    pub(super) party_group_active: bool,
    /// Active 0x515200 jobs queried by 0x515ac0, distinct from 0x5155d0.
    pub(super) escape_preparation: [bool; 5],
    /// Native +225. Ghost water overrides control resets, but not HP damage.
    pub(super) escape_forced: bool,
    attack_patterns: [AttackPattern; ACTOR_SLOTS],
    arena_element: Option<usize>,
    timeline: InitiativeTimeline,
    rng: CombatRng,
    money: i32,
    pub(super) item_bag: BattleBag,
    party_magic: Option<MagicState>,
    pub(super) sword_cultivation: i32,
    pub(super) combinations: Vec<fileformats::pal3::gdb::CombinedActionDefinition>,
    must_fail: bool,
    pending_deaths: [bool; ACTOR_SLOTS],
    enemy_priorities: Option<EnemyPriorities>,
    support_priorities: Option<super::party_support::SupportPriorities>,
    pending_support: Option<super::party_support::SupportKey>,
    pub(super) attack_priorities: super::automatic::AttackPriorities,
    pending_attack: Option<super::automatic::AttackKey>,
    pub(super) tactics: [super::tactics::Tactics; 5],
    pub(super) enemy_ai_skip: [bool; ACTOR_SLOTS],
    pub(super) protection: protection::ProtectionState,
    pub(super) protection_favor: [i32; 5],
}

impl BattleState {
    pub fn new(
        actors: [Option<PhysicalActor>; ACTOR_SLOTS],
        opening: Opening,
        seed: u32,
        money: i32,
    ) -> Self {
        Self::with_rng(actors, opening, CombatRng::new(seed), money)
    }

    pub(crate) fn with_rng(
        actors: [Option<PhysicalActor>; ACTOR_SLOTS],
        opening: Opening,
        mut rng: CombatRng,
        money: i32,
    ) -> Self {
        let speeds = std::array::from_fn(|slot| {
            actors[slot]
                .as_ref()
                .map(|actor| actor.effective_attributes().speed)
        });
        let timeline = InitiativeTimeline::new(speeds, opening, &mut rng);
        // 0x4f8bb0 reads the role definition again, including the full steal
        // pool. Snapshot each summonable species before any combat mutations.
        let summon_templates = [7378, 7395]
            .into_iter()
            .filter_map(|id| {
                let base = actors[5..]
                    .iter()
                    .flatten()
                    .find(|a| a.role_id == Some(id))?;
                Some(base.replacement())
            })
            .collect();
        Self {
            zhonglou_second_form: None,
            zhonglou_changed: 0,
            summon_templates,
            enemy_ai_skip: super::ai::initial_skip_mask(&actors),
            protection: Default::default(),
            protection_favor: [0; 5],
            actors,
            formation_slots: [None; ACTOR_SLOTS],
            party_group_active: false,
            escape_preparation: [false; 5],
            escape_forced: false,
            attack_patterns: [AttackPattern::Single; ACTOR_SLOTS],
            arena_element: None,
            timeline,
            rng,
            money,
            feedback: Default::default(),
            revival_requests: [false; ACTOR_SLOTS],
            item_bag: BattleBag::default(),
            party_magic: None,
            sword_cultivation: 0,
            combinations: Vec::new(),
            must_fail: false,
            pending_deaths: [false; ACTOR_SLOTS],
            enemy_priorities: None,
            support_priorities: None,
            pending_support: None,
            attack_priorities: Default::default(),
            pending_attack: None,
            // Standalone combat records are zeroed. BattleSetup copies the
            // world's six strategy bytes before the first selection scan.
            tactics: [super::tactics::Tactics {
                support_first: false,
                ..Default::default()
            }; 5],
        }
    }

    pub(super) fn start_sword_release(&mut self, allies: bool) -> Option<(u32, SpellTargets)> {
        let charge = self.actors[0].as_mut()?.magic_sword_charge.as_mut()?;
        charge.charge = 0.;
        let id = charge.spell_id;
        let mask = std::array::from_fn(|i| {
            (i < 5) == allies && self.actor(i).is_some_and(|a| !a.vitals.removed)
        });
        Some((id, SpellTargets::Group(mask)))
    }

    pub(super) fn set_party_magic(&mut self, magic: MagicState) {
        self.party_magic = Some(magic);
    }

    pub(super) fn party_magic(&self) -> Option<&MagicState> {
        self.party_magic.as_ref()
    }

    pub(super) fn record_party_cast(&mut self, source: usize, spell: u32) {
        if let Some(magic) = self.party_magic.as_mut() {
            magic.record_cast(source, spell);
        }
    }

    fn roll_corpse_drop(&mut self, target: usize, spell: u32) {
        if target < 5 {
            return;
        }
        // 0x4fa8b0 checks occupancy, unlike rear-row protection which checks HP.
        let center = (0..5).any(|i| self.actors[i].is_some() && self.formation_slots[i] == Some(6));
        let Some(actor) = self.actors[target].as_mut() else {
            return;
        };
        if let Some(item) =
            actor
                .corpse_drop
                .roll(spell, actor.vitals.current.hp, center, &mut self.rng)
        {
            actor.extra_drop = item;
        }
    }

    pub fn actor(&self, slot: usize) -> Option<&PhysicalActor> {
        self.actors.get(slot)?.as_ref()
    }

    pub(super) fn formation_slot(&self, slot: usize) -> Option<u8> {
        self.formation_slots.get(slot).copied().flatten()
    }

    pub(super) fn party_formation(&self) -> [Option<u8>; 5] {
        std::array::from_fn(|slot| self.actor(slot).and(self.formation_slot(slot)))
    }

    /// 0x4f0750 checks the enabled byte and four control flags. A sealed,
    /// hidden or defending role is still eligible, including as a swap target.
    pub(super) fn movable_party_member(&self, slot: usize) -> bool {
        slot < 5
            && self.actor(slot).is_some_and(|actor| {
                actor.vitals.enabled && !actor.cannot_act() && actor.automatic_control().is_none()
            })
            && matches!(self.formation_slot(slot), Some(1..=6))
    }

    /// 0x4de56b commits each drop to +470 before allocating visual group 27.
    /// Do not swap actor slots, task owners, target masks, or their meters.
    pub(super) fn move_party_member(&mut self, slot: usize, to: u8) -> bool {
        if !self.movable_party_member(slot)
            || !(1..=6).contains(&to)
            || self.formation_slots[slot] == Some(to)
        {
            return false;
        }
        if let Some(other) = self.party_formation().iter().position(|p| *p == Some(to)) {
            if !self.movable_party_member(other) {
                return false;
            }
            self.formation_slots[other] = self.formation_slots[slot];
        }
        self.formation_slots[slot] = Some(to);
        true
    }

    pub(super) fn set_formation(
        &mut self,
        slots: [Option<u8>; ACTOR_SLOTS],
        patterns: [AttackPattern; ACTOR_SLOTS],
    ) {
        self.formation_slots = slots;
        self.attack_patterns = patterns;
    }

    pub(super) fn set_arena_element(&mut self, element: usize) {
        self.arena_element = (element < 5).then_some(element);
    }

    fn position_element(&self, source: usize) -> Option<usize> {
        // 0x4f9c2d reads the stored formation value directly. Terrain rotates
        // the physical targeting grid, not the caster's elemental affinity.
        let slot = usize::from(self.formation_slots[source]?.checked_sub(1)?);
        (slot < 5).then_some(slot)
    }

    // 0x4ef980 captures slots, not actor identities or positions. Keep a
    // compact mask because the native command array contains 1024 entries.
    pub(super) fn single_weapon(&self, source: usize) -> bool {
        self.attack_patterns[source] == AttackPattern::Single
    }

    pub(super) fn attack_mask(&self, source: usize, target: usize) -> u16 {
        self.attack_targets(source, target)
            .into_iter()
            .fold(0, |bits, slot| bits | (1 << slot))
    }

    fn attack_sector(&self, slot: usize) -> Option<(usize, usize)> {
        let index = usize::from(self.formation_slots[slot]?.checked_sub(1)?);
        if slot >= 5 {
            [(1, 0), (2, 1), (1, 2), (0, 0), (0, 2), (1, 1)]
                .get(index)
                .copied()
        } else if index == 5 {
            Some((1, 1))
        } else {
            // 0x4fa6a0 / 0x4fa760 rotate the ring [1, 2, 4, 3, 5].
            let rank = *[0, 1, 3, 2, 4].get(index)?;
            let start = [4, 0, 2, 1, 3][self.arena_element.unwrap_or(0)];
            Some([(2, 1), (1, 0), (0, 0), (0, 2), (1, 2)][(rank + 5 - start) % 5])
        }
    }

    /// 0x4efaf0 chooses one rest position or a midpoint from the stored
    /// packet. Dead and moved targets keep their bits during this lookup.
    pub(super) fn attack_contact_slots(&self, mask: u16) -> Option<(usize, Option<usize>)> {
        let has = |i: usize| mask & (1 << i) != 0;
        let mut slots = (0..ACTOR_SLOTS).filter(|&i| has(i));
        let first = slots.next()?;
        let Some(second) = slots.next() else {
            return Some((first, None));
        };
        if first >= 5 {
            // The enemy-side cases at 0x4efb6c use absolute slot numbers,
            // including the virtual middle of a row missing its center.
            return Some(if has(8) && has(9) {
                (8, Some(9))
            } else if has(5) && has(7) {
                (10, None)
            } else if has(6) && !has(10) {
                (6, None)
            } else if has(5) && has(10) {
                (5, Some(10))
            } else if has(7) && has(10) {
                (10, Some(7))
            } else if has(5) && has(8) {
                (8, None)
            } else if has(7) && has(9) {
                (9, None)
            } else if has(6) && has(10) {
                (10, None)
            } else {
                (first, None)
            });
        }
        let row = self.attack_sector(first)?.0;
        if second < 5 && row == self.attack_sector(second)?.0 {
            let Some(third) = slots.next() else {
                return Some((first, Some(second)));
            };
            for i in [first, second, third] {
                if self.formation_slots[i] == Some(6) {
                    return Some((i, None));
                }
            }
        }
        // 0x4efd35 compares the first position to board+5088,5090,5098.
        let front = row == 0 || self.formation_slots[first] == Some(6);
        Some((if front { first } else { second }, None))
    }

    fn attack_targets(&self, source: usize, target: usize) -> Vec<usize> {
        let pattern = self.attack_patterns[source];
        if pattern == AttackPattern::Single {
            // 0x4ef980 keeps packet+0xc and disables the group mask.
            return vec![target];
        }
        let sector = |slot: usize| {
            let (row, column) = self.attack_sector(slot)?;
            match pattern {
                AttackPattern::Row => Some(row),
                AttackPattern::Column => Some(column),
                AttackPattern::Single => None,
            }
        };
        // Row and column packets instead clear +0xc. The chosen slot still
        // supplies the sector but must pass the same gates as its neighbors.
        // 0x4f0a10 visits the captured mask in ascending slot order.
        let primary = sector(target);
        (0..ACTOR_SLOTS)
            .filter(|&slot| {
                (slot < 5) == (target < 5)
                    && (slot == target || (primary.is_some() && sector(slot) == primary))
                    && self.actor(slot).is_some_and(|actor| {
                        actor.vitals.enabled && !actor.vitals.removed && !actor.escaping
                    })
            })
            .collect()
    }

    pub fn timeline(&self) -> &InitiativeTimeline {
        &self.timeline
    }
    pub fn timeline_mut(&mut self) -> &mut InitiativeTimeline {
        &mut self.timeline
    }
    #[cfg(test)]
    pub(super) fn actor_mut_for_test(&mut self, slot: usize) -> &mut PhysicalActor {
        self.actors[slot].as_mut().unwrap()
    }

    #[cfg(test)]
    pub(super) fn seed_decision_for_test(&mut self, seed: u32) {
        self.rng = CombatRng::new(seed);
    }

    pub fn rng(&self) -> &CombatRng {
        &self.rng
    }
    pub fn money(&self) -> i32 {
        self.money
    }

    pub fn set_must_fail(&mut self, must_fail: bool) {
        self.must_fail = must_fail;
    }

    pub(super) fn take_deaths(&mut self) -> [bool; ACTOR_SLOTS] {
        std::mem::take(&mut self.pending_deaths)
    }

    pub(super) fn pending_death(&self, slot: usize) -> bool {
        self.pending_deaths.get(slot) == Some(&true)
            && self.actor(slot).is_some_and(|actor| actor.vitals.enabled && actor.vitals.current.hp == 0)
    }

    pub(super) fn clear_victory_invulnerability(&mut self) {
        for actor in self.actors[..5].iter_mut().flatten() {
            // 0x4f8af0 clears 14, 17 and 23 before group 24 starts.
            if actor.fire_hidden() || actor.cannot_act() {
                actor.turn_effects.status = None;
            }
            actor.vitals.invulnerable = false;
        }
    }

    /// Native 0x4f7880, before terminal selection and presentation updates.
    /// Returns newly disabled slots, not animation completion or actor removal.
    pub fn normalize_resources(&mut self) -> [bool; ACTOR_SLOTS] {
        std::array::from_fn(|slot| {
            let Some(actor) = self.actors[slot].as_mut() else {
                return false;
            };
            let current = &mut actor.vitals.current;
            current.hp = current.hp.max(0);
            current.qi = current.qi.max(0);
            current.mp = current.mp.max(0);
            let disabled = actor.vitals.enabled && current.hp == 0;
            if current.hp == 0 {
                actor.vitals.enabled = false;
                actor.low_hp_latched = false;
                actor.death_condition = true;
            } else if current.hp < actor.vitals.maximum.hp / 10 {
                // 0x4f7880 sets 24 on entry into this band. Healing alone
                // does not remove it, including at subsequent normalizations.
                actor.low_hp_latched = true;
            }
            disabled
        })
    }

    pub(super) fn set_defending(&mut self, slot: usize, defending: bool) {
        if let Some(actor) = self.actors.get_mut(slot).and_then(Option::as_mut) {
            actor.vitals.defending = defending;
        }
    }

    pub(super) fn advance_magic_sword_charge(&mut self, source: usize) {
        if source == 0 {
            if let Some(actor) = self.actors[source].as_mut() {
                if actor.magic_sword {
                    if let Some(charge) = actor.magic_sword_charge.as_mut() {
                        charge.advance_marker();
                    }
                }
            }
        }
    }

    pub fn choose_enemy_physical(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
    ) -> Result<Option<usize>, AiError> {
        self.choose_enemy_physical_with_rest(source, profile, [true; ACTOR_SLOTS])
    }

    // 0x4f0210 gates only the physical proposal. Leave the target in the
    // sampling pool and keep the spell rolls for that slot.
    fn physical_candidates(&self, source: usize, mut rest: [bool; ACTOR_SLOTS]) -> [bool; ACTOR_SLOTS] {
        if let Some(element) = self.arena_element
            && matches!(self.attack_patterns.get(source), Some(AttackPattern::Single | AttackPattern::Row))
            // 0x4f0210 tests presence and HP, independently of the
            // enabled byte that controls whether this actor can act.
            && (0..5).any(|i| self.formation_slots[i] == Some(6)
                && self.actor(i).is_some_and(|a| !a.vitals.removed && a.vitals.current.hp > 0))
        {
            let rear = [5, 1, 4, 2, 3][element];
            for (i, eligible) in rest[..5].iter_mut().enumerate() {
                *eligible &= self.formation_slots[i] != Some(rear);
            }
        }
        rest
    }

    pub fn choose_enemy_physical_with_rest(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
    ) -> Result<Option<usize>, AiError> {
        let eligible = self.physical_candidates(source, at_rest);
        choose_noncasting(
            &self.actors,
            source,
            profile,
            &mut self.rng,
            eligible,
            self.enemy_ai_skip,
        )
    }

    // 0x4f7fc0 precedes both the manual prompt and each automatic retry.
    pub(super) fn begin_party_decision(&mut self) {
        self.rng.next_u15();
    }

    pub(super) fn party_order(
        &mut self,
        source: usize,
        rest: [bool; ACTOR_SLOTS],
        magic: &crate::openpal3::states::magic::MagicState,
        data: &crate::openpal3::loaders::stats::StatsData,
        timed: impl Fn(u32) -> bool,
    ) -> Option<super::automatic::Order> {
        let flags = *self.tactics.get(source)?;
        let control = self.actor(source)?.automatic_control();
        if !flags.automatic && control.is_none() {
            return None;
        }
        self.begin_party_decision();
        self.choose_party_action(source, rest, magic, data, timed, false)
    }

    /// 0x4d86d0 starts after the readiness draw. A direct 0x4d8af0 entry
    /// bypasses both support and the controller's source HP check.
    pub(super) fn choose_party_action(
        &mut self,
        source: usize,
        rest: [bool; ACTOR_SLOTS],
        magic: &crate::openpal3::states::magic::MagicState,
        data: &crate::openpal3::loaders::stats::StatsData,
        timed: impl Fn(u32) -> bool,
        direct: bool,
    ) -> Option<super::automatic::Order> {
        self.pending_support = None;
        self.pending_attack = None;
        let flags = *self.tactics.get(source)?;
        let actor = self.actor(source)?;
        if !direct && (!actor.vitals.enabled || actor.vitals.current.hp == 0) {
            return None;
        }
        let control = actor.automatic_control();
        let magic = self.party_magic.as_ref().unwrap_or(magic);
        let available = |id| {
            timed(id)
                && data
                    .magic(id)
                    .is_none_or(|spell| self.party_extra_available(source, spell))
        };
        let mut rng = self.rng;
        let support = (!direct && flags.support_first)
            .then(|| {
                super::party_support::choose_tagged(
                    &self.actors,
                    source,
                    &mut rng,
                    magic,
                    data,
                    &self.item_bag,
                    available,
                    flags,
                    self.support_priorities.as_ref(),
                )
            })
            .flatten();
        let (order, support_key) = if let Some((order, key)) = support {
            (Some(order), key)
        } else {
            let choice = super::automatic::select(
                &self.actors,
                source,
                control,
                rest,
                &mut rng,
                magic,
                data,
                &self.item_bag,
                available,
                flags,
                &self.attack_priorities,
            );
            self.pending_attack = choice.and_then(|(_, key)| key);
            (choice.map(|(order, _)| order), None)
        };
        self.pending_support = support_key;
        self.rng = rng;
        order
    }

    pub(super) fn register_party_order(&mut self, id: u64) {
        if let Some(key) = self.pending_support.take() {
            self.support_priorities
                .get_or_insert_with(|| {
                    super::party_support::SupportPriorities::capture(&self.actors)
                })
                .register(key, id);
        }
        if let Some(key) = self.pending_attack.take() {
            self.attack_priorities.register(key, id);
        }
    }

    #[cfg(test)]
    pub(super) fn refresh_enemy_priorities(&mut self) {
        self.refresh_priorities(|_| false);
    }

    pub(super) fn refresh_priorities(&mut self, active: impl Fn(u64) -> bool) {
        self.enemy_priorities = Some(EnemyPriorities::capture(&self.actors));
        self.support_priorities
            .get_or_insert_with(|| super::party_support::SupportPriorities::capture(&self.actors))
            .refresh(&self.actors, &active);
        self.attack_priorities.refresh(&self.actors, active);
    }

    pub fn choose_enemy_offensive_action(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<Option<EnemyAction>, AiError> {
        let eligible = self.physical_candidates(source, at_rest);
        super::ai::choose_action(
            &self.actors,
            source,
            profile,
            &mut self.rng,
            eligible,
            Some(data),
            self.enemy_priorities.as_ref(),
            self.enemy_ai_skip,
        )
    }

    /// Resolves effects after preparation, not player-command submission.
    /// Read effective stats at the hit marker and apply equipment effects to the actual recipient.
    pub fn resolve_physical(
        &mut self,
        source: usize,
        target: usize,
    ) -> Result<AttackReport, AttackError> {
        self.resolve_physical_with_theft_notice(source, target, || true)
    }

    /// The host may supply actual theft-notice allocation. The headless default
    /// assumes presentation capacity; allocation failure changes native awards.
    pub fn resolve_physical_with_theft_notice(
        &mut self,
        source: usize,
        target: usize,
        allocate_notice: impl FnMut() -> bool,
    ) -> Result<AttackReport, AttackError> {
        self.resolve_command_hit(source, target, false, allocate_notice)
    }

    pub(super) fn resolve_command_hit(
        &mut self,
        source: usize,
        target: usize,
        automatic: bool,
        mut allocate_notice: impl FnMut() -> bool,
    ) -> Result<AttackReport, AttackError> {
        self.validate_physical(source, target, automatic, false)?;
        let critical = self.roll_critical(source);
        self.resolve_physical_effect(source, target, critical, &mut allocate_notice)
    }

    /// An already-started native marker can dispatch multiple effects without
    /// yielding to death presentation. HP zero is not completed actor removal.
    #[cfg(test)]
    fn resolve_physical_batch(
        &mut self,
        source: usize,
        target: usize,
        automatic: bool,
        count: usize,
        at_rest: [bool; ACTOR_SLOTS],
        allocate_notice: impl FnMut() -> bool,
    ) -> Result<Vec<AttackReport>, AttackError> {
        let mask = self.attack_mask(source, target);
        self.resolve_captured_hits(
            source,
            target,
            automatic,
            mask,
            count,
            at_rest,
            allocate_notice,
        )
    }

    pub(super) fn resolve_captured_hits(
        &mut self,
        source: usize,
        target: usize,
        automatic: bool,
        mask: u16,
        count: usize,
        at_rest: [bool; ACTOR_SLOTS],
        mut allocate_notice: impl FnMut() -> bool,
    ) -> Result<Vec<AttackReport>, AttackError> {
        self.validate_effect_pair(source, target, automatic)?;
        let mut reports = Vec::new();
        for _ in 0..count {
            // One critical roll per packet, then independent evasion, damage
            // and status rolls for each target.
            let critical = self.roll_critical(source);
            for target in (0..ACTOR_SLOTS).filter(|i| mask & (1 << i) != 0) {
                if !at_rest[target] && self.actor(target).unwrap().vitals.enabled {
                    if self.actor(target).unwrap().has_physical_barrier() {
                        self.feedback.barrier(target);
                    } else {
                        self.feedback.miss(target);
                    }
                    reports.push(AttackReport {
                        outcome: AttackOutcome::Miss,
                        evaded: true,
                        critical,
                        ..AttackReport::blocked(target)
                    });
                    continue;
                }
                reports.push(self.resolve_physical_effect(
                    source,
                    target,
                    critical,
                    &mut allocate_notice,
                )?);
            }
        }
        Ok(reports)
    }

    fn roll_critical(&mut self, source: usize) -> bool {
        let luck = self.actor(source).unwrap().effective_attributes().luck;
        luck > 0 && self.roll_percent((f64::from(luck / 2).sqrt() * 10.0) as i32)
    }

    fn resolve_physical_effect(
        &mut self,
        source: usize,
        target: usize,
        critical: bool,
        allocate_notice: &mut impl FnMut() -> bool,
    ) -> Result<AttackReport, AttackError> {
        let attacker = self.actor(source).ok_or(AttackError::InvalidActor)?.clone();
        let defender = self
            .actor(target)
            .ok_or(AttackError::InvalidTarget)?
            .clone();
        let attack_stats = attacker.effective_attributes();
        let defense_stats = defender.effective_attributes();
        let mut report = AttackReport::blocked(target);
        report.critical = critical;
        if !defender.vitals.enabled || defender.has_physical_barrier() {
            if defender.has_physical_barrier() {
                self.feedback.barrier(target);
            }
            return Ok(report);
        }
        // Native enemies do not make the party's speed-based evasion roll.
        let mut evaded = target < 5
            && self.roll_percent(
                defense_stats
                    .speed
                    .wrapping_sub(attack_stats.speed)
                    .wrapping_mul(5)
                    .max(0),
            );
        if defender.cannot_evade || defender.reflects_physical() || defender.cannot_act() {
            evaded = false;
        }
        report.evaded = evaded;
        let mut delta = if defender.vitals.invulnerable {
            0
        } else {
            physical_contribution(&attacker, &defender, source < 5, &mut self.rng)
        };
        if evaded || delta >= 0 {
            self.feedback.dodge(target);
            report.outcome = AttackOutcome::Miss;
            return Ok(report);
        }
        report.outcome = AttackOutcome::Hit;
        if critical {
            delta = native_integer((f64::from(delta) * f64::from(1.3f32)) as f32);
            let bonus = native_integer(
                (f64::from(delta) * f64::from(attacker.critical_bonus_percent) * f64::from(0.01f32))
                    as f32,
            );
            delta = delta.wrapping_add(bonus);
        }
        // This draw occurs on every ordinary hit, even without a counter ability.
        let reflected =
            defender.reflects_physical() || (self.rng.next_u15() % 1024 < 41 && defender.counter);
        report.reflected = reflected;
        // 0x4f0a10 keeps the selected defender for evasion, damage,
        // counters and the Qi credit. A successful group 18 intercepts
        // the HP packet, weapon effects, theft and secondary status roll.
        let guarded = !reflected && target < 5 && self.protects_hit(source, target);
        let recipient = if reflected {
            source
        } else if guarded {
            0
        } else {
            target
        };
        let recipient_before = self.actor(recipient).unwrap();
        let old_mp = recipient_before.vitals.current.mp;
        let luck = recipient_before.effective_attributes().luck;
        report.recipient = Some(recipient);
        (report.hp_change, report.hp_delta) = self.apply_hp_packet_with_reaction(
            recipient,
            delta,
            if reflected { target } else { source } as i32,
            !reflected,
        );
        if !reflected {
            if guarded {
                self.protection_favor[target] = (self.protection_favor[target] + 1).min(999);
            } else {
                report.charge_interrupted =
                    super::magic::hp_return_negative(report.hp_change, report.hp_delta)
                        && self.recoil_charge(target, false);
            }
            if target < 5 {
                let actor = self.actors[target].as_mut().unwrap();
                actor.vitals.change_qi(attacker.qi_gain);
            }
            if source >= 5 {
                // Native case 4 consumes RNG even for 922..925 and for 929
                // (0x4f1fa0 case 30 returns without applying a status).
                // It uses target luck, not the case-3
                // party-level/minimum-luck formula.
                let chance = attack_stats.luck.wrapping_sub(luck).wrapping_add(5);
                // 0x4f1cc0 runs after lethal cleanup. A fresh poison can
                // survive normalization and appear on the victory card.
                if self.roll_percent(chance) {
                    match attacker.normal_attack {
                        912 => self.drain_on_hit(source, recipient),
                        913 => enemy_money_attempt(self.money, &mut self.rng),
                        914 => report.stack_loss = self.item_bag.take(&mut self.rng),
                        915 => {
                            self.random_poison_on_hit(recipient);
                        }
                        id => {
                            if let Some(status) = TimedStatus::from_attack(id) {
                                self.apply_control(recipient, status);
                            } else if let Some(poison) = attacker.normal_attack_poison {
                                for (index, apply) in poison.into_iter().enumerate() {
                                    if apply {
                                        self.set_poison(recipient, index, true)
                                            .expect("validated on-hit target");
                                    }
                                }
                            }
                        }
                    }
                }
            }
            self.apply_weapon_on_hit(source, recipient);
            let after = self.actor(target).unwrap().vitals.current;
            report.qi_change = after.qi.wrapping_sub(defender.vitals.current.qi);
            report.mp_change = self
                .actor(recipient)
                .unwrap()
                .vitals
                .current
                .mp
                .wrapping_sub(old_mp);
            if self.roll_percent(attacker.steal_chance_percent) {
                let theft = self.actors[recipient]
                    .as_mut()
                    .unwrap()
                    .steal_pool
                    .take(&mut self.rng, allocate_notice);
                self.money = self.money.wrapping_add(theft.money);
                report.theft = Some(theft);
            }
        }
        Ok(report)
    }

    fn drain_on_hit(&mut self, source: usize, target: usize) {
        // 0x4f3380 then 0x4f33d0. Each credit uses the pre-discount
        // request, even if the debit was discounted or the receiver is full.
        let available = self.actor(target).unwrap().vitals.current;
        let mp = available.mp.clamp(0, 10);
        let qi = available.qi.clamp(0, 10);
        self.display_drain(target, -mp, true);
        self.display_drain(source, mp, true);
        self.display_drain(target, -qi, false);
        self.display_drain(source, qi, false);
    }

    fn random_poison_on_hit(&mut self, target: usize) -> bool {
        // 0x4f3d10 checks state 26 and existing poison. Attack 915 calls
        // this after HP cleanup, item 6125 before applying its damage.
        // Fire Hide rejects the write only after the draw.
        let actor = self.actors[target].as_mut().unwrap();
        if actor.poison_immune || actor.poison.active.contains(&true) {
            return false;
        }
        let index = (self.rng.next_u15() % 5) as usize;
        self.set_poison(target, index, true)
            .expect("checked poison target")
    }

    fn apply_control(&mut self, target: usize, status: TimedStatus) {
        if self.actors[target].as_ref().unwrap().vitals.invulnerable {
            return;
        }
        let vital = &self.actors[target].as_ref().unwrap().vitals;
        self.feedback
            .clear_exclusive(target, status as usize, vital.enabled);
        self.feedback
            .condition(target, status as usize, vital.current.hp);
        let turns = match status {
            TimedStatus::Immobilized => 4,
            TimedStatus::Asleep => 2 + (self.rng.next_u15() % 7) as u16,
            TimedStatus::Silenced
            | TimedStatus::ItemSealed
            | TimedStatus::Confused
            | TimedStatus::Berserk => 32767,
            _ => unreachable!("barriers are not control effects"),
        };
        self.actors[target].as_mut().unwrap().turn_effects.status = Some((status, turns));
        if (status.stops_action() || matches!(status, TimedStatus::Confused | TimedStatus::Berserk))
            && !self.escape_forced
            && self
                .timeline
                .meter(target)
                .is_some_and(|meter| meter.preparing)
        {
            self.timeline.reset_progress(target);
        }
    }

    pub(super) fn validate_physical(
        &self,
        source: usize,
        target: usize,
        automatic: bool,
        target_was_dying: bool,
    ) -> Result<(), AttackError> {
        let attacker = self.actor(source).ok_or(AttackError::InvalidActor)?;
        let defender = self.actor(target).ok_or(AttackError::InvalidTarget)?;
        if !attacker.vitals.enabled
            || attacker.vitals.removed
            || attacker.vitals.current.hp <= 0
            || attacker.cannot_act()
        {
            return Err(AttackError::InvalidActor);
        }
        // Native confusion/berserk can still pick an enabled departed ally.
        // A single packet keeps its target. Rows/columns capture a filtered
        // mask, which can be empty even though the anchor was selectable.
        let same_side_enemy = automatic && source >= 5 && target >= 5;
        if (defender.vitals.removed && !same_side_enemy)
            || (defender.vitals.current.hp <= 0 && !target_was_dying)
        {
            return Err(AttackError::InvalidTarget);
        }
        self.validate_effect_pair(source, target, automatic)
    }

    /// Enemy spell effect stage (native 0x4f1070), not command preparation.
    /// Explicit target masks remain stable through death and movement. Costs are
    /// paid once after all targets, including when every single-target hit misses.
    pub fn resolve_enemy_spell(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        spell_id: u32,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
    ) -> Result<SpellReport, SpellError> {
        self.validate_enemy_spell(source, profile, spell_id, targets, data, true, false)?;
        self.resolve_enemy_spell_packet(source, profile, spell_id, targets, at_rest, data, false)
    }

    pub(super) fn validate_enemy_spell(
        &self,
        source: usize,
        profile: &EnemyAiProfile,
        spell_id: u32,
        targets: SpellTargets,
        data: &crate::openpal3::loaders::stats::StatsData,
        admission: bool,
        confused: bool,
    ) -> Result<Vec<usize>, SpellError> {
        let caster = self.actor(source).ok_or(SpellError::InvalidActor)?;
        if source < 5
            || (admission
                && (!caster.vitals.enabled
                    || caster.vitals.removed
                    || caster.vitals.current.hp <= 0))
        {
            return Err(SpellError::InvalidActor);
        }
        if profile.stale_form(caster) {
            return Err(SpellError::UnsupportedBoss);
        }
        if !profile.spells.contains(&spell_id) {
            return Err(SpellError::NotOwned);
        }
        let spell = data.magic(spell_id).ok_or(SpellError::UnknownSpell)?;
        let recovering = enemy_hp_recovery(spell);
        let condition = condition_packet(spell) || enemy_effects::is_call(spell);
        if admission && enemy_effects::is_call(spell) && !enemy_effects::can_call(&self.actors) {
            return Err(SpellError::InvalidTarget);
        }
        if !recovering && !condition {
            if spell.kind != 2 || !matches!(spell.target_mode, 3 | 4) {
                return Err(SpellError::UnsupportedKind);
            }
            if spell.special_effect != 0
                || spell.conditions[5..].iter().any(|&value| value != 0)
                || spell.conditions[..5]
                    .iter()
                    .any(|&value| !matches!(value, 0..=2))
            {
                return Err(SpellError::UnsupportedConditions);
            }
            if spell.resource_amounts[0] > 0
                || (spell.resource_amounts[0] == 0
                    && !spell.conditions[..5].iter().any(|&value| value != 0))
                || spell.resource_modes[0] != 0
                || spell.resource_amounts[1..].iter().any(|&value| value != 0)
            {
                return Err(SpellError::UnsupportedResources);
            }
        }
        if spell.prerequisite != -1 {
            return Err(SpellError::UnsupportedPrerequisite);
        }
        if admission && caster.vitals.current.mp < spell.mp_cost {
            return Err(SpellError::InsufficientMp);
        }
        if caster.unsupported_equipment {
            return Err(SpellError::UnsupportedEquipment);
        }
        let selected: Vec<_> = match (spell.target_mode, targets) {
            (1 | 3, SpellTargets::Single(target)) => vec![target],
            (2 | 4, SpellTargets::Group(mask)) => mask
                .into_iter()
                .enumerate()
                .filter_map(|(slot, selected)| selected.then_some(slot))
                .collect(),
            _ => return Err(SpellError::InvalidTarget),
        };
        let random_target = confused && matches!(targets, SpellTargets::Single(_));
        for &target in &selected {
            let actor = self.actor(target).ok_or(SpellError::InvalidTarget)?;
            // 0x4d9920 may still issue a single-target cure before
            // normalization. This does not revive a disabled actor.
            let pending_cure = spell.kind == 3
                && spell.target_mode == 1
                && !actor.vitals.removed
                && self.pending_death(target);
            // 0x4f0830 excludes +598 from group masks. 0x4d9920 and
            // 0x4d9e20 keep enabled single targets even after departure.
            // The later movement and HP gates decide the actual result.
            let rejected = match targets {
                SpellTargets::Group(_) => actor.vitals.removed,
                SpellTargets::Single(_) if recovering => !actor.vitals.enabled,
                SpellTargets::Single(_) if condition || random_target => {
                    !actor.vitals.enabled || (actor.vitals.current.hp <= 0 && !pending_cure)
                }
                _ => false,
            };
            if (!random_target && matches!(spell.target_mode, 1 | 2) != (target >= 5))
                || (admission && rejected)
            {
                return Err(SpellError::InvalidTarget);
            }
            if actor.unsupported_equipment {
                return Err(SpellError::UnsupportedEquipment);
            }
        }
        Ok(selected)
    }

    /// Once the presentation callback has admitted a packet, costs are not
    /// rechecked at its later effect timestamp (native 0x500220).
    pub(super) fn resolve_enemy_spell_packet(
        &mut self,
        source: usize,
        profile: &EnemyAiProfile,
        spell_id: u32,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        data: &crate::openpal3::loaders::stats::StatsData,
        confused: bool,
    ) -> Result<SpellReport, SpellError> {
        let selected =
            self.validate_enemy_spell(source, profile, spell_id, targets, data, false, confused)?;
        let spell = data.magic(spell_id).unwrap();
        if enemy_effects::is_call(spell) {
            return self.resolve_call(source, spell, targets, at_rest, data);
        }
        if condition_packet(spell) {
            return self.resolve_condition_spell(source, spell, targets, at_rest);
        }
        let recovering = enemy_hp_recovery(spell);
        let level = self.actor(source).unwrap().level;
        let mut report = SpellReport::default();
        for target in selected {
            // 0x4f1070 checks distance, then barrier 22, before each roll.
            // This applies to friendly healing and offensive spells alike.
            let missed = !spell.allow_moving_target && !at_rest[target];
            if missed {
                self.feedback.miss(target);
                report.targets.push(SpellTargetReport {
                    target,
                    missed: true,
                    hp_change: 0,
                    hp_delta: 0,
                    poison_changed: false,
                    status_applied: None,
                    charge_restarted: false,
                });
                continue;
            }
            let actor = self.actors[target].as_mut().unwrap();
            if actor.has_magic_barrier() {
                continue;
            }
            let unavailable = !actor.vitals.enabled || actor.vitals.removed;
            let mut poison_changed = false;
            for (index, &request) in spell.conditions[..5].iter().enumerate() {
                if request != 0 {
                    let changed = actor.poison.set(
                        index,
                        request == 1,
                        actor.vitals.invulnerable,
                        actor.poison_immune,
                    );
                    if changed && request == 1 {
                        self.feedback
                            .condition(target, index + 1, actor.vitals.current.hp);
                    }
                    poison_changed |= changed;
                }
            }
            let (hp_change, hp_delta) = if spell.resource_amounts[0] != 0 {
                // Roll before HP validation, including full, fallen and hidden
                // slots. 0x4eef20 scales the rolled value for 241 afterwards.
                let mut delta = enemy_spell_delta(level, spell.resource_amounts[0], &mut self.rng);
                if spell.resource_modes[0] == 1 {
                    delta = actor.vitals.maximum.hp.wrapping_mul(delta) / 100;
                }
                self.apply_hp_packet(target, delta, source as i32)
            } else {
                (0, 0)
            };
            report.targets.push(SpellTargetReport {
                target,
                missed: recovering && unavailable,
                hp_change,
                hp_delta,
                poison_changed,
                status_applied: None,
                charge_restarted: super::magic::hp_return_negative(hp_change, hp_delta)
                    && self.interrupt_magic_charge(target, spell),
            });
            self.roll_corpse_drop(target, spell.id);
        }
        let caster = self.actors[source].as_mut().unwrap();
        let before = caster.vitals.current;
        caster.vitals.change_qi(spell.qi_cost.wrapping_neg());
        caster.vitals.change_mp(spell.mp_cost.wrapping_neg());
        report.qi_change = caster.vitals.current.qi.wrapping_sub(before.qi);
        report.mp_change = caster.vitals.current.mp.wrapping_sub(before.mp);
        report.self_burst = self.finish_enemy_spell(source, spell_id);
        Ok(report)
    }

    pub fn set_poison(
        &mut self,
        slot: usize,
        index: usize,
        enabled: bool,
    ) -> Result<bool, SpellError> {
        if index >= 5 {
            return Err(SpellError::UnsupportedConditions);
        }
        let actor = self
            .actors
            .get_mut(slot)
            .and_then(Option::as_mut)
            .ok_or(SpellError::InvalidActor)?;
        let changed = actor.poison.set(
            index,
            enabled,
            actor.vitals.invulnerable,
            actor.poison_immune,
        );
        if changed && enabled {
            self.feedback
                .condition(slot, index + 1, actor.vitals.current.hp);
        }
        Ok(changed)
    }

    pub(super) fn party_spell_target_mask(
        &self,
        spell: &fileformats::pal3::gdb::MagicDefinition,
    ) -> [bool; ACTOR_SLOTS] {
        if let Some(mask) = self.party_extra_targets(spell) {
            return mask;
        }
        if condition_packet(spell) {
            return std::array::from_fn(|slot| {
                (slot < 5) == (spell.target_mode == 1)
                    && self
                        .actor(slot)
                        .is_some_and(PhysicalActor::can_receive_status_order)
            });
        }
        let Some(hp) = party_hp_effect(spell) else {
            return [false; ACTOR_SLOTS];
        };
        // 0x4f0830 snapshots every occupied, non-departed slot for area spells.
        if spell.kind == 2 && spell.target_mode == 4 {
            return std::array::from_fn(|i| {
                i >= 5 && self.actor(i).is_some_and(|a| !a.vitals.removed)
            });
        }
        std::array::from_fn(|slot| {
            (slot < 5) == (hp > 0)
                && self.actor(slot).is_some_and(|actor| {
                    let vitals = &actor.vitals;
                    vitals.enabled
                        && !vitals.removed
                        // 23 blocks the final HP write, after spell variance.
                        && (!vitals.invulnerable || actor.fire_hidden())
                        && vitals.current.hp > 0
                        && (hp < 0 || vitals.current.hp < vitals.maximum.hp)
                })
        })
    }

    /// 0x4f1070 checks movement before the magic barrier. The later packet
    /// keeps its captured slot even if the target has since lost all HP.
    fn shuffle_party(&mut self, at_rest: &[bool; ACTOR_SLOTS]) -> Option<[Option<u8>; 5]> {
        // 0x4f2390 checks every present actor, including fallen actors and
        // those outside the spell mask. A refusal consumes no random numbers.
        if self.party_group_active || (0..5).any(|slot| self.actor(slot).is_some() && !at_rest[slot]) {
            return None;
        }
        let mut positions = [1, 2, 3, 4, 5, 6];
        for _ in 0..32 {
            let a = self.rng.next_u15() as usize % 6;
            let b = self.rng.next_u15() as usize % 6;
            positions.swap(a, b);
        }
        Some(std::array::from_fn(|i| {
            let position = self.actors[i].as_ref().map(|_| positions[i]);
            self.formation_slots[i] = position;
            position
        }))
    }

    fn resolve_condition_spell(
        &mut self,
        source: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
    ) -> Result<SpellReport, SpellError> {
        self.actor(source).ok_or(SpellError::InvalidActor)?;
        let mask = match (spell.target_mode, targets) {
            (1 | 3, SpellTargets::Single(slot)) if slot < ACTOR_SLOTS => {
                std::array::from_fn(|i| i == slot)
            }
            (4, SpellTargets::Group(mask)) => mask,
            _ => return Err(SpellError::InvalidTarget),
        };
        // Enemy orders already passed validate_enemy_spell, including the
        // target captured under 18. Check the party's side here.
        let selected = (0..ACTOR_SLOTS).filter(|&slot| mask[slot]);
        if selected.clone().any(|slot| {
            (source < 5 && (slot < 5) != (spell.target_mode == 1)) || self.actor(slot).is_none()
        }) {
            return Err(SpellError::InvalidTarget);
        }
        let status = SpellStatus::from_magic(spell);
        let mut report = SpellReport::default();
        for target in selected {
            let recipient = self.actors[target].as_mut().unwrap();
            let missed = !at_rest[target] && !spell.allow_moving_target;
            if missed {
                self.feedback.miss(target);
            }
            if !missed && recipient.has_magic_barrier() {
                continue;
            }
            let applied = status.filter(|&status| {
                !missed
                    && (!recipient.vitals.invulnerable || status == SpellStatus::Hidden)
                    && (status.clears().is_none() || recipient.can_cleanse(status))
            });
            let mut poison_changed = false;
            let mut hp_change = 0;
            if let Some(status) = applied {
                // 0x4f3e20 refreshes the timer and overwrites the opposite.
                let condition = match status {
                    SpellStatus::AttackDown => 7,
                    SpellStatus::DefenseDown => 9,
                    SpellStatus::SpeedDown => 13,
                    SpellStatus::LuckDown => 11,
                    SpellStatus::Mirror => 20,
                    SpellStatus::PhysicalBarrier => 21,
                    SpellStatus::MagicBarrier => 22,
                    SpellStatus::Hidden => 23,
                    _ => 0,
                };
                self.feedback
                    .clear_exclusive(target, condition, recipient.vitals.enabled);
                self.feedback
                    .condition(target, condition, recipient.vitals.current.hp);
                let effects = &mut recipient.turn_effects;
                match status {
                    SpellStatus::AttackUp => effects.attributes[0] = 5,
                    SpellStatus::AttackDown => effects.attributes[0] = -5,
                    SpellStatus::DefenseUp => effects.attributes[1] = 5,
                    SpellStatus::DefenseDown => effects.attributes[1] = -5,
                    SpellStatus::LuckUp => effects.attributes[2] = 5,
                    SpellStatus::LuckDown => effects.attributes[2] = -5,
                    SpellStatus::SpeedUp
                    | SpellStatus::SpeedDown
                    | SpellStatus::AllAttributesUp => {
                        // 0x4f4165 and 0x4f41a9 reset both rates, keeping progress.
                        if status == SpellStatus::AllAttributesUp {
                            effects.attributes = [5; 4];
                        } else {
                            effects.attributes[3] = if status == SpellStatus::SpeedUp {
                                5
                            } else {
                                -5
                            };
                        }
                        self.timeline
                            .set_speed(target, recipient.effective_attributes().speed);
                    }
                    SpellStatus::Mirror => {
                        effects.status =
                            Some((TimedStatus::Mirror, if target < 5 { 3 } else { 5 }));
                    }
                    SpellStatus::PhysicalBarrier => {
                        effects.status = Some((TimedStatus::PhysicalBarrier, 4))
                    }
                    SpellStatus::MagicBarrier => {
                        effects.status = Some((TimedStatus::MagicBarrier, 4))
                    }
                    SpellStatus::Cleanse | SpellStatus::ClearMind | SpellStatus::ClearControl => {
                        effects.status = None
                    }
                    SpellStatus::InstantDeath => {
                        // 0x4f3e20 writes HP directly. No damage, wake-up, kill
                        // credit or death task. 0x4f7880 disables the actor later.
                        hp_change = -recipient.vitals.current.hp;
                        recipient.vitals.current.hp = 0;
                        recipient.death_condition = true;
                    }
                    SpellStatus::Silenced => self.apply_control(target, TimedStatus::Silenced),
                    SpellStatus::ItemSealed => self.apply_control(target, TimedStatus::ItemSealed),
                    SpellStatus::Asleep => self.apply_control(target, TimedStatus::Asleep),
                    SpellStatus::Confused => self.apply_control(target, TimedStatus::Confused),
                    SpellStatus::Berserk => self.apply_control(target, TimedStatus::Berserk),
                    SpellStatus::Hidden => {
                        effects.status = Some((TimedStatus::Hidden, 5));
                        recipient.vitals.invulnerable = true;
                    }
                }
            } else if !missed && status.is_none() {
                // 0x4f2660 handles 254 here. A rolled 7711 already carries a
                // fixed condition, while an explicit raw 7711 has none.
                if spell.id == 263 {
                    report.party_formation = self.shuffle_party(&at_rest);
                } else if spell.special_effect == 1 {
                    poison_changed = self.random_poison_on_hit(target);
                } else if let Some(index) = spell.conditions[..5].iter().position(|&n| n == 1) {
                    poison_changed = self.set_poison(target, index, true)?;
                }
            }
            report.targets.push(SpellTargetReport {
                target,
                missed,
                hp_change,
                hp_delta: 0,
                poison_changed,
                status_applied: applied,
                charge_restarted: false,
            });
        }
        let vitals = &mut self.actors[source].as_mut().unwrap().vitals;
        let before = vitals.current.mp;
        vitals.change_mp(-spell.mp_cost);
        report.mp_change = vitals.current.mp - before;
        Ok(report)
    }

    pub(super) fn resolve_party_spell_packet(
        &mut self,
        source: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        automatic: bool,
    ) -> Result<SpellReport, SpellError> {
        self.resolve_party_spell_with_notice(source, spell, targets, at_rest, automatic, true)
    }

    /// The 4101 skill consumes both theft pools even if group 28 is full.
    pub(super) fn resolve_party_spell_with_notice(
        &mut self,
        source: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
        targets: SpellTargets,
        at_rest: [bool; ACTOR_SLOTS],
        automatic: bool,
        theft_notice_available: bool,
    ) -> Result<SpellReport, SpellError> {
        if let Some(report) = self.resolve_party_extra(
            source,
            spell,
            targets,
            at_rest,
            automatic,
            theft_notice_available,
        ) {
            return report;
        }
        if condition_packet(spell) {
            return self.resolve_condition_spell(source, spell, targets, at_rest);
        }
        let hp = party_hp_effect(spell).ok_or(SpellError::UnsupportedKind)?;
        let level = self.actor(source).ok_or(SpellError::InvalidActor)?.level;
        let element = self.position_element(source);
        let eligible = self.party_spell_target_mask(spell);
        let selected = match targets {
            SpellTargets::Single(slot) => std::array::from_fn(|i| i == slot),
            SpellTargets::Group(mask) => mask,
        };
        let mut report = SpellReport::default();
        for (target, chosen) in selected.into_iter().enumerate() {
            if !chosen {
                continue;
            }
            let Some(recipient) = self.actor(target) else {
                continue;
            };
            // 0x4f1070 rechecks movement before barrier 22 for each selected slot.
            // A captured slot can be disabled or replaced by the time the marker fires.
            let magic_miss = spell.kind != 0 && !spell.allow_moving_target && !at_rest[target];
            if !magic_miss && spell.kind != 0 && recipient.has_magic_barrier() {
                continue;
            }
            let friendly = automatic
                && target < 5
                && hp < 0
                && spell.target_mode == 3
                && self.actor(target).is_some_and(|a| {
                    a.vitals.enabled && !a.vitals.removed && a.vitals.current.hp > 0
                });
            let hit = if spell.kind == 2 {
                !magic_miss
            } else {
                (eligible[target] || friendly)
                    && !magic_miss
                    && (spell.target_mode != 3 || spell.allow_moving_target || at_rest[target])
            };
            let (hp_change, hp_delta) = if hit {
                let delta = if spell.kind == 2 && hp < 0 {
                    party_spell_delta(level, hp, spell.elements, element, &mut self.rng)
                } else if spell.kind == 0 && target >= 5 {
                    super::magic::vary_spell_value(hp, &mut self.rng)
                } else if friendly && spell.kind == 0 {
                    // 0x4eef20: single-target skills on a party member are
                    // percentages of maximum HP, with no damage roll.
                    self.actor(target)
                        .unwrap()
                        .vitals
                        .maximum
                        .hp
                        .wrapping_mul(hp)
                        / 100
                } else {
                    hp
                };
                let changes = self.apply_hp_packet(target, delta, source as i32);
                self.roll_corpse_drop(target, spell.id);
                changes
            } else {
                if magic_miss || spell.kind == 0 {
                    self.feedback.miss(target);
                }
                (0, 0)
            };
            report.targets.push(SpellTargetReport {
                target,
                missed: !hit,
                hp_change,
                hp_delta,
                poison_changed: false,
                status_applied: None,
                charge_restarted: super::magic::hp_return_negative(hp_change, hp_delta)
                    && if spell.kind == 0 {
                        self.recoil_charge(target, true)
                    } else {
                        self.interrupt_magic_charge(target, spell)
                    },
            });
        }
        let vitals = &mut self.actors[source].as_mut().unwrap().vitals;
        let before = vitals.current;
        vitals.change_qi(-spell.qi_cost);
        vitals.change_mp(-spell.mp_cost);
        report.qi_change = vitals.current.qi - before.qi;
        report.mp_change = vitals.current.mp - before.mp;
        Ok(report)
    }

    /// 0x4f48c0 processes poison before attribute timers. A lethal tick
    /// clears the effects before this turn can expire a speed modifier.
    pub(super) fn process_turn_effects(
        &mut self,
        slot: usize,
    ) -> Result<Vec<PoisonTick>, SpellError> {
        let poison = self.process_poison_turn(slot)?;
        let actor = self.actors[slot].as_mut().unwrap();
        let hidden = actor.fire_hidden();
        if actor.turn_effects.advance() {
            self.timeline
                .set_speed(slot, actor.effective_attributes().speed);
        }
        if hidden && !actor.fire_hidden() {
            self.feedback.opacity(slot, false, actor.vitals.enabled);
            actor.vitals.invulnerable = false;
        }
        self.apply_party_leech(slot);
        self.apply_equipment_regen(slot);
        Ok(poison)
    }

    /// Tail of 0x4ecb20, after poison and expiry, before HP normalization.
    pub(super) fn special_turn(&mut self, source: usize, processed: i32) -> Option<usize> {
        if source < 5 {
            return None;
        }
        let actor = self.actors[source].as_mut()?;
        let role = actor.role_id?;
        let threshold = match (role, processed) {
            (7372, 3) if !actor.vitals.invulnerable => {
                actor.turn_effects.attributes[0] = 5;
                return None;
            }
            (7378, 3..) => 51,
            (7395, 2) => 205,
            _ => return None,
        };
        // Even a full formation consumes this draw. Only 7378 may overwrite
        // a disabled actor. Zero HP alone does not free an occupied slot.
        if self.rng.next_u15() % 1024 >= threshold {
            return None;
        }
        let slot = (5..ACTOR_SLOTS).find(|&i| {
            self.actor(i)
                .is_none_or(|a| role == 7378 && !a.vitals.enabled)
        })?;
        let summon = self
            .summon_templates
            .iter()
            .find(|a| a.role_id == Some(role))?
            .clone();
        self.timeline.replace_actor(slot, summon.attributes.speed);
        self.actors[slot] = Some(summon);
        self.formation_slots[slot] = Some((slot - 4) as u8);
        self.attack_patterns[slot] = AttackPattern::Single;
        self.pending_deaths[slot] = false;
        self.enemy_ai_skip[slot] = false;
        Some(slot)
    }

    /// Native poison phase 0x4f48c0, once per accepted actor-turn boundary.
    /// The host must honor native idle/UI/round-limit gates; elapsed time and
    /// readiness alone must not synthesize extra poison ticks.
    pub fn process_poison_turn(&mut self, slot: usize) -> Result<Vec<PoisonTick>, SpellError> {
        self.actor(slot).ok_or(SpellError::InvalidActor)?;
        let mut ticks = vec![];
        for index in 0..5 {
            let actor = self.actors[slot].as_mut().unwrap();
            if !actor.poison.active[index] {
                continue;
            }
            if actor.poison.delay[index] > 0 {
                actor.poison.delay[index] -= 1;
                ticks.push(PoisonTick {
                    index,
                    requested_hp_change: 0,
                    hp_change: 0,
                });
                continue;
            }
            let effect_requested = actor.poison.remaining[index] > 0;
            let delta = if effect_requested {
                actor
                    .poison
                    .damage(index, actor.vitals.current.hp, actor.vitals.maximum.hp)
            } else {
                0
            };
            let hp_change = if effect_requested {
                self.apply_hp(slot, delta, -1)
            } else {
                0
            };
            let actor = self.actors[slot].as_mut().unwrap();
            if index == 4 && effect_requested {
                actor.poison.earth_damage = (f64::from(actor.poison.earth_damage) * 1.5) as f32;
            }
            actor.poison.finish_turn(index, actor.vitals.invulnerable);
            ticks.push(PoisonTick {
                index,
                requested_hp_change: delta,
                hp_change,
            });
        }
        Ok(ticks)
    }

    #[cfg(test)]
    pub(super) fn try_enemy_escape(&mut self, slot: usize) -> bool {
        self.roll_enemy_departure(slot);
        self.finish_enemy_departure(slot)
    }

    pub(super) fn roll_enemy_departure(&mut self, slot: usize) {
        let Some(actor) = self.actors[slot].as_mut() else {
            return;
        };
        let chance = actor.turn_escape_chance;
        if slot < 5 || actor.vitals.removed || !(0. < chance && chance <= 100.) {
            return;
        }
        // 0x4ecb20 runs the roll even on a lethal poison tick and even
        // with an incoming hit. The roll alone never vacates the slot.
        let threshold = native_integer((f64::from(chance) * f64::from(10.24f32)) as f32);
        if ((self.rng.next_u15() % 1024) as i32) < threshold {
            actor.escaping = true;
        }
    }

    pub(super) fn finish_enemy_departure(&mut self, slot: usize) -> bool {
        let Some(actor) = self.actors[slot].as_mut() else {
            return false;
        };
        if !actor.escaping
            || actor.vitals.removed
            || !actor.vitals.enabled
            || actor.vitals.current.hp <= 0
        {
            return false;
        }
        actor.vitals.removed = true;
        self.timeline.reset_progress(slot);
        self.timeline.hold_actor(slot, true);
        true
    }

    fn player_escape_chance(&self, source: usize) -> Option<i32> {
        let player = self.actors[..5].get(source)?.as_ref()?;
        let enemies = &self.actors[5..];
        // 0x500d50 asks 0x4ee910 for one enabled enemy still on the field.
        // The enabled flag can outlive zero HP until the end of the scan.
        if !enemies.iter().flatten().any(|e| e.vitals.enabled && !e.vitals.removed) {
            return None;
        }

        // 0x4f98b0 case 3 includes every occupied enemy slot, even after
        // defeat or departure. Preserve the x86 signed division and wrapping.
        let mut levels = 0i32;
        let mut count = 0;
        let mut min_luck = 0x00ff_ffff;
        for enemy in enemies.iter().flatten() {
            levels = levels.wrapping_add(enemy.level);
            count += 1;
            min_luck = min_luck.min(enemy.effective_attributes().luck);
        }
        let level_delta = player.level.wrapping_sub(levels / count);
        let luck_delta = player.effective_attributes().luck.wrapping_sub(min_luck);
        Some(level_delta.wrapping_mul(luck_delta).wrapping_add(3).wrapping_mul(10))
    }

    pub(super) fn roll_player_escape(&mut self, source: usize) -> Option<bool> {
        let chance = self.player_escape_chance(source)?;
        #[cfg(vita)]
        let before = self.rng.draws();
        let escaped = self.roll_percent(chance);
        #[cfg(vita)]
        log::info!(
            "PAL3 player escape roll: slot {source}, raw {chance}, draws {}, success {escaped}",
            self.rng.draws().wrapping_sub(before)
        );
        Some(escaped)
    }

    pub(super) fn validate_effect_pair(
        &self,
        source: usize,
        target: usize,
        automatic: bool,
    ) -> Result<(), AttackError> {
        let attacker = self.actor(source).ok_or(AttackError::InvalidActor)?;
        let defender = self.actor(target).ok_or(AttackError::InvalidTarget)?;
        if source == target || ((source < 5) == (target < 5) && !automatic) {
            return Err(AttackError::InvalidTarget);
        }
        if attacker.unsupported_equipment || defender.unsupported_equipment {
            return Err(AttackError::UnsupportedEquipment);
        }
        if attacker.unsupported_weapon_on_hit {
            return Err(AttackError::UnsupportedOnHitEffect);
        }
        if source >= 5 && !attacker.supports_enemy_normal_attack() {
            return Err(AttackError::UnsupportedOnHitEffect);
        }
        Ok(())
    }

    fn roll_percent(&mut self, chance: i32) -> bool {
        chance > 0
            && ((self.rng.next_u15() % 1024) as i32)
                < native_integer((f64::from(chance) * f64::from(10.24f32)) as f32)
    }

    fn apply_hp(&mut self, slot: usize, delta: i32, source: i32) -> i32 {
        self.apply_hp_packet(slot, delta, source).0
    }

    /// 0x4f1070 checks preparation *after* the HP change. Lethal cleanup
    /// already reset the meter. A completed charge is immune to this setback.
    fn interrupt_magic_charge(
        &mut self,
        target: usize,
        spell: &fileformats::pal3::gdb::MagicDefinition,
    ) -> bool {
        if !self
            .timeline
            .meter(target)
            .is_some_and(|m| m.preparing && m.action < READY_THRESHOLD)
        {
            return false;
        }
        let ready = READY_THRESHOLD - i32::from(spell.interrupt_eighths) * READY_THRESHOLD / 8;
        self.timeline.set_progress(target, ready, 0, false)
    }

    fn recoil_charge(&mut self, target: usize, spell_hit: bool) -> bool {
        if !self
            .timeline
            .meter(target)
            .is_some_and(|meter| meter.preparing && meter.action < READY_THRESHOLD)
        {
            return false;
        }
        if spell_hit {
            // 0x104 skills and attack items restart the preparation leg.
            self.timeline.set_progress(target, 0, 0, true)
        } else {
            // Native 0x4db8b0 cancels the selection and restores half readiness.
            self.timeline.cancel_action(target)
        }
    }

    pub(super) fn apply_hp_packet(&mut self, slot: usize, delta: i32, source: i32) -> (i32, i32) {
        self.apply_hp_packet_with_reaction(slot, delta, source, true)
    }

    fn apply_hp_packet_with_reaction(
        &mut self,
        slot: usize,
        delta: i32,
        source: i32,
        react: bool,
    ) -> (i32, i32) {
        let actor = self.actors[slot].as_mut().unwrap();
        let before = actor.vitals.current.hp;
        let cash = self.money;
        let headroom = actor.vitals.maximum.hp.wrapping_sub(before);
        let mutation = actor
            .vitals
            .mutate_hp(delta, &mut self.money, self.must_fail && slot == 10);
        let after = actor.vitals.current.hp;
        self.feedback.money(slot, self.money.wrapping_sub(cash));
        if !mutation.applied {
            // Disabled, removed, hidden and fully shielded targets return
            // zero even if an inconsistent disabled record just lost HP.
            return (0, 0);
        }
        // 0x4f2c70 clears both bars for a negative packet while a 0x515200
        // order exists. This precedes ordinary spell and physical recoil.
        if mutation.display_delta < 0 && self.escape_preparation.get(slot) == Some(&true) {
            self.timeline.reset_progress(slot);
        }
        // 0x4f2c70 wakes a sleeping target before 0x4f1cc0 can put it back to sleep.
        if delta < 0 && actor.status() == Some(TimedStatus::Asleep) {
            actor.turn_effects.status = None;
        }
        if after == 0 {
            // 0x4f2c70 runs this after the must-fail refill and before death
            // credit. Report only the first form's remaining HP to the hit.
            if slot >= 5 && actor.role_id == Some(738) {
                if let Some(next) = self.zhonglou_second_form.as_deref() {
                    let (replacement, pattern) = next.clone();
                    self.timeline
                        .replace_actor(slot, replacement.effective_attributes().speed);
                    self.zhonglou_changed |= 1 << slot;
                    self.attack_patterns[slot] = pattern;
                    self.enemy_ai_skip[slot] = false;
                    *actor = replacement;
                    return (-before, -before);
                }
            }
            self.pending_deaths[slot] = true;
            actor.death_credit = Some(DeathCredit {
                source,
                time: self.timeline.time(),
            });
            actor.poison.clear_on_death();
            actor.poison_immune = false;
            actor.low_hp_latched = false;
            actor.death_condition = false;
            actor.turn_effects = TurnEffects::default();
            actor.double_damage = false;
            actor.reflect = false;
            actor.cannot_evade = false;
            self.timeline.reset_progress(slot);
            // 0x5136d0 runs inside 0x4f2c70, before enabled is cleared.
            self.clear_protect_on_death(slot);
        }
        self.feedback
            .hp(slot, mutation.display_delta, headroom, react);
        (after.wrapping_sub(before), mutation.display_delta)
    }
}

/// 0x4ef7e0 signed contribution, before the caller decides whether to
/// discard non-negative hits (ordinary attack) or sum them (combined action).
fn physical_contribution(
    attacker: &PhysicalActor,
    defender: &PhysicalActor,
    party: bool,
    rng: &mut CombatRng,
) -> i32 {
    let mut delta = physical_base_delta(
        attacker.level,
        attacker.effective_attributes().attack,
        defender.effective_attributes().defense,
        Some(rng),
    );
    if attacker.reduced_pattern {
        let offset = (rng.next_u15() % 5) as i32;
        let percent = if rng.next_u15() % 1024 >= 512 {
            100 + offset
        } else {
            100 - offset
        };
        delta = delta.wrapping_mul(percent - 45) / 100;
    }
    let adjustment = elemental_adjustment(&attacker.element_table, &defender.element_table);
    delta = native_integer(
        (f64::from(delta) * (1.0 - f64::from(0.05f32) * f64::from(adjustment))) as f32,
    );
    if party && attacker.hit_divisor > 1 {
        delta /= attacker.hit_divisor;
    }
    if attacker.double_damage || attacker.status() == Some(TimedStatus::Berserk) {
        delta = delta.wrapping_mul(2);
    }
    if delta >= 0 {
        delta = (rng.next_u15() % 5 + 1) as i32;
    }
    delta
}

fn elemental_adjustment(source: &[u32; 5], target: &[u32; 5]) -> i32 {
    if !target.iter().any(|&value| value != 0) {
        return 0;
    }
    let Some(element) = source.iter().position(|&value| value & 0xffff0000 != 0) else {
        return 0;
    };
    let counter = [5, 1, 4, 2, 3][element] - 1;
    let weaker = [2, 4, 5, 3, 1][element] - 1;
    i32::from(target[counter] != 0) - i32::from(target[weaker] != 0)
}

#[cfg(test)]
#[path = "technique_tests.rs"]
pub(super) mod technique_tests;

#[cfg(test)]
#[path = "slot_tests.rs"]
mod slot_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formation_hits_and_moving_targets_are_resolved_at_the_marker() {
        let mut battle = BattleState::new(
            std::array::from_fn(|slot| matches!(slot, 0 | 5 | 6 | 7).then(actor)),
            Opening::Normal, 6, 0,
        );
        let mut positions = [None; ACTOR_SLOTS];
        positions[0] = Some(1);
        positions[5] = Some(1);
        positions[6] = Some(4);
        positions[7] = Some(3);
        let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
        patterns[0] = AttackPattern::Column;
        battle.set_formation(positions, patterns);
        let mut at_rest = [true; ACTOR_SLOTS];
        at_rest[0] = false;
        at_rest[5] = false;
        let attacks = battle.resolve_physical_batch(0, 5, false, 1, at_rest, || true).unwrap();
        assert_eq!(attacks.iter().map(|hit| hit.target).collect::<Vec<_>>(), [5, 6]);
        assert!(attacks[0].evaded);
        assert!(!attacks[1].evaded);
        let retaliation = battle.resolve_physical_batch(5, 0, false, 1, at_rest, || true).unwrap();
        assert!(retaliation[0].evaded);
    }

    #[test]
    fn damage_feedback_uses_effect_after_guard_before_overkill() {
        let mut battle = BattleState::new(
            std::array::from_fn(|slot| matches!(slot, 0 | 5).then(actor)),
            Opening::Normal, 6, 0,
        );
        let defender = battle.actors[5].as_mut().unwrap();
        defender.vitals.current.hp = 25;
        defender.vitals.defending = true;
        let (actual, displayed) = battle.apply_hp_packet(5, -100, 0);
        assert_eq!((actual, displayed), (-25, -50));
    }

    fn actor() -> PhysicalActor {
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
    }

    #[test]
    fn player_escape_uses_the_native_threshold_and_advances_only_on_positive_chances() {
        // Slot 4 against a level 10, luck 6 enemy. With equal levels the
        // threshold is 307/1024 regardless of the speed difference.
        for (level, luck, seed, raw, escaped) in [
            (10, 6, 82, 30, true),     // bucket 306
            (10, 6, 396, 30, false),   // bucket 307
            (10, 6, 738, 30, false),   // bucket 400
            (9, 9, 1, 0, false),
            (8, 9, 1, -30, false),
            (13, 10, 1556, 150, true), // bucket 1023 still consumes a draw
        ] {
            let mut actors = std::array::from_fn(|_| None);
            let mut hero = actor();
            hero.level = level;
            hero.attributes.luck = luck;
            hero.attributes.speed = 100;
            actors[4] = Some(hero);
            let mut enemy = actor();
            enemy.level = 10;
            enemy.attributes.luck = 6;
            actors[10] = Some(enemy);
            let mut battle = BattleState::new(actors, Opening::PartyReady, seed, 0);
            assert_eq!(battle.player_escape_chance(4), Some(raw));
            assert_eq!(battle.roll_player_escape(4), Some(escaped), "seed {seed}");
            let mut expected = CombatRng::new(seed);
            if raw > 0 {
                expected.next_u15();
            }
            assert_eq!(*battle.rng(), expected);
        }
    }

    #[test]
    fn player_escape_needs_one_active_enemy_but_counts_all_occupied_slots() {
        let mut battle = BattleState::new(
            std::array::from_fn(|slot| matches!(slot, 0 | 5 | 10).then(actor)),
            Opening::PartyReady, 738, 0,
        );
        let hero = battle.actors[0].as_mut().unwrap();
        hero.level = 13;
        hero.attributes.luck = 6;
        hero.turn_effects.attributes[2] = 5; // 6 + round_even(1.5) = 8
        let first = battle.actors[5].as_mut().unwrap();
        first.level = 10;
        first.attributes.luck = 9;
        first.vitals.current.hp = 0;
        first.vitals.enabled = false;
        let last = battle.actors[10].as_mut().unwrap();
        last.level = 11;
        last.attributes.luck = 6;
        last.turn_effects.attributes[2] = -5; // 6 - 2 = 4
        last.vitals.removed = true;
        assert_eq!(battle.roll_player_escape(0), None);
        assert_eq!(battle.rng().draws(), 0);

        // Zero HP can briefly coexist with the enabled flag. The departed
        // enemy still sets minimum luck and the integer average is 10.
        battle.actors[5].as_mut().unwrap().vitals.enabled = true;
        assert_eq!(battle.player_escape_chance(0), Some(150));
        let last = battle.actors[10].as_mut().unwrap();
        last.vitals.removed = false;
        last.vitals.enabled = false;
        assert_eq!(battle.player_escape_chance(0), Some(150));
        battle.actors[10] = None;
        assert_eq!(battle.player_escape_chance(0), Some(0));
        assert_eq!(battle.roll_player_escape(5), None);
        assert_eq!(battle.rng().draws(), 0);
    }

    #[test]
    fn native_support_rolls_keep_the_scanned_slot_and_exclude_debuffs_from_damage() {
        let data = status_spells();
        let pick = |source: usize, spells, mp, ally: Option<i32>, seed, silenced| {
            let mut b = status_battle();
            if source == 10 {
                b.actors[10] = b.actors[9].take();
            }
            if let Some(hp) = ally {
                b.actors[8].as_mut().unwrap().vitals.current.hp = hp;
            } else {
                b.actors[8] = None;
            }
            let caster = b.actors[source].as_mut().unwrap();
            caster.vitals.current.mp = mp;
            if silenced {
                caster.turn_effects.status = Some((TimedStatus::Silenced, 32767));
            }
            let mut rest = [true; ACTOR_SLOTS];
            rest[8] = false;
            b.rng = CombatRng::new(seed);
            let action = b.choose_enemy_offensive_action(
                source, &EnemyAiProfile { role_id: 7306, spells, uses_items: false }, rest, &data,
            ).unwrap();
            (action, b.rng.draws(), b.rng.state())
        };
        let spell = |spell_id, slot| Some(EnemyAction::Spell { spell_id, target: Some(slot) });
        let me = 3_275_964_999;
        for (id, mp) in [(235, 3), (229, 16), (221, 12), (223, 12), (213, 3)] {
            let spells = [id, 0, 0, 0];
            assert_eq!(pick(9, spells, mp, None, me, false), (spell(id, 9), 13, 555588378));
            assert_eq!(pick(10, spells, mp, None, me, false), (None, 11, 3831009184));
            assert_eq!(pick(9, spells, mp - 1, None, me, false), (None, 12, 2284023779));
            assert_eq!(pick(9, spells, mp, None, me, true), (None, 13, 555588378));
        }
        let ally = 3_337_565_728;
        let mixed = [230, 229, 0, 0];
        assert_eq!(pick(9, mixed, 26, Some(6000), ally, false), (spell(229, 8), 12, 3385479724));
        assert_eq!(pick(9, mixed, 26, Some(4000), ally, false), (spell(230, 8), 9, 616072203));
        assert_eq!(pick(9, [235, 229, 214, 235], 16, Some(10000), 930722048, false),
            (spell(229, 8), 12, 3455033100));
        let pupa = [206, 229, 0, 0];
        assert_eq!(pick(9, pupa, 19, None, me, false), (spell(229, 9), 13, 555588378));
        assert_eq!(pick(9, pupa, 19, None, 2227139564, false), (spell(206, 9), 13, 3859068187));
        assert_eq!(pick(9, [213, 244, 0, 0], 65, None, 2227139564, false),
            (spell(213, 9), 13, 3859068187));
        assert_eq!(pick(9, [255, 0, 0, 0], 15, None, 774553834, false),
            (spell(255, 0), 2, 2086626996));
        assert_eq!(pick(9, [255, 0, 0, 0], 14, None, 774553834, false),
            (Some(EnemyAction::Physical { target: 0 }), 2, 2086626996));
        for (id, cost, result, draws, state) in [
            (254, 15, 254, 2, 2086626996), (7711, 20, 207, 3, 376191655),
        ] {
            assert_eq!(pick(9, [id, 0, 0, 0], cost, None, 774553834, false),
                (spell(result, 0), draws, state));
            assert_eq!(pick(9, [id, 0, 0, 0], cost - 1, None, 774553834, false),
                (Some(EnemyAction::Physical { target: 0 }), 2, 2086626996));
        }
        // 710 owns both. An equal score keeps the earlier slot.
        assert_eq!(pick(9, [255, 254, 0, 0], 240, None, 774553834, false),
            (spell(255, 0), 2, 2086626996));
        for spells in [[205, 214, 0, 0], [238, 214, 0, 0], [214, 222, 0, 0],
            [205, 0, 0, 0], [256, 260, 0, 0], [250, 257, 0, 0]] {
            assert_eq!(pick(9, spells, 21, None, me, false), (None, 12, 2284023779));
            assert_eq!(pick(9, spells, 21, None, 774553834, false),
                (Some(EnemyAction::Physical { target: 0 }), 2, 2086626996));
        }
        for (id, mp) in [(221, 12), (223, 12)] {
            let spells = [id, 222, 0, 0];
            assert_eq!(pick(9, spells, mp, Some(10000), ally, false), (spell(id, 8), 12, 3385479724));
            assert_eq!(pick(9, spells, mp - 1, None, me, false), (None, 12, 2284023779));
        }
        assert_eq!(pick(9, [244, 223, 0, 0], 20, None, 2227139564, false),
            (spell(244, 9), 13, 3859068187));
        assert_eq!(pick(9, [223, 218, 0, 0], 15, None, me, false),
            (spell(218, 9), 13, 555588378));
        assert_eq!(pick(9, [211, 214, 0, 0], 21, None, 774553834, false),
            (spell(211, 0), 2, 2086626996));
    }

    fn status_spells() -> crate::openpal3::loaders::stats::StatsData {
        use fileformats::pal3::gdb::MagicDefinition;
        crate::openpal3::loaders::stats::test_data_with_magic(&[
            (235, 1, 1, 3, 8, 0), (229, 1, 1, 16, 20, 0), (214, 1, 3, 3, 7, 0),
            (206, 1, 1, 3, 12, 0),
            (205, 1, 3, 3, 11, 0), (222, 1, 3, 3, 13, 0), (238, 1, 3, 3, 9, 0),
            (221, 1, 1, 12, 22, 0), (223, 1, 1, 12, 21, 0), (218, 1, 1, 3, 6, 0),
            (244, 1, 1, 20, 0, 0), (236, 3, 2, 20, 0, 150),
            (230, 3, 1, 10, 0, 100), (211, 2, 3, 18, 0, -175), (202, 3, 1, 6, 0, 40),
            (213, 1, 1, 3, 23, 0), (255, 2, 3, 15, 17, 0),
            (256, 1, 4, 20, 18, 0), (260, 1, 4, 20, 19, 0), (209, 3, 1, 10, 0, 0),
            (250, 1, 3, 10, 15, 0), (257, 1, 4, 20, 16, 0),
            (226, 3, 1, 8, 0, 0), (239, 1, 1, 4, 10, 0), (242, 3, 1, 16, 0, 0),
            (258, 1, 3, 20, 0, 0), (259, 1, 3, 20, 25, 0), (263, 1, 4, 20, 0, 0),
            (254, 2, 3, 15, 0, 0), (7711, 2, 3, 20, 0, 0),
            (207, 2, 3, 20, 1, 0), (224, 2, 3, 20, 2, 0), (232, 2, 3, 20, 3, 0),
            (215, 2, 3, 20, 4, 0), (240, 2, 3, 20, 5, 0),
        ].map(|(id, kind, target_mode, mp_cost, condition, base_effect)| {
            let mut spell = MagicDefinition {
                special_effect: match id { 254 => 1, 258 => 18, 263 => 25, 7711 => 31, _ => 0 },
                id, kind, target_mode, mp_cost, base_effect, prerequisite: -1, ..Default::default()
            };
            spell.resource_amounts[0] = base_effect;
            if id == 209 {
                spell.conditions[13..16].fill(2);
            } else if id == 226 {
                spell.conditions[16..19].fill(2);
            } else if id == 242 {
                spell.conditions[13..19].fill(2);
            } else if id == 244 {
                for index in [5, 7, 9, 11] {
                    spell.conditions[index] = 1;
                }
            } else if condition > 0 {
                spell.conditions[condition - 1] = 1;
            }
            spell
        }))
    }

    fn status_battle() -> BattleState {
        let actors = std::array::from_fn(|slot| matches!(slot, 0 | 1 | 8 | 9).then(actor));
        BattleState::new(actors, Opening::EnemiesReady, 0, 0)
    }

    #[test]
    fn lethal_fire_poison_keeps_the_slot_visible_until_normalization() {
        use super::super::commands::{AttackMarkers, BattleCommands, CommandEvent};
        let data = status_spells();
        let mut b = status_battle();
        b.actors[0].as_mut().unwrap().vitals.current.hp = 1;
        assert_eq!(b.set_poison(0, 3, true), Ok(true));
        b.refresh_enemy_priorities();
        b.process_turn_effects(0).unwrap();
        assert!(b.pending_death(0));
        assert_eq!(b.timeline.meter(0).unwrap().ready, 0);
        b.rng = CombatRng::new(774_553_834);
        let profile = EnemyAiProfile { role_id: 707, spells: [258, 255, 0, 0], uses_items: false };
        let mut commands = BattleCommands::new(b);
        assert!(commands.queue_attack(1, 0).is_err());
        let id = commands.queue_enemy_offensive_with_markers(
            9, &profile, [true; ACTOR_SLOTS], &data, Some(AttackMarkers::NATIVE),
        ).unwrap().unwrap();
        let rng = commands.battle().rng();
        assert_eq!((rng.draws(), rng.state()), (2, 2_086_626_996));
        assert!(commands.normalize_resources()[0]);
        assert!(!commands.battle().pending_death(0));
        assert_eq!(commands.advance_to(0.).unwrap(), [CommandEvent::Started { id, source: 9, target: 0 }]);
        let hits = commands.hit_frame(id, AttackMarkers::NATIVE.primary).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].outcome, hits[0].hp_change), (AttackOutcome::Blocked, 0));
        assert_eq!(commands.battle().actor(1).unwrap().vitals.current.hp, 10000);
        assert!(!commands.normalize_resources()[0]);
    }

    #[test]
    fn lethal_poison_preserves_the_cached_support_roll_and_cure_target() {
        use super::super::commands::{AttackMarkers, BattleCommands};
        use crate::openpal3::loaders::stats::test_data_with_combat;
        use fileformats::pal3::gdb::RoleDefinition;
        let spells = status_spells();
        for (role, spell) in [(7390, 0), (7380, 209), (7349, 226), (7401, 242), (7325, 202)] {
            let role = RoleDefinition { id: role, spells: [spell, 0, 0, 0], ..Default::default() };
            let profile = EnemyAiProfile { role_id: role.id, spells: role.spells, uses_items: false };
            let data = test_data_with_combat(&[role], &spells.magics().cloned().collect::<Vec<_>>());
            let mut b = status_battle();
            b.actors[8].as_mut().unwrap().vitals.current.hp = 1;
            assert_eq!(b.set_poison(8, 3, true), Ok(true));
            b.refresh_enemy_priorities();
            b.process_turn_effects(8).unwrap();
            assert!(!b.actor(8).unwrap().has_negative_status());
            let mut commands = BattleCommands::new(b);
            let action = commands.queue_enemy_offensive_with_markers(
                9, &profile, [true; ACTOR_SLOTS], &data, Some(AttackMarkers::NATIVE),
            ).unwrap();
            let rng = commands.battle().rng();
            if spell == 0 {
                assert_eq!(action, None);
                assert_eq!((rng.draws(), rng.state()), (12, 3_989_110_284));
            } else {
                let id = action.unwrap();
                assert_eq!(commands.spell_action(id), Ok((9, spell)));
                assert_eq!(commands.spell_targets(id), Some(SpellTargets::Single(8)));
                assert_eq!((rng.draws(), rng.state()), (9, 2_832_368_235));
            }
            assert!(commands.normalize_resources()[8]);
            commands.refresh_enemy_priorities();
            let b = commands.battle_mut_for_test();
            if spell != 0 {
                let result = b.resolve_enemy_spell_packet(
                    9, &profile, spell, SpellTargets::Single(8), [true; ACTOR_SLOTS], &data, false,
                ).unwrap();
                assert_eq!(result.mp_change, -data.magic(spell).unwrap().mp_cost);
                assert_eq!(b.actor(8).unwrap().vitals.current.hp, 0);
                assert!(!b.actor(8).unwrap().vitals.enabled);
                if spell == 202 {
                    assert!(result.targets[0].missed);
                }
                let expected = if spell == 202 { (11, 2_531_105_853) } else { (9, 2_832_368_235) };
                assert_eq!((b.rng.draws(), b.rng.state()), expected);
            }
            b.rng = CombatRng::new(0);
            assert_eq!(b.choose_enemy_offensive_action(9, &profile, [true; ACTOR_SLOTS], &data), Ok(None));
            assert_eq!((b.rng.draws(), b.rng.state()), (10, 2_006_221_698));
        }
    }

    #[test]
    fn failed_area_attempt_rolls_again_for_boss_models_only() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 707, spells: [258, 255, 0, 0], uses_items: false };
        let pick = |boss_model| {
            let mut battle = status_battle();
            battle.actors[8] = None;
            for (slot, hp) in [(0, 300), (1, 240)] {
                let actor = battle.actors[slot].as_mut().unwrap();
                actor.vitals.maximum.hp = hp;
                actor.vitals.current.hp = 50;
            }
            let caster = battle.actors[9].as_mut().unwrap();
            caster.boss_model = boss_model;
            caster.poison_immune = true;
            battle.rng = CombatRng::new(1_013_904_226);
            let action = battle.choose_enemy_offensive_action(9, &profile, [true; ACTOR_SLOTS], &data).unwrap();
            (action, battle.rng.draws(), battle.rng.state())
        };
        assert_eq!(pick(true), (Some(EnemyAction::Spell {
            spell_id: 255, target: Some(1),
        }), 5, 340_717_169));
        assert_eq!(pick(false), (Some(EnemyAction::Physical { target: 1 }), 4, 3_712_795_334));
    }

    #[test]
    fn idle_enemy_can_attack_away_from_home_but_target_must_be_at_rest() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7346, spells: [258, 256, 0, 0], uses_items: false };
        for (at_home, expected, draws, state) in [
            (true, Some(EnemyAction::Physical { target: 0 }), 2, 2_086_626_996),
            (false, None, 9, 1_334_469_357),
        ] {
            let mut battle = status_battle();
            battle.actors[1] = None;
            battle.actors[7] = Some(actor());
            battle.actors[10] = Some(actor());
            let mut rest = [true; ACTOR_SLOTS];
            rest[9] = false;
            rest[0] = at_home;
            battle.rng = CombatRng::new(774_553_834);
            assert_eq!(battle.choose_enemy_offensive_action(9, &profile, rest, &data), Ok(expected));
            assert_eq!((battle.rng.draws(), battle.rng.state()), (draws, state));
        }
    }

    #[test]
    fn poison_selector_locks_the_order_before_preparation_and_only_silence_cancels_it() {
        use super::super::commands::{BattleCommands, CommandError, CommandEvent, SpellCancelReason};
        use crate::openpal3::loaders::stats::test_data_with_combat;
        use fileformats::pal3::gdb::RoleDefinition;
        let spells = status_spells();
        let role = RoleDefinition { id: 7369, spells: [7711, 235, 0, 0], ..Default::default() };
        let profile = EnemyAiProfile { role_id: role.id, spells: role.spells, uses_items: false };
        let data = test_data_with_combat(&[role], &spells.magics().cloned().collect::<Vec<_>>());
        let rest = [true; ACTOR_SLOTS];
        for seal in [250, 257] {
            let mut b = status_battle();
            b.rng = CombatRng::new(774553834);
            b.timeline.set_progress(9, READY_THRESHOLD, 0, false);
            let mut commands = BattleCommands::new(b);
            assert_eq!(commands.queue_enemy_spell(9, &profile, 207, SpellTargets::Single(0), &data),
                Err(CommandError::Spell(SpellError::NotOwned)));
            let id = commands.queue_enemy_offensive_with_rest(9, &profile, rest, &data).unwrap().unwrap();
            assert_eq!(commands.spell_action(id), Ok((9, 207)));
            assert_eq!(commands.advance_to(0.).unwrap(), [CommandEvent::SpellPreparing {
                id, source: 9, spell_id: 207,
            }]);
            let b = commands.battle_mut_for_test();
            b.timeline.set_progress(9, 0, 6464, true);
            let mask = if seal == 250 { SpellTargets::Single(9) }
                else { SpellTargets::Group(std::array::from_fn(|i| matches!(i, 8 | 9))) };
            let report = b.resolve_party_spell_packet(0, data.magic(seal).unwrap(), mask, rest, false).unwrap();
            assert_eq!(report.mp_change, if seal == 250 { -10 } else { -20 });
            assert_eq!(report.targets.len(), if seal == 250 { 1 } else { 2 });
            assert!(report.targets.iter().all(|hit| hit.hp_change == 0 && !hit.charge_restarted));
            let meter = b.timeline.meter(9).unwrap();
            assert_eq!((meter.preparing, meter.action), (true, 6464));
            let events = commands.advance_to(0.).unwrap();
            if seal == 250 {
                assert_eq!(events, [CommandEvent::SpellCancelled { id, reason: SpellCancelReason::Silenced }]);
                assert!(!commands.battle().timeline.meter(9).unwrap().preparing);
            } else {
                assert!(events.is_empty());
                assert!(commands.battle().actor(9).unwrap().item_sealed());
                commands.battle_mut_for_test().timeline.set_progress(9, 0, READY_THRESHOLD, true);
                assert_eq!(commands.advance_to(0.).unwrap(), [CommandEvent::SpellReady {
                    id, source: 9, spell_id: 207,
                }]);
            }
            let b = commands.battle();
            assert_eq!(b.actor(9).unwrap().vitals.current.mp, 100);
            assert_eq!((b.rng.draws(), b.rng.state()), (3, 376191655));
        }
    }

    #[test]
    fn controlled_enemy_orders_capture_the_ally_without_allowing_manual_friendly_fire() {
        use super::super::{
            casting::{SpellAnimationSignals, SpellTiming},
            commands::{BattleCommands, CommandError, CommandEvent},
        };
        use crate::openpal3::loaders::stats::test_data_with_combat;
        use fileformats::pal3::gdb::RoleDefinition;
        let spells = status_spells();
        let data = test_data_with_combat(&[
            RoleDefinition { id: 7369, spells: [7711, 235, 0, 0], ..Default::default() },
            RoleDefinition { id: 7360, spells: [254, 0, 0, 0], ..Default::default() },
        ], &spells.magics().cloned().collect::<Vec<_>>());
        let rest = [true; ACTOR_SLOTS];
        let setup = |control, seed| {
            let mut b = status_battle();
            b.rng = CombatRng::new(seed);
            b.apply_control(9, control);
            b.timeline.set_progress(9, READY_THRESHOLD, 0, false);
            BattleCommands::new(b)
        };
        for (role, spell_id, draws, state, poison) in [
            (7369, 215, 3, 2328461434, 3), (7360, 254, 2, 1195243715, 1),
        ] {
            let mut commands = setup(TimedStatus::Confused, 65);
            let profile = EnemyAiProfile::from_role(data.combat_role(role).unwrap());
            assert_eq!(commands.queue_enemy_spell(9, &profile, profile.spells[0], SpellTargets::Single(8), &data),
                Err(CommandError::Spell(SpellError::InvalidTarget)));
            let id = commands.queue_enemy_offensive_with_rest(9, &profile, rest, &data).unwrap().unwrap();
            assert_eq!(commands.spell_action(id), Ok((9, spell_id)));
            assert_eq!(commands.spell_targets(id), Some(SpellTargets::Single(8)));
            let rng = commands.battle().rng();
            assert_eq!((rng.draws(), rng.state()), (draws, state));
            commands.advance_to(0.).unwrap();
            let b = commands.battle_mut_for_test();
            b.actors[9].as_mut().unwrap().turn_effects.status = None;
            b.timeline.set_progress(9, 0, READY_THRESHOLD, true);
            commands.advance_to(0.).unwrap();
            commands.start_spell_presentation(id, SpellTiming {
                first_visual: 0., second_visual: 0., effect: 2.,
            }).unwrap();
            let signals = SpellAnimationSignals { group_valid: true, actor_idle: true, aborted: false };
            assert!(commands.advance_spell_presentation(id, 0., signals, rest, &data).unwrap().effect.is_none());
            let effect = commands.advance_spell_presentation(id, 2., signals, rest, &data).unwrap().effect.unwrap();
            assert_eq!((effect.targets[0].target, effect.targets[0].hp_change), (8, 0));
            assert!(commands.battle().actor(8).unwrap().poison.active[poison]);
            assert_eq!(commands.battle().rng().draws(), 3);
        }
        let profile = EnemyAiProfile::from_role(data.combat_role(7369).unwrap());
        for (control, seed, hp, draws) in [
            (TimedStatus::Confused, 0, 10000, 3), (TimedStatus::Berserk, 2, 10000, 12),
            (TimedStatus::Berserk, 3, 1500, 11),
        ] {
            let mut commands = setup(control, seed);
            commands.battle_mut_for_test().actors[9].as_mut().unwrap().vitals.current.hp = hp;
            assert_eq!(commands.queue_attack(9, 8), Err(CommandError::Attack(AttackError::InvalidTarget)));
            let id = commands.queue_enemy_offensive_with_rest(9, &profile, rest, &data).unwrap().unwrap();
            assert_eq!(commands.battle().rng().draws(), draws);
            assert_eq!(commands.advance_to(0.).unwrap(), [CommandEvent::Started { id, source: 9, target: 8 }]);
            assert!(commands.hit(id).unwrap().hp_change < 0);
        }
    }

    #[test]
    fn poison_contact_preserves_prior_timers_and_draws_before_fire_hide_rejects_the_write() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7360, spells: [254, 0, 0, 0], uses_items: false };
        for (old, moving, immune, poisoned, draws, applied) in [
            (None, false, false, false, 1, true),
            (None, true, false, false, 0, false),
            (None, false, true, false, 0, false),
            (None, false, false, true, 0, false),
            (Some(TimedStatus::MagicBarrier), true, false, false, 0, false),
            (Some(TimedStatus::MagicBarrier), false, false, false, 0, false),
            (Some(TimedStatus::Hidden), false, false, false, 1, false),
        ] {
            let mut b = status_battle();
            b.rng = CombatRng::new(1);
            if poisoned {
                b.set_poison(0, 1, true).unwrap();
                b.process_poison_turn(0).unwrap();
            }
            let target = b.actors[0].as_mut().unwrap();
            target.poison_immune = immune;
            target.turn_effects.status = old.map(|flag| (flag, 4));
            target.vitals.invulnerable = target.fire_hidden();
            let before = target.poison.clone();
            let report = b.resolve_enemy_spell(9, &profile, 254, SpellTargets::Single(0),
                std::array::from_fn(|i| i != 0 || !moving), &data).unwrap();
            assert_eq!((report.mp_change, report.qi_change, b.rng.draws()), (-15, 0, draws));
            assert_eq!(report.targets.is_empty(), !moving && old == Some(TimedStatus::MagicBarrier));
            if let Some(hit) = report.targets.first() {
                assert_eq!((hit.missed, hit.poison_changed, hit.hp_change), (moving, applied, 0));
            }
            assert_eq!(b.actor(0).unwrap().vitals.current.hp, 10000);
            if applied {
                assert_eq!(b.rng.state(), 2745024);
                for change in [0, 0, 0, -5000] {
                    assert_eq!(b.process_poison_turn(0).unwrap()[0].hp_change, change);
                }
            } else {
                assert_eq!(b.actor(0).unwrap().poison, before);
            }
        }
    }

    #[test]
    fn explicit_ghost_orders_use_the_recorded_slots_even_after_a_reinforcement() {
        let data = status_spells();
        for (id, status) in [(256, TimedStatus::Confused), (257, TimedStatus::ItemSealed),
            (260, TimedStatus::Berserk)]
        {
            for refresh in [false, true] {
                let mut b = status_battle();
                let summon = b.actors[8].take();
                let spell = data.magic(id).unwrap();
                let saved = b.party_spell_target_mask(spell);
                b.actors[8] = summon;
                let mask = if refresh { b.party_spell_target_mask(spell) } else { saved };
                let rng = b.rng;
                let report = b.resolve_party_spell_packet(0, spell, SpellTargets::Group(mask),
                    [true; ACTOR_SLOTS], false).unwrap();
                assert_eq!(b.actor(8).unwrap().status(), refresh.then_some(status));
                assert_eq!(b.actor(9).unwrap().status(), Some(status));
                assert_eq!(report.mp_change, -20);
                assert_eq!(b.rng, rng);
            }
        }
    }

    #[test]
    fn explicit_poison_orders_do_not_reselect_or_invent_a_condition_for_raw_7711() {
        let data = status_spells();
        for (index, id) in [207, 224, 232, 215, 240, 7711].into_iter().enumerate() {
            let mut b = status_battle();
            let rng = b.rng;
            let spell = data.magic(id).unwrap();
            let report = b.resolve_party_spell_packet(0, spell, SpellTargets::Single(9),
                [true; ACTOR_SLOTS], false).unwrap();
            assert_eq!((report.mp_change, report.targets[0].poison_changed), (-20, id != 7711));
            assert_eq!(b.actor(9).unwrap().poison.active, std::array::from_fn(|i| i == index));
            assert_eq!(b.rng, rng);
            let mut mixed = spell.clone();
            mixed.special_effect = 1;
            assert!(!super::super::magic::poison_spell(&mixed));
        }
    }

    #[test]
    fn sonic_attack_rolls_only_on_contact_and_wakes_only_on_later_damage() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7342, spells: [255, 236, 0, 0], uses_items: false };
        for (old, moved) in [(None, false), (Some(TimedStatus::Mirror), false),
            (Some(TimedStatus::MagicBarrier), false), (Some(TimedStatus::Hidden), false),
            (Some(TimedStatus::MagicBarrier), true), (None, true)]
        {
            let mut b = status_battle();
            let target = b.actors[0].as_mut().unwrap();
            target.turn_effects.status = old.map(|flag| (flag, 4));
            target.vitals.invulnerable = target.fire_hidden();
            b.timeline.set_progress(0, 0, 6464, true);
            b.rng = CombatRng::new(1);
            let report = b.resolve_enemy_spell(9, &profile, 255, SpellTargets::Single(0),
                std::array::from_fn(|i| i != 0 || !moved), &data).unwrap();
            assert_eq!((report.qi_change, report.mp_change), (0, -15));
            assert_eq!(b.actor(0).unwrap().vitals.current.hp, 10000);
            let hit = !moved && !matches!(old, Some(TimedStatus::MagicBarrier | TimedStatus::Hidden));
            let meter = b.timeline.meter(0).unwrap();
            if hit {
                assert_eq!((b.rng.draws(), b.rng.state()), (1, 2745024));
                assert_eq!((meter.preparing, meter.action), (false, 0));
                assert_eq!(b.actor(0).unwrap().turn_effects.status, Some((TimedStatus::Asleep, 8)));
                assert_eq!(report.targets[0].status_applied, Some(SpellStatus::Asleep));
                assert!(!report.targets[0].charge_restarted);
                for delta in [0, 1] {
                    b.apply_hp(0, delta, 9);
                    assert!(b.actor(0).unwrap().cannot_act());
                }
                assert_eq!(b.apply_hp(0, -1, 9), -1);
                assert_eq!(b.actor(0).unwrap().status(), None);
            } else {
                assert_eq!(b.rng, CombatRng::new(1));
                assert_eq!((meter.preparing, meter.action), (true, 6464));
                assert_eq!(b.actor(0).unwrap().status(), old);
                assert_eq!(report.targets.is_empty(), !moved && old == Some(TimedStatus::MagicBarrier));
                if moved { assert!(report.targets[0].missed); }
            }
        }
    }

    #[test]
    fn ghost_group_orders_keep_the_snapshot_and_apply_control_in_slot_order() {
        use super::super::automatic::Control;
        let data = status_spells();
        for (id, status, control) in [(256, TimedStatus::Confused, Control::Confused),
            (260, TimedStatus::Berserk, Control::Berserk)]
        {
            let profile = EnemyAiProfile { role_id: 7380, spells: [id, 0, 0, 0], uses_items: false };
            let mut b = BattleState::new(std::array::from_fn(|i| (i < 5 || i == 9).then(actor)),
                Opening::EnemiesReady, 1, 0);
            let rng = b.rng;
            b.timeline.set_progress(0, 0, 6464, true);
            b.timeline.set_progress(1, 6364, 0, false);
            b.actors[0].as_mut().unwrap().turn_effects.status = Some((TimedStatus::PhysicalBarrier, 4));
            b.actors[2].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
            let dead = b.actors[4].as_mut().unwrap();
            dead.vitals.current.hp = 0;
            dead.vitals.enabled = false;
            let mask = SpellTargets::Group(std::array::from_fn(|i| i < 5));
            let report = b.resolve_enemy_spell(9, &profile, id, mask,
                std::array::from_fn(|i| i != 3), &data).unwrap();
            assert_eq!(report.targets.iter().map(|r| r.target).collect::<Vec<_>>(), [0, 1, 3, 4]);
            assert!(report.targets[2].missed);
            assert!(report.targets.iter().all(|r| r.hp_change == 0 && !r.charge_restarted));
            for i in [0, 1, 4] {
                let a = b.actor(i).unwrap();
                assert_eq!(a.turn_effects.status, Some((status, 32767)));
                assert_eq!(a.automatic_control(), Some(control));
            }
            assert_eq!(b.actor(4).unwrap().vitals.current.hp, 0);
            assert!(!b.timeline.meter(0).unwrap().preparing);
            assert_eq!(b.timeline.meter(1).unwrap().ready, 6364);
            assert_eq!(b.actor(3).unwrap().status(), None);
            assert_eq!(report.mp_change, -20);
            assert_eq!(b.rng, rng);
            assert_eq!(b.resolve_enemy_spell(9, &profile, id, SpellTargets::Single(0), [true; 11], &data),
                Err(SpellError::InvalidTarget));
            let blocked = b.resolve_enemy_spell(9, &profile, id, mask, [false; 11], &data).unwrap();
            assert_eq!(blocked.mp_change, -20);
            assert!(blocked.targets.iter().all(|r| r.missed));
        }
    }

    #[test]
    fn fire_hide_refreshes_protects_and_releases_on_the_owners_fifth_turn() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7389, spells: [213, 244, 0, 0], uses_items: false };
        let mut b = status_battle();
        let a = b.actors[8].as_mut().unwrap();
        a.turn_effects.status = Some((TimedStatus::Confused, 32767));
        a.turn_effects.attributes[3] = -2;
        b.timeline.set_progress(8, 0, 6464, true);
        let cast = |b: &mut BattleState, id| b.resolve_enemy_spell(9, &profile, id,
            SpellTargets::Single(8), [true; 11], &data).unwrap();
        for _ in 0..2 {
            assert_eq!(cast(&mut b, 213).mp_change, -3);
            b.process_turn_effects(9).unwrap();
            assert_eq!(b.actor(8).unwrap().turn_effects.status, Some((TimedStatus::Hidden, 5)));
            assert!(b.actor(8).unwrap().vitals.invulnerable);
            assert_eq!(b.timeline.meter(8).unwrap().action, 6464);
            assert_eq!(b.apply_hp(8, -200, 0), 0);
            assert!(!b.set_poison(8, 0, true).unwrap());
            assert_eq!(cast(&mut b, 244).targets[0].status_applied, None);
            let rng = b.rng;
            b.apply_control(8, TimedStatus::Asleep);
            assert_eq!(b.rng, rng);
            for _ in 0..4 { b.process_turn_effects(8).unwrap(); }
            assert_eq!(b.actor(8).unwrap().turn_effects.status, Some((TimedStatus::Hidden, 1)));
        }
        b.process_turn_effects(8).unwrap();
        assert!(!b.actor(8).unwrap().vitals.invulnerable);
        assert!(b.actor(8).unwrap().has_attribute_penalty());
        assert_eq!(b.apply_hp(8, -200, 0), -200);
        b.process_turn_effects(8).unwrap();
        assert_eq!(b.actor(8).unwrap().turn_effects, TurnEffects::default());
        b.resolve_party_spell_packet(0, data.magic(213).unwrap(), SpellTargets::Single(0),
            [true; 11], false).unwrap();
        assert!(b.actor(0).unwrap().vitals.invulnerable);
        b.clear_victory_invulnerability();
        assert!(!b.actor(0).unwrap().vitals.invulnerable);
        assert_eq!(b.actor(0).unwrap().status(), None);
    }

    #[test]
    fn fire_hide_rejects_hp_after_variance_but_blocks_sleep_before_its_draw() {
        let data = status_spells();
        let (_, attacks) = control_spells();
        let profile = EnemyAiProfile {
            role_id: 7389,
            spells: [213, 230, 0, 0],
            uses_items: false,
        };
        let mut b = status_battle();
        let target = SpellTargets::Single(8);
        b.actors[8].as_mut().unwrap().vitals.current.hp = 5000;
        b.resolve_enemy_spell(9, &profile, 213, target, [true; 11], &data)
            .unwrap();
        for id in [301, 4205, 230] {
            b.rng = CombatRng::new(1);
            let hit = if id == 230 {
                b.resolve_enemy_spell(9, &profile, id, target, [true; 11], &data)
            } else {
                b.resolve_party_spell_packet(
                    0,
                    attacks.magic(id).unwrap(),
                    target,
                    [true; 11],
                    false,
                )
            }
            .unwrap();
            assert_eq!((b.rng.draws(), b.rng.state()), (2, 3357800067));
            assert!(!hit.targets[0].missed);
            assert_eq!(hit.targets[0].hp_change, 0);
        }
        let rng = b.rng;
        let hit = b
            .resolve_party_spell_packet(0, data.magic(255).unwrap(), target, [true; 11], false)
            .unwrap();
        assert_eq!(hit.targets[0].status_applied, None);
        assert_eq!(b.rng, rng);
        assert_eq!(b.actor(8).unwrap().vitals.current.hp, 5000);
        assert_eq!(
            b.actor(8).unwrap().turn_effects.status,
            Some((TimedStatus::Hidden, 5))
        );
    }

    #[test]
    fn formation_drops_preserve_actors_and_only_a_changed_exit_spends_the_operators_turn() {
        use crate::openpal3::combat::commands::BattleCommands;
        let mut b = BattleState::new(
            std::array::from_fn(|i| (i <= 5).then(actor)),
            Opening::PartyReady,
            1,
            0,
        );
        b.formation_slots[..5].copy_from_slice(&[3, 5, 1, 2, 4].map(Some));
        let before = b.party_formation();
        for status in [
            TimedStatus::Immobilized,
            TimedStatus::Asleep,
            TimedStatus::Confused,
            TimedStatus::Berserk,
        ] {
            b.actors[2].as_mut().unwrap().turn_effects.status = Some((status, 1));
            assert!(!b.move_party_member(2, 3));
            assert!(!b.move_party_member(0, 1));
        }
        b.actors[2].as_mut().unwrap().turn_effects.status = Some((TimedStatus::Silenced, 1));
        b.actors[1].as_mut().unwrap().vitals.enabled = false;
        assert!(!b.move_party_member(2, 5));
        b.actors[1].as_mut().unwrap().vitals.enabled = true;
        let mut commands = BattleCommands::new(b);
        assert!(commands.move_party_member(4, 2, 5));
        assert_eq!(
            commands.battle().party_formation(),
            [3, 1, 5, 2, 4].map(Some)
        );
        assert!(commands.move_party_member(4, 2, 1));
        assert_eq!(commands.confirm_formation(4, before), Ok(None));
        assert!(commands.is_ready(4));
        assert!(commands.move_party_member(4, 2, 6));
        assert!(commands.confirm_formation(4, before).unwrap().is_some());
        assert!(commands.advance_to(0.).unwrap().is_empty());
        assert_eq!(
            commands.battle().party_formation(),
            [3, 5, 6, 2, 4].map(Some)
        );
        assert!(commands.is_ready(2) && !commands.is_ready(4));
        assert_eq!(commands.battle().rng().draws(), 0);
    }

    #[test]
    fn shift_restarts_the_six_position_shuffle_for_each_hit_and_pays_once() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7395, spells: [260, 263, 0, 0], uses_items: false };
        for (count, positions, state) in [
            (1, [2, 1, 6], 120733505), (2, [3, 2, 6], 3168190081), (3, [3, 1, 4], 976059841),
        ] {
            let mut b = status_battle();
            b.actors[4] = Some(actor());
            b.rng = CombatRng::new(1);
            for slot in 0..(3 - count) {
                b.actors[slot].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
            }
            let last = b.actors[4].as_mut().unwrap();
            last.vitals.invulnerable = true;
            last.turn_effects.status = Some((TimedStatus::Hidden, 5));
            let group = SpellTargets::Group(std::array::from_fn(|i| matches!(i, 0 | 1 | 4)));
            let result = b.resolve_enemy_spell(9, &profile, 263, group, [true; 11], &data).unwrap();
            let [first, second, fifth] = positions.map(Some);
            assert_eq!(result.party_formation, Some([first, second, None, None, fifth]));
            assert_eq!(&b.formation_slots[..5], &result.party_formation.unwrap());
            assert_eq!((result.targets.len(), result.mp_change), (count, -20));
            assert_eq!((b.rng.draws(), b.rng.state()), (64 * count as u32, state));
        }
        let mut b = status_battle();
        b.actors[2..5].fill(Some(actor()));
        b.rng = CombatRng::new(1);
        let all = SpellTargets::Group(std::array::from_fn(|i| i < 5));
        let result = b.resolve_enemy_spell(9, &profile, 263, all, [true; 11], &data).unwrap();
        assert_eq!(result.party_formation, Some([4, 2, 5, 3, 6].map(Some)));
        assert_eq!((b.rng.draws(), b.rng.state()), (320, 821148737));
        for (moving, busy) in [(true, false), (false, true), (false, false)] {
            let mut b = status_battle();
            b.actors[1].as_mut().unwrap().vitals.current.hp = 0;
            b.normalize_resources();
            b.party_group_active = busy;
            b.rng = CombatRng::new(1);
            let mut rest = [true; 11];
            rest[1] = !moving;
            let group = SpellTargets::Group(std::array::from_fn(|i| i == 0));
            let result = b.resolve_enemy_spell(9, &profile, 263, group, rest, &data).unwrap();
            assert_eq!(result.mp_change, -20);
            assert_eq!(b.rng.draws(), if busy || moving { 0 } else { 64 });
            assert_eq!(result.party_formation, (!busy && !moving).then_some([Some(2), Some(1), None, None, None]));
        }
    }

    #[test]
    fn center_has_no_element_and_protects_the_rear_only_from_direct_physical_selection() {
        let mut b = status_battle();
        b.actors[8] = None;
        let profile = EnemyAiProfile { role_id: 701, spells: [0; 4], uses_items: false };
        for (element, (rear, flank)) in [(5, 1), (1, 2), (4, 2), (2, 1), (3, 4)].into_iter().enumerate() {
            b.set_arena_element(element);
            b.formation_slots[0] = Some(rear);
            for (pos, pattern, expected) in [
                (flank, AttackPattern::Single, 0), (6, AttackPattern::Single, 1),
                (6, AttackPattern::Row, 1), (6, AttackPattern::Column, 0),
            ] {
                b.formation_slots[1] = Some(pos);
                b.attack_patterns[9] = pattern;
                b.rng = CombatRng::new(3428989595);
                assert_eq!(b.choose_enemy_physical(9, &profile), Ok(Some(expected)));
                assert_eq!((b.rng.draws(), b.rng.state()), if expected == 0 { (2, 956208621) } else { (3, 3066351868) });
            }
            assert_eq!(b.position_element(1), None);
            assert_eq!(b.attack_targets(9, 1), [0, 1]);
            b.attack_patterns[9] = AttackPattern::Row;
            b.formation_slots[0] = Some(flank);
            assert_eq!(b.attack_targets(9, 1), [0, 1]);
        }
        b.formation_slots[0] = Some(3);
        b.actors[1].as_mut().unwrap().vitals.enabled = false;
        assert!(!b.physical_candidates(9, [true; 11])[0]);
        b.actors[1].as_mut().unwrap().vitals.current.hp = 0;
        assert!(b.physical_candidates(9, [true; 11])[0]);
    }

    #[test]
    fn special_18_is_inert_and_condition_25_bypasses_the_damage_path() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7390, spells: [258, 259, 0, 0], uses_items: false };
        for spell in [258, 259] {
            for old in [TimedStatus::Asleep, TimedStatus::MagicBarrier, TimedStatus::Hidden] {
                let mut b = status_battle();
                let target = b.actors[0].as_mut().unwrap();
                target.vitals.current.qi = 41;
                target.vitals.invulnerable = old == TimedStatus::Hidden;
                target.vitals.defending = true;
                target.poison.active[0] = true;
                target.turn_effects.status = Some((old, 3));
                let rng = b.rng;
                let hit = b.resolve_enemy_spell(9, &profile, spell, SpellTargets::Single(0), [true; 11], &data).unwrap();
                let killed = spell == 259 && old == TimedStatus::Asleep;
                assert_eq!(hit.mp_change, -20);
                assert_eq!(hit.targets.is_empty(), old == TimedStatus::MagicBarrier);
                for packet in hit.targets {
                    assert_eq!(packet.status_applied, killed.then_some(SpellStatus::InstantDeath));
                    assert_eq!((packet.hp_change, packet.hp_delta), (if killed { -10000 } else { 0 }, 0));
                    assert!(!packet.triggers_impact());
                }
                assert_eq!(b.rng, rng);
                assert_eq!(b.take_deaths(), [false; 11]);
                let recipient = b.actor(0).unwrap();
                assert!(recipient.vitals.enabled && recipient.vitals.defending && recipient.poison.active[0]);
                assert_eq!(recipient.turn_effects.status, Some((old, 3)));
                assert_eq!(recipient.death_credit, None);
                assert_eq!((recipient.vitals.current.qi, recipient.vitals.current.mp), (41, 100));
                assert_eq!(b.normalize_resources()[0], killed);
                assert!(!b.normalize_resources()[0]);
            }
            let mut b = status_battle();
            b.actors[9].as_mut().unwrap().vitals.current.mp = 19;
            let target = SpellTargets::Single(0);
            assert_eq!(b.resolve_enemy_spell(9, &profile, spell, target, [true; 11], &data), Err(SpellError::InsufficientMp));
            let report = b.resolve_enemy_spell_packet(9, &profile, spell, target, [false; 11], &data, false).unwrap();
            assert!(report.targets[0].missed);
            assert_eq!(report.mp_change, -19);
        }
        let mut b = status_battle();
        b.actors[9].as_mut().unwrap().vitals.mp_discount_percent = 50.0;
        let report = b.resolve_enemy_spell(9, &profile, 258, SpellTargets::Single(0), [true; 11], &data).unwrap();
        assert_eq!(report.mp_change, -10);
    }

    #[test]
    fn cures_share_the_first_negative_flag_check_but_clear_different_ranges() {
        let data = status_spells();
        for (id, role_id, cost, effect) in [(226, 7349, 8, SpellStatus::ClearMind), (242, 7325, 16, SpellStatus::ClearControl)] {
            let profile = EnemyAiProfile { role_id, spells: [id, 0, 0, 0], uses_items: false };
            for old in [TimedStatus::Immobilized, TimedStatus::Silenced, TimedStatus::ItemSealed,
                TimedStatus::Asleep, TimedStatus::Confused, TimedStatus::Berserk]
            {
                for poison in [false, true] {
                    let mut b = status_battle();
                    b.apply_control(8, old);
                    b.actors[8].as_mut().unwrap().poison.active[0] = poison;
                    b.rng = CombatRng::new(3337565728);
                    let clears = id == 242 || (old as u8) >= 17;
                    let action = b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap();
                    assert_eq!(action, (clears && !poison).then_some(EnemyAction::Spell { spell_id: id, target: Some(8) }));
                    let rng = b.rng;
                    let report = b.resolve_enemy_spell(9, &profile, id, SpellTargets::Single(8), [true; 11], &data).unwrap();
                    assert_eq!(report.targets[0].status_applied, clears.then_some(effect));
                    assert_eq!((report.mp_change, report.targets[0].hp_change), (-cost, 0));
                    assert_eq!(b.actor(8).unwrap().status(), (!clears).then_some(old));
                    assert_eq!(b.actor(8).unwrap().poison.active[0], poison);
                    assert_eq!(b.rng, rng);
                }
            }
        }
        let mut b = status_battle();
        b.actors[8].as_mut().unwrap().turn_effects.attributes[2] = -4;
        let profile = EnemyAiProfile { role_id: 7313, spells: [206, 239, 0, 0], uses_items: false };
        let result = b.resolve_enemy_spell(9, &profile, 239, SpellTargets::Single(8), [true; 11], &data).unwrap();
        assert_eq!((result.mp_change, b.actor(8).unwrap().turn_effects.attributes[2]), (-4, 5));
    }

    #[test]
    fn three_headed_bird_selects_cleanse_for_wounds_or_the_first_curable_flag() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7380, spells: [260, 209, 0, 0], uses_items: false };
        for old in [TimedStatus::Immobilized, TimedStatus::Silenced, TimedStatus::ItemSealed,
            TimedStatus::Asleep, TimedStatus::Confused, TimedStatus::Berserk]
        {
            let mut b = status_battle();
            b.apply_control(8, old);
            b.rng = CombatRng::new(3337565728);
            let action = b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap();
            let clear = (old as u8) <= 16;
            assert_eq!(action, clear.then_some(EnemyAction::Spell { spell_id: 209, target: Some(8) }));
            let report = b.resolve_enemy_spell(9, &profile, 209, SpellTargets::Single(8), [true; 11], &data).unwrap();
            assert_eq!(report.mp_change, -10);
            assert_eq!(report.targets[0].status_applied, clear.then_some(SpellStatus::Cleanse));
            assert_eq!(b.actor(8).unwrap().status(), (!clear).then_some(old));
        }
        let mut b = status_battle();
        b.apply_control(8, TimedStatus::Silenced);
        b.actors[0].as_mut().unwrap().vitals.enabled = false;
        b.actors[0].as_mut().unwrap().vitals.current.hp = 0;
        b.rng = CombatRng::new(3337565728);
        assert_eq!(b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap(), None);
        assert_eq!((b.rng.draws(), b.rng.state()), (13, 1461671999));
        let mut b = status_battle();
        b.actors[8] = None;
        b.actors[9].as_mut().unwrap().vitals.current.hp = 4500;
        b.rng = CombatRng::new(2654435761);
        assert_eq!(b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap(),
            Some(EnemyAction::Spell { spell_id: 209, target: Some(9) }));
        assert_eq!((b.rng.draws(), b.rng.state()), (10, 81880923));
    }

    #[test]
    fn lotus_uses_group_healing_only_after_reaching_its_critical_self() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7407, spells: [238, 236, 0, 0], uses_items: false };
        for (hp, mp, heal) in [(2500, 20, false), (2400, 20, true), (1500, 19, false)] {
            let mut b = status_battle();
            let caster = b.actors[9].as_mut().unwrap();
            caster.vitals.current.hp = hp;
            caster.vitals.current.mp = mp;
            b.rng = CombatRng::new(2654435761);
            assert_eq!(b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap(),
                heal.then_some(EnemyAction::Spell { spell_id: 236, target: None }));
            assert_eq!((b.rng.draws(), b.rng.state()), (10, 81880923));
        }
    }

    #[test]
    fn filtered_support_slot_keeps_its_draw_without_casting_the_other_spell() {
        use fileformats::pal3::gdb::RoleDefinition;
        let role = RoleDefinition { id: 7389, spells: [213, 244, 0, 0], ..Default::default() };
        let boost = status_spells().magic(244).unwrap().clone();
        let mut hidden = boost.clone();
        hidden.id = 213;
        hidden.mp_cost = 3;
        hidden.conditions = [0; 25];
        hidden.conditions[22] = 1;
        let data = crate::openpal3::loaders::stats::test_data_with_combat(&[role], &[hidden, boost]);
        let profile = EnemyAiProfile { role_id: 7389, spells: [0, 244, 0, 0], uses_items: false };
        let mut b = status_battle();
        b.actors[8] = None;
        for (seed, expected, state) in [(2227139564, false, 3859068187), (3275964999, true, 555588378)] {
            b.rng = CombatRng::new(seed);
            assert_eq!(b.choose_enemy_offensive_action(9, &profile, [true; 11], &data).unwrap(),
                expected.then_some(EnemyAction::Spell { spell_id: 244, target: Some(9) }));
            assert_eq!((b.rng.draws(), b.rng.state()), (13, state));
        }
    }

    #[test]
    fn pupa_speed_spell_replaces_slow_and_preserves_an_ongoing_charge() {
        let data = status_spells();
        let mut b = status_battle();
        let profile = EnemyAiProfile { role_id: 7398, spells: [206, 229, 0, 0], uses_items: false };
        let target = b.actors[8].as_mut().unwrap();
        target.attributes.speed = 12;
        target.turn_effects.attributes[3] = -5;
        b.timeline.set_speed(8, 9);
        b.timeline.set_progress(8, 0, 6464, true);
        b.timeline.begin_action(8, 192);
        let hit = b.resolve_enemy_spell(9, &profile, 206, SpellTargets::Single(8), [true; 11], &data).unwrap();
        assert_eq!(hit.targets[0].status_applied, Some(SpellStatus::SpeedUp));
        for turn in 0..=5 {
            let meter = b.timeline.meter(8).unwrap();
            let rate = if turn < 5 { 95 } else { 80 };
            assert_eq!((meter.ready_rate, meter.action_rate, meter.action), (rate, rate, 6464));
            assert!(meter.preparing);
            if turn < 5 { b.process_turn_effects(8).unwrap(); }
        }
    }

    #[test]
    fn status_spells_replace_only_the_matching_timer_and_refresh_without_damage() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7306, spells: [235, 229, 214, 0], uses_items: false };
        let mut b = status_battle();
        let rng = b.rng;
        for (id, target, expected) in [(235, 8, SpellStatus::DefenseUp), (214, 0, SpellStatus::AttackDown)] {
            let who = b.actors[target].as_mut().unwrap();
            who.turn_effects.attributes = [3, -2, 0, 0];
            who.attributes.attack = 12;
            who.attributes.defense = 12;
            b.timeline_mut().set_progress(target, 0, 11499, true);
            for _ in 0..2 {
                let report = b.resolve_enemy_spell(
                    9, &profile, id, SpellTargets::Single(target), [true; 11], &data,
                ).unwrap();
                assert_eq!((report.mp_change, report.qi_change), (-3, 0));
                let packet = report.targets[0];
                assert_eq!(packet.status_applied, Some(expected));
                assert!(!packet.missed && !packet.charge_restarted && !packet.poison_changed);
                assert_eq!(packet.hp_change, 0);
                assert_eq!(b.timeline().meter(target).unwrap().action, 11499);
                let who = b.actor(target).unwrap();
                assert!(who.spell_statuses().any(|entry| entry == (expected, 5)));
                let attrs = who.effective_attributes();
                assert_eq!(if id == 235 { attrs.defense } else { attrs.attack }, if id == 235 { 15 } else { 9 });
                b.process_turn_effects(target).unwrap();
            }
            for left in (0..4).rev() {
                b.process_turn_effects(target).unwrap();
                assert_eq!(b.actor(target).unwrap().spell_statuses().find(|&(kind, _)| kind == expected),
                    (left > 0).then_some((expected, left)));
            }
            let attrs = b.actor(target).unwrap().effective_attributes();
            assert_eq!((attrs.attack, attrs.defense), (12, 12));
        }
        assert_eq!(b.rng, rng);
    }

    #[test]
    fn four_debuffs_refresh_independently_and_slow_an_ongoing_charge() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7378, spells: [214, 238, 205, 222], uses_items: false };
        for (source, target) in [(9, 0), (0, 9)] {
            let mut b = status_battle();
            let rng = b.rng;
            let recipient = b.actors[target].as_mut().unwrap();
            recipient.attributes.attack = 12;
            recipient.attributes.defense = 12;
            recipient.attributes.luck = 12;
            recipient.attributes.speed = 12;
            recipient.turn_effects.attributes = [5; 4];
            recipient.turn_effects.status = Some((TimedStatus::Mirror, 5));
            b.timeline.set_speed(target, 15);
            b.timeline.set_progress(target, 0, 6464, true);
            b.timeline.begin_action(target, 192);
            for (i, (id, effect)) in [
                (214, SpellStatus::AttackDown), (238, SpellStatus::DefenseDown),
                (205, SpellStatus::LuckDown), (222, SpellStatus::SpeedDown),
                (238, SpellStatus::DefenseDown),
            ].into_iter().enumerate() {
                if i > 0 { b.process_turn_effects(target).unwrap(); }
                let single = SpellTargets::Single(target);
                let report = if source < 5 {
                    b.resolve_party_spell_packet(source, data.magic(id).unwrap(), single, [true; 11], false)
                } else {
                    b.resolve_enemy_spell(source, &profile, id, single, [true; 11], &data)
                }.unwrap();
                assert_eq!((report.mp_change, report.targets[0].hp_change), (-3, 0));
                assert_eq!(report.targets[0].status_applied, Some(effect));
                assert!(!report.targets[0].charge_restarted);
                b.process_turn_effects(source).unwrap();
                let meter = b.timeline.meter(target).unwrap();
                assert_eq!((meter.action, meter.preparing), (6464, true));
                assert_eq!((meter.ready_rate, meter.action_rate), if i < 3 { (95, 192) } else { (65, 65) });
            }
            let recipient = b.actor(target).unwrap();
            assert_eq!(recipient.turn_effects.attributes, [-1, -5, -3, -4]);
            assert!(recipient.reflects_physical());
            let a = recipient.effective_attributes();
            assert_eq!([a.attack, a.defense, a.luck, a.speed], [9; 4]);
            for i in 1..=5 {
                b.process_turn_effects(target).unwrap();
                let meter = b.timeline.meter(target).unwrap();
                let rate = if i < 4 { 65 } else { 80 };
                assert_eq!((meter.ready_rate, meter.action_rate, meter.action), (rate, rate, 6464));
            }
            assert_eq!(b.actor(target).unwrap().turn_effects, TurnEffects::default());
            assert_eq!(b.rng, rng);
        }
    }

    #[test]
    fn support_barriers_replace_mirror_and_magic_barrier_blocks_its_own_refresh() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7355, spells: [221, 223, 244, 0], uses_items: false };
        let mut b = status_battle();
        let target = b.actors[8].as_mut().unwrap();
        target.turn_effects.attributes = [-4; 4];
        target.turn_effects.status = Some((TimedStatus::Mirror, 5));
        let cast = |b: &mut BattleState, id| {
            b.resolve_enemy_spell(9, &profile, id, SpellTargets::Single(8), [true; 11], &data).unwrap()
        };
        assert_eq!(cast(&mut b, 244).mp_change, -20);
        assert_eq!(b.actor(8).unwrap().turn_effects.attributes, [5; 4]);
        assert!(b.actor(8).unwrap().reflects_physical());
        for (id, status) in [(223, TimedStatus::PhysicalBarrier), (221, TimedStatus::MagicBarrier)] {
            assert_eq!(cast(&mut b, id).mp_change, -12);
            assert_eq!(b.actor(8).unwrap().turn_effects.status, Some((status, 4)));
        }
        b.process_turn_effects(8).unwrap();
        for id in [221, 223] {
            let report = cast(&mut b, id);
            assert_eq!(report.mp_change, -12);
            assert!(report.targets.is_empty());
            assert_eq!(b.actor(8).unwrap().turn_effects.status, Some((TimedStatus::MagicBarrier, 3)));
        }
        for _ in 0..3 { b.process_turn_effects(8).unwrap(); }
        assert!(!b.actor(8).unwrap().has_magic_barrier());
        assert_eq!(b.actor(8).unwrap().turn_effects.attributes, [1; 4]);
        let mut mixed = data.magic(244).unwrap().clone();
        mixed.conditions[9] = 0;
        assert_eq!(SpellStatus::from_magic(&mixed), None);
    }

    #[test]
    fn mirror_replaces_control_reflects_physical_only_and_expires_on_the_recipient() {
        let data = status_spells();
        let profile = EnemyAiProfile { role_id: 7317, spells: [229, 214, 0, 0], uses_items: false };
        for (target, attacker, duration) in [(0, 9, 3), (8, 0, 5)] {
            let mut b = status_battle();
            b.apply_control(target, TimedStatus::ItemSealed);
            let single = SpellTargets::Single(target);
            let report = if target < 5 {
                b.resolve_party_spell_packet(1, data.magic(229).unwrap(), single, [true; 11], false)
            } else {
                b.resolve_enemy_spell(9, &profile, 229, single, [true; 11], &data)
            }.unwrap();
            assert_eq!(report.mp_change, -16);
            assert_eq!(b.actor(target).unwrap().control_label(), None);
            assert_eq!(b.actor(target).unwrap().turn_effects.status, Some((TimedStatus::Mirror, duration)));
            if target == 0 {
                let hit = b.resolve_enemy_spell(9, &profile, 214, single, [true; 11], &data).unwrap();
                assert_eq!(hit.targets[0].status_applied, Some(SpellStatus::AttackDown));
            }
            for _ in 0..duration {
                let hit = b.resolve_physical(attacker, target).unwrap();
                assert!(hit.reflected && hit.hp_change < 0);
                assert_eq!(hit.recipient, Some(attacker));
                b.process_turn_effects(target).unwrap();
            }
            assert_eq!(b.actor(target).unwrap().vitals.current.hp, 10000);
            assert_eq!(b.resolve_physical(attacker, target).unwrap().recipient, Some(target));
        }
    }

    #[test]
    fn status_packets_keep_the_selected_side_and_pay_after_movement_or_ward() {
        let data = status_spells();
        for (id, target, cost) in [
            (229, 8, 16), (235, 8, 3), (214, 0, 3), (238, 0, 3), (205, 0, 3),
            (222, 0, 3), (223, 8, 12), (221, 8, 12), (218, 8, 3), (244, 8, 20),
        ] {
            let profile = EnemyAiProfile { role_id: 7317, spells: [id, 0, 0, 0], uses_items: false };
            let mut b = status_battle();
            let single = SpellTargets::Single(target);
            let invalid = SpellTargets::Single(8 - target);
            let mask = b.party_spell_target_mask(data.magic(id).unwrap());
            assert!(mask[8 - target] && !mask[target]);
            assert_eq!(b.resolve_enemy_spell(9, &profile, id, invalid, [true; 11], &data),
                Err(SpellError::InvalidTarget));
            b.actors[target].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
            for rest in [false, true] {
                let r = b.resolve_enemy_spell(9, &profile, id, single, [rest; 11], &data).unwrap();
                assert_eq!(r.mp_change, -cost);
                if rest {
                    assert!(r.targets.is_empty());
                } else {
                    assert!(r.targets[0].missed && r.targets[0].status_applied.is_none());
                }
                assert!(b.actor(target).unwrap().has_magic_barrier());
            }
            let actor = b.actors[target].as_mut().unwrap();
            actor.turn_effects.status = None;
            actor.vitals.current.hp = 0;
            actor.vitals.enabled = false;
            assert_eq!(b.resolve_enemy_spell(9, &profile, id, single, [true; 11], &data),
                Err(SpellError::InvalidTarget));
            let r = b.resolve_enemy_spell_packet(9, &profile, id, single, [true; 11], &data, false).unwrap();
            assert!(r.targets[0].status_applied.is_some());
            assert_eq!(b.actor(target).unwrap().vitals.current.hp, 0);
        }
    }

    #[test]
    fn special_turn_thresholds_and_occupied_slots_match_native_rolls() {
        // First ten-bit rolls for these seeds are 50, 51, 204 and 205.
        for (id, turn, seed, expected, draws) in [
            (7378, 2, 1258, None, 0),
            (7378, 3, 1258, Some(6), 1),
            (7378, 4, 4, None, 1),
            (7378, 5, 1258, Some(6), 1),
            (7395, 1, 678, None, 0),
            (7395, 2, 678, Some(7), 1),
            (7395, 2, 51, None, 1),
            (7395, 3, 678, None, 0),
        ] {
            let mut actors = std::array::from_fn(|i| matches!(i, 5 | 6 | 10).then(actor));
            actors[5].as_mut().unwrap().vitals.current.hp = 0;
            let dead = actors[6].as_mut().unwrap();
            dead.vitals.current.hp = 0;
            dead.vitals.enabled = false;
            actors[10].as_mut().unwrap().role_id = Some(id);
            let mut b = BattleState::new(actors, Opening::PartyReady, seed, 0);
            assert_eq!(b.special_turn(10, turn), expected);
            assert_eq!(b.rng.draws(), draws);
            assert_eq!(b.actor(5).unwrap().vitals.current.hp, 0);
        }
        for (id, turn) in [(7378, 3), (7395, 2)] {
            let mut actors = std::array::from_fn(|i| (i >= 5).then(actor));
            actors[5].as_mut().unwrap().vitals.removed = true;
            actors[10].as_mut().unwrap().role_id = Some(id);
            let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
            assert_eq!(b.special_turn(10, turn), None);
            assert_eq!(b.rng.draws(), 1);
        }
    }

    #[test]
    fn blood_cloud_summon_can_summon_again_without_inheriting_opening_or_live_effects() {
        let mut actors = std::array::from_fn(|_| None);
        let mut cloud = actor();
        cloud.role_id = Some(7395);
        cloud.turn_effects.status = Some((TimedStatus::PhysicalBarrier, 4));
        cloud.steal_pool.money = 33;
        actors[10] = Some(cloud);
        let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
        let source = b.actors[10].as_mut().unwrap();
        source.steal_pool.money = 0;
        source.vitals.current.hp = 1;
        source.vitals.invulnerable = true;
        assert_eq!(b.special_turn(10, 2), Some(5));
        assert_eq!(b.special_turn(5, 2), Some(6));
        for slot in [5, 6] {
            let a = b.actor(slot).unwrap();
            assert_eq!(a.vitals.current, a.vitals.maximum);
            assert!(!a.vitals.invulnerable);
            assert_eq!(a.turn_effects, TurnEffects::default());
            assert_eq!((a.qi_gain, a.steal_pool.money), (0, 33));
            assert_eq!(b.formation_slots[slot], Some((slot - 4) as u8));
        }
        assert_eq!(b.rng.draws(), 2);
    }

    #[test]
    fn settlement_counts_the_current_enemy_in_a_reused_slot_only_once() {
        use super::super::{lifecycle::BattleOutcome, settlement::BattleSettlement};
        use crate::openpal3::{
            loaders::stats::test_data_with_combat_items, states::persistent_state::PersistentState,
        };
        use fileformats::pal3::gdb::{ItemDefinition, RoleDefinition};
        let data = test_data_with_combat_items(
            &[
                RoleDefinition { id: 7302, experience: 100, money: 10, ..Default::default() },
                RoleDefinition {
                    id: 7378, experience: 20, money: 3, reward_item: 42, reward_item_count: 1,
                    ..Default::default()
                },
            ],
            &[],
            &[ItemDefinition { id: 6603, category: 11, ..Default::default() }],
        );
        let save = PersistentState::new("OpenPAL3".into());
        let mut actors = std::array::from_fn(|i| matches!(i, 5 | 10).then(actor));
        actors[0] = Some(PhysicalActor::new(
            1, save.stats().attributes(0, &data).unwrap(), Resources { hp: 10, qi: 0, mp: 0 },
        ));
        actors[5].as_mut().unwrap().role_id = Some(7302);
        actors[10].as_mut().unwrap().role_id = Some(7378);
        let mut b = BattleState::new(actors, Opening::PartyReady, 1, 0);
        b.apply_hp(5, -10000, 0);
        assert!(b.normalize_resources()[5]);
        assert_eq!(b.special_turn(10, 3), Some(5));
        assert!(b.actor(5).unwrap().death_credit.is_none());
        assert!(!b.take_deaths()[5]);
        let escape = BattleSettlement::prepare_escape(&b, &save, &data, true).unwrap();
        assert_eq!(escape.report().money_gained, 0);
        assert_eq!(escape.report().pending_experience[0], 0);
        for slot in [5, 10] {
            b.apply_hp(slot, -10000, -1);
        }
        b.normalize_resources();
        let win = BattleSettlement::prepare(&b, &save, &data, BattleOutcome::Victory, true).unwrap();
        assert_eq!(win.report().pending_experience[0], 40);
        assert_eq!(win.report().money_gained, 6);
        assert_eq!(win.report().items, [(42, 1), (42, 1)]);
    }

    #[test]
    fn bishan_attacks_can_deal_zero_without_evasion_at_defense_31() {
        for (id, attack, speed, normal_attack) in [(7302, 28, 3, 924), (7303, 32, 3, 923)] {
            let mut jing_tian = actor();
            jing_tian.attributes.defense = 31;
            let mut enemy = actor();
            enemy.role_id = Some(id);
            enemy.attributes.attack = attack;
            enemy.attributes.speed = speed;
            enemy.normal_attack = normal_attack;
            enemy.reduced_pattern = normal_attack == 923;
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(jing_tian);
            actors[5] = Some(enemy);
            let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
            let report = battle.resolve_physical(5, 0).unwrap();
            assert!(!report.evaded, "{id}");
            assert_eq!(report.hp_change, 0, "{id}");
            assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 10000, "{id}");
        }
    }

    #[test]
    fn ordinary_enemy_hit_applies_retail_water_poison_without_poisoning_immune_targets() {
        for immune in [false, true] {
            let mut party = actor();
            party.poison_immune = immune;
            let mut enemy = actor();
            enemy.attributes.luck = 200;
            enemy.normal_attack = 901;
            enemy.normal_attack_poison = Some([false, false, true, false, false]);
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(party);
            actors[5] = Some(enemy);
            let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
            let report = battle.resolve_physical(5, 0).unwrap();
            assert_eq!(report.outcome, AttackOutcome::Hit);
            assert!(report.hp_change < 0);
            let poison = &battle.actor(0).unwrap().poison;
            assert_eq!(poison.active[2], !immune);
            assert_eq!(poison.remaining[2], if immune { 0 } else { 5 });
        }
    }

    #[test]
    fn drain_912_uses_post_hit_qi_and_credits_before_equipment_discounts() {
        // PC slot 10, attack replaced on 717. Victim and source may
        // observe different amounts because their caps apply independently.
        for (start, discount, source, invulnerable, net, received) in [
            ((1, 4), (0., 0.), (0, 0), false, (-1, -4), (9, 4)),
            ((99, 100), (0., 0.), (99, 99), false, (-9, -10), (1, 1)),
            ((50, 50), (0., 0.), (100, 100), false, (-2, -10), (0, 0)),
            ((50, 50), (50., 25.), (0, 0), false, (3, -8), (10, 10)),
            ((50, 50), (0., 0.), (0, 0), true, (-2, -10), (10, 0)),
        ] {
            let mut b = special_hit_fixture(912, 0);
            let hero = &mut b.actors[0].as_mut().unwrap().vitals;
            (hero.current.qi, hero.current.mp) = start;
            (hero.qi_discount_percent, hero.mp_discount_percent) = discount;
            let enemy = &mut b.actors[10].as_mut().unwrap().vitals;
            (enemy.current.qi, enemy.current.mp) = source;
            enemy.invulnerable = invulnerable;
            let hit = b.resolve_physical(10, 0).unwrap();
            assert_eq!((hit.qi_change, hit.mp_change), net);
            let after = b.actor(10).unwrap().vitals.current;
            assert_eq!((after.qi - source.0, after.mp - source.1), received);
            assert_eq!((b.rng.draws(), b.rng.state()), (6, 773_150_046));
        }
    }

    fn special_hit_fixture(attack: u32, seed: u32) -> BattleState {
        let mut actors = std::array::from_fn(|_| None);
        let mut hero = actor();
        hero.attributes.defense = 100;
        hero.attributes.speed = 8;
        hero.attributes.luck = 1;
        hero.vitals.current = Resources { hp: 10000, qi: 50, mp: 50 };
        actors[0] = Some(hero);
        let mut enemy = actor();
        enemy.level = 5;
        enemy.attributes.attack = 470;
        enemy.attributes.speed = 2;
        enemy.attributes.luck = 200;
        enemy.normal_attack = attack;
        actors[10] = Some(enemy);
        BattleState::new(actors, Opening::PartyReady, seed, 0)
    }

    #[test]
    fn attack_913_preserves_the_wallet_and_only_draws_for_a_positive_span() {
        for money in [i32::MIN, -200, -100, -99, 0, 99, 100, 199, 200, 300, 999999, i32::MAX] {
            let mut b = special_hit_fixture(913, 0);
            b.money = money;
            let hit = b.resolve_physical(10, 0).unwrap();
            assert_eq!(hit.hp_change, -537);
            assert_eq!(b.money(), money);
            assert!(hit.theft.is_none() && hit.stack_loss.is_none());
            let expected = if money <= -100 { (7, 548_247_209) } else { (6, 773_150_046) };
            assert_eq!((b.rng.draws(), b.rng.state()), expected);
        }
    }

    #[test]
    fn attack_914_recounts_after_each_hit_and_stops_drawing_when_empty() {
        use crate::openpal3::{loaders::stats::test_data_with_combat_items, states::inventory::InventoryState};
        use fileformats::pal3::gdb::ItemDefinition;
        let mut herb = ItemDefinition { id: 6201, category: 1, ..Default::default() };
        herb.amounts[0] = 100;
        let data = test_data_with_combat_items(&[], &[], &[herb]);
        let mut bag = InventoryState::default();
        bag.add_stack(42, 7);
        bag.add_stack(6201, 8);
        let mut b = special_hit_fixture(914, 2);
        b.item_bag.load(&bag, &data);
        for expected in [
            Some(StackLoss { index: 0, id: 42, count: 7 }),
            Some(StackLoss { index: 0, id: 6201, count: 8 }),
            None,
        ] {
            let hit = b.resolve_physical(10, 0).unwrap();
            assert_eq!(hit.stack_loss, expected);
        }
        assert_eq!((b.rng.draws(), b.rng.state()), (20, 1_898_022_774));
    }

    #[test]
    fn special_hits_skip_misses_reflection_and_failed_effect_rolls() {
        for attack in [912, 915] {
            for (seed, reflect, draws, gain) in [(1, false, 4, 0), (0, true, 4, 0), (0, false, 6, 8)] {
                let mut b = special_hit_fixture(attack, seed);
                b.actors[0].as_mut().unwrap().reflect = reflect;
                b.actors[10].as_mut().unwrap().attributes.luck = 12;
                let hit = b.resolve_physical(10, 0).unwrap();
                assert_eq!((hit.reflected, hit.qi_change, hit.mp_change), (reflect, gain, 0));
                assert_eq!(b.rng.draws(), draws);
                assert_eq!(b.actor(0).unwrap().poison, PoisonState::default());
            }
        }
    }

    #[test]
    fn random_poison_915_checks_immunity_and_existing_poison_after_lethal_cleanup() {
        for immune in [false, true] {
            for lethal in [false, true] {
                let mut b = special_hit_fixture(915, 0);
                let hero = b.actors[0].as_mut().unwrap();
                hero.poison_immune = immune;
                if !immune {
                    hero.poison.set(2, true, false, false);
                    hero.poison.remaining[2] = 1;
                }
                let before = hero.poison.clone();
                if lethal {
                    hero.vitals.current.hp = 1;
                }
                b.resolve_physical(10, 0).unwrap();
                let hero = b.actor(0).unwrap();
                if lethal {
                    assert!(!hero.poison_immune && hero.poison.active[0]);
                    assert_eq!((hero.poison.delay[0], hero.poison.remaining[0]), (3, 5));
                    assert_eq!((b.rng.draws(), b.rng.state()), (7, 548_247_209));
                } else {
                    assert_eq!(hero.poison, before);
                    assert_eq!((b.rng.draws(), b.rng.state()), (6, 773_150_046));
                }
            }
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; retail 7398 definition"]
    fn shipped_7398_attack_915_replays_five_poison_clocks() {
        use super::super::setup::BattleSetup;
        use crate::openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState};
        use common::store_ext::StoreExt2;

        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let db = vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb").unwrap();
        let ini = vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini").unwrap();
        let data = StatsData::load(&db, &ini).unwrap();
        let state = PersistentState::new("OpenPAL3".into());
        let setup = BattleSetup::new(
            state.party(), state.stats(), &data, [None, None, None, None, None, Some(7398)],
            Opening::Normal, CombatRng::new(1), 0,
        ).unwrap();
        let enemy = setup.battle.actor(10).unwrap();
        assert_eq!(enemy.normal_attack, 915);
        for (seed, index, hp, ticks) in [
            (27, 0, 9766, [9766, 9766, 9766, 2266, 0]),
            (21, 1, 9765, [9765, 9765, 9765, 4765, 0]),
            (33, 2, 9768, [4884, 2442, 1221, 611, 306]),
            (124, 3, 9753, [9253, 8753, 8253, 7753, 7253]),
            (15, 4, 9704, [9504, 9204, 8754, 8079, 7067]),
        ] {
            let mut b = special_hit_fixture(915, seed);
            b.actors[10] = Some(enemy.clone());
            let hit = b.resolve_physical(10, 0).unwrap();
            assert_eq!((hit.hp_change, hit.qi_change), (hp - 10000, 6));
            assert!(b.actor(0).unwrap().poison.active[index]);
            for expected in ticks {
                b.process_turn_effects(0).unwrap();
                assert_eq!(b.actor(0).unwrap().vitals.current.hp, expected, "seed {seed}");
            }
            assert_eq!(b.rng.draws(), 7);
        }
    }

    #[test]
    fn initial_stat_pairs_stack_across_attributes_and_reject_unhandled_conditions() {
        let mut flags = [false; 23];
        for condition in [6, 7, 8, 11, 12] {
            flags[condition - 1] = true;
        }
        let mut unit = actor();
        unit.attributes.attack = 10;
        unit.attributes.defense = 14;
        unit.attributes.luck = 6;
        unit.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        let effective = unit.effective_attributes();
        // The later attack reduction wins. Round the adjustment to even.
        assert_eq!((effective.attack, effective.defense), (8, 18));
        assert_eq!((effective.luck, effective.speed), (4, 4));
        assert_eq!(unit.attributes.attack, 10);
        for condition in [1, 5, 14, 20, 23] {
            let mut mixed = flags;
            mixed[condition - 1] = true;
            assert!(TurnEffects::from_initial(&mixed).is_none());
        }
    }

    #[test]
    fn stat_expiry_keeps_charge_progress_and_lethal_cleanup_clears_effects() {
        let mut flags = [false; 23];
        flags[5] = true;
        flags[12] = true;
        let mut unit = actor();
        unit.attributes.speed = 22;
        unit.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        let mut actors = std::array::from_fn(|_| None);
        actors[5] = Some(unit.clone());
        actors[6] = Some(unit);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        battle.timeline.set_progress(5, 3456, 4321, true);
        for _ in 0..4 {
            battle.process_turn_effects(5).unwrap();
        }
        let meter = battle.timeline.meter(5).unwrap();
        assert_eq!((meter.ready_rate, meter.action_rate), (100, 100));
        battle.process_turn_effects(5).unwrap();
        let meter = battle.timeline.meter(5).unwrap();
        assert_eq!((meter.ready_rate, meter.action_rate), (130, 130));
        assert_eq!((meter.ready, meter.action, meter.preparing), (3456, 4321, true));
        battle.apply_hp(6, -10000, 0);
        for slot in [5, 6] {
            let unit = battle.actor(slot).unwrap();
            assert_eq!(unit.effective_attributes(), unit.attributes);
        }
    }

    #[test]
    fn sealed_zhonglou_bypasses_the_spell_filter_only_for_the_priority_order() {
        use fileformats::pal3::gdb::MagicDefinition;
        let data = crate::openpal3::loaders::stats::test_data_with_magic(&[MagicDefinition {
            id: 7709, kind: 2, target_mode: 4, base_effect: -360, mp_cost: 80,
            prerequisite: -1, ..Default::default()
        }]);
        let profile = EnemyAiProfile { role_id: 739, spells: [0, 0, 0, 7709], uses_items: false };
        for mp in [499, 500] {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(actor());
            actors[1] = Some(actor());
            let mut boss = actor();
            boss.role_id = Some(739);
            boss.vitals.maximum.mp = 500;
            boss.vitals.current.mp = mp;
            actors[10] = Some(boss);
            let mut battle = BattleState::new(actors, Opening::EnemiesReady, 7, 0);
            battle.apply_control(10, TimedStatus::Silenced);
            let action = battle.choose_enemy_offensive_action(10, &profile, [true; 11], &data);
            let expected = if mp == 500 {
                EnemyAction::Spell { spell_id: 7709, target: None }
            } else {
                EnemyAction::Physical { target: 0 }
            };
            assert_eq!(action, Ok(Some(expected)));
            assert_eq!(battle.rng().draws(), if mp == 500 { 0 } else { 2 });
        }
    }

    #[test]
    fn auto_party_orders_match_native_counts_and_resource_changes() {
        use super::super::automatic::{Order, choose};
        let (magic, data) = control_spells();
        for (attack, learned, expected) in [
            (910, false, [250, 4, 2, 0, 0, 0, 0, 0, 0]),
            (910, true, [220, 4, 2, 6, 4, 2, 11, 5, 2]),
            (911, false, [0, 95, 161, 0, 0, 0, 0, 0, 0]),
            (911, true, [0, 95, 161, 0, 0, 0, 0, 0, 0]),
        ] {
            let mut counts = [0; 9];
            for seed in 0..256 {
                let mut b = control_fixture(attack, seed);
                let control = b.actor(0).unwrap().automatic_control().unwrap();
                let order = choose(&b.actors, 0, control, [true; 11], &mut b.rng, &magic, &data, &b.item_bag, |_| learned);
                match order {
                    None => counts[0] += 1,
                    Some(Order::Attack(target)) => {
                        assert!(matches!(target, 1 | 10));
                        counts[if target == 1 { 1 } else { 2 }] += 1;
                        assert_eq!(b.resolve_physical(0, 1), Err(AttackError::InvalidTarget));
                        let hits = b.resolve_physical_batch(0, target, true, 1, [true; 11], || true).unwrap();
                        if seed == 0 {
                            assert_eq!(hits[0].hp_change, -846);
                            assert_eq!(b.rng.state(), 773150046);
                        }
                    }
                    Some(Order::Cast { id, targets: SpellTargets::Single(target), .. }) => {
                        let base = if id == 301 { 3 } else { 6 };
                        counts[base + if target == 10 { 2 } else { target }] += 1;
                        let report = b.resolve_party_spell_packet(
                            0, data.magic(id).unwrap(), SpellTargets::Single(target), [true; 11], true,
                        ).unwrap();
                        if id == 4205 {
                            assert_eq!(report.qi_change, -25);
                            if target < 5 {
                                assert_eq!(report.targets[0].hp_change, -10000);
                                assert_eq!(b.actor(target).unwrap().death_credit.unwrap().source, 0);
                                assert!(b.take_deaths()[target]);
                            }
                        } else {
                            assert_eq!(report.mp_change, -4);
                            if seed == 64 {
                                assert_eq!(report.targets[0].hp_change, -70);
                            }
                            if target == 10 {
                                assert!(report.targets.is_empty());
                            }
                        }
                    }
                    _ => panic!("only single-target spells in this fixture"),
                }
            }
            assert_eq!(counts, expected);
        }
    }

    #[test]
    fn auto_party_order_survives_a_cure_but_manual_friendly_fire_stays_blocked() {
        use super::super::commands::{AttackMarkers, BattleCommands};
        let (magic, data) = control_spells();
        let mut commands = BattleCommands::new(control_fixture(911, 1));
        assert!(!commands.ready_actors().any(|i| i == 0));
        assert!(commands.queue_attack(0, 1).is_err());
        assert!(commands.queue_attack(0, 10).is_err());
        assert!(commands.queue_defend(0).is_err());
        let id = commands.queue_automatic_party_order(0, [true; 11], &magic, &data, |_| true)
            .unwrap().unwrap();
        commands.advance_to(0.).unwrap();
        assert_eq!(commands.melee_presentation_slots(id), Ok((0, 1)));
        commands.battle_mut_for_test().apply_recovery(0, RecoveryEffect {
            clear_control: [false, false, false, false, false, true],
            ..Default::default()
        });
        let hits = commands.hit_frame(id, AttackMarkers::NATIVE.primary).unwrap();
        assert_eq!(hits[0].recipient, Some(1));
        assert!(hits[0].hp_change < 0 && hits[0].hp_change > -600);
        commands.complete(id).unwrap();
        assert!(commands.queue_attack(1, 0).is_err());
    }

    #[test]
    fn auto_party_last_member_skill_can_end_the_battle_once() {
        use super::super::{
            casting::{SpellAnimationSignals, SpellTiming},
            commands::{BattleCommands, CommandEvent},
            lifecycle::{BattleOutcome, BattleTerminal, TerminalPhase, TerminalSignals},
        };
        let (magic, data) = control_spells();
        let mut b = control_fixture(910, 121);
        b.apply_hp(1, -10000, 10);
        b.normalize_resources();
        b.take_deaths();
        let mut commands = BattleCommands::new(b);
        let id = commands.queue_automatic_party_order(0, [true; 11], &magic, &data, |_| true)
            .unwrap().unwrap();
        assert_eq!(commands.spell_action(id), Ok((0, 4205)));
        let events = commands.advance_to(0.).unwrap();
        assert!(matches!(events.last(), Some(CommandEvent::SpellReady { .. })));
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.qi, 100);
        commands.start_spell_presentation(id, SpellTiming {
            first_visual: 0., second_visual: 0.5, effect: 1.,
        }).unwrap();
        let signals = SpellAnimationSignals { group_valid: true, actor_idle: true, aborted: false };
        let effect = commands.advance_spell_presentation(id, 1., signals, [true; 11], &data)
            .unwrap().effect.unwrap();
        assert_eq!((effect.targets[0].target, effect.targets[0].hp_change, effect.qi_change), (0, -10000, -25));
        assert_eq!(commands.battle().actor(0).unwrap().death_credit.unwrap().source, 0);
        assert!(commands.take_deaths()[0]);
        assert!(!commands.take_deaths()[0]);
        commands.complete(id).unwrap();
        assert!(commands.normalize_resources()[0]);
        let mut terminal = BattleTerminal::new(Default::default());
        let mut signals = TerminalSignals {
            rounds: 0, blocking_hit_group: true, victory_group_active: false, active_presentations: 1,
        };
        assert_eq!(terminal.select(commands.battle(), signals), None);
        signals.blocking_hit_group = false;
        assert_eq!(terminal.select(commands.battle(), signals), Some(TerminalPhase::Defeat));
        assert_eq!(terminal.finish(signals), None);
        signals.active_presentations = 0;
        assert_eq!(terminal.finish(signals), Some(BattleOutcome::Defeat));
        assert_eq!(terminal.finish(signals), None);
    }

    #[test]
    fn auto_party_new_control_cancels_a_preparing_spell_without_cost() {
        use super::super::commands::{BattleCommands, CommandEvent, SpellCancelReason};
        let (magic, data) = control_spells();
        let mut commands = BattleCommands::new(control_fixture(910, 16));
        let id = commands.queue_automatic_party_order(0, [true; 11], &magic, &data, |_| true)
            .unwrap().unwrap();
        assert_eq!(commands.spell_action(id), Ok((0, 301)));
        commands.advance_to(0.).unwrap();
        assert!(commands.battle().timeline.meter(0).unwrap().preparing);
        let profile = EnemyAiProfile { role_id: 7380, spells: [260, 209, 0, 0], uses_items: false };
        let mask = SpellTargets::Group(std::array::from_fn(|i| i < 2));
        let report = commands.battle_mut_for_test().resolve_enemy_spell(
            10, &profile, 260, mask, [true; 11], &status_spells(),
        ).unwrap();
        assert_eq!(report.targets.len(), 2);
        assert_eq!(report.mp_change, -20);
        assert_eq!(commands.battle().actor(0).unwrap().status(), Some(TimedStatus::Berserk));
        assert_eq!(commands.advance_to(0.).unwrap(), [CommandEvent::SpellCancelled {
            id, reason: SpellCancelReason::Interrupted,
        }]);
        assert_eq!(commands.battle().actor(0).unwrap().vitals.current.mp, 500);
        assert!(!commands.battle().timeline.meter(0).unwrap().held());
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; original party and enemy definitions"]
    fn shipped_auto_party_area_choices_and_enemy_attacks() {
        use super::super::{automatic::{Order, choose}, setup::BattleSetup};
        use crate::openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState};
        use common::store_ext::StoreExt2;

        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let db = vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb").unwrap();
        let ini = vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini").unwrap();
        let data = StatsData::load(&db, &ini).unwrap();
        let state = PersistentState::new("OpenPAL3".into());
        for (id, attack) in [(7359, 910), (7360, 911), (703, 916), (7337, 916), (7411, 910)] {
            let mut enemies = [None; 6];
            enemies[5] = Some(id);
            let setup = BattleSetup::new(
                state.party(), state.stats(), &data, enemies, Opening::Normal, CombatRng::new(1), 0,
            ).unwrap();
            let actor = setup.battle.actor(10).unwrap();
            assert_eq!(actor.normal_attack, attack);
            assert!(actor.supports_enemy_normal_attack());
        }
        let mut magic = crate::openpal3::states::magic::MagicState::default();
        assert!(magic.learn(0, 304, &data));
        assert!(magic.learn(0, 4106, &data));
        for (seed, expected, draws) in [(16, 4106, 1026), (18, 304, 1025)] {
            let mut b = control_fixture(910, seed);
            let control = b.actor(0).unwrap().automatic_control().unwrap();
            let result = choose(&b.actors, 0, control, [true; 11], &mut b.rng, &magic, &data, &b.item_bag, |_| true);
            let Some(Order::Cast { id, targets: SpellTargets::Group(mask), .. }) = result else {
                panic!("missing group spell {expected}: {result:?}");
            };
            assert_eq!(id, expected);
            assert_eq!(mask, std::array::from_fn(|i| i == 10));
            assert_eq!(b.rng.draws(), draws);
        }
    }

    fn control_fixture(id: u32, seed: u32) -> BattleState {
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 1, 10] {
            let mut unit = actor();
            unit.attributes.attack = 500;
            unit.attributes.defense = 100;
            unit.attributes.speed = 8;
            unit.attributes.luck = 1;
            unit.vitals.current.qi = 100;
            unit.vitals.maximum.mp = 500;
            unit.vitals.current.mp = 500;
            if slot == 10 {
                unit.vitals.maximum.hp = 8000;
                unit.vitals.current.hp = 8000;
                unit.turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
            }
            actors[slot] = Some(unit);
        }
        let mut battle = BattleState::new(actors, Opening::PartyReady, seed, 0);
        battle.formation_slots[0] = Some(3);
        battle.apply_control(0, TimedStatus::from_attack(id).unwrap());
        battle
    }

    fn control_spells() -> (
        crate::openpal3::states::magic::MagicState,
        crate::openpal3::loaders::stats::StatsData,
    ) {
        use fileformats::pal3::gdb::MagicDefinition;
        let definitions = [(301, 2, -25, 4, 0), (4205, 0, -600, 0, 25)].map(
            |(id, kind, base_effect, mp_cost, qi_cost)| {
                let mut spell = MagicDefinition {
                    id, kind, base_effect, target_mode: 3, mp_cost, qi_cost, prerequisite: -1,
                    usable_by: [true; 5], ..Default::default()
                };
                spell.resource_amounts[0] = base_effect;
                spell.elements[2] = id == 301;
                spell
            },
        );
        let data = crate::openpal3::loaders::stats::test_data_with_magic(&definitions);
        let mut magic = crate::openpal3::states::magic::MagicState::default();
        assert!(magic.learn(0, 4205, &data));
        (magic, data)
    }

    #[test]
    fn confused_item_selection_stops_at_the_first_manual_slot_before_any_debit() {
        use super::super::commands::{BattleCommands, CommandEvent, TurnGates};
        use crate::openpal3::{loaders::stats::test_data_with_combat_items, states::{inventory::InventoryState, magic::MagicState}};
        use fileformats::pal3::gdb::ItemDefinition;

        let mut dart = ItemDefinition { id: 6101, category: 2, use_scope: 3, ..Default::default() };
        dart.amounts[0] = -40;
        let data = test_data_with_combat_items(&[], &[], &[dart]);
        let mut bag = InventoryState::default();
        bag.add_stack(6101, 1);
        let magic = MagicState::default();
        let gates = TurnGates { actor_idle: [true; 11], ui_open: false, external_mode_allows_turns: true };
        for (manual, draws) in [(0, 1), (1, 1028), (2, 2055)] {
            let mut actors = control_fixture(910, 46).actors;
            actors[0] = actors[1].clone();
            actors[2] = actors[1].clone();
            let mut b = BattleState::new(actors, Opening::PartyReady, 46, 0);
            for slot in 0..3 {
                if slot != manual {
                    b.apply_control(slot, TimedStatus::Confused);
                }
            }
            b.item_bag.load(&bag, &data);
            let mut commands = BattleCommands::new(b);
            let mut queued = vec![];
            commands.accept_turns_in_order(gates, |commands, slot| {
                if commands.stop_for_manual_prompt(slot) {
                    return Ok(false);
                }
                let id = commands.queue_automatic_party_order(slot, [true; 11], &magic, &data, |_| true)?.unwrap();
                assert_eq!(commands.spell_action(id), Ok((slot, 6101)));
                queued.push(slot);
                Ok(true)
            }).unwrap();
            assert_eq!(queued, (0..manual).collect::<Vec<_>>());
            assert_eq!(commands.battle().rng.draws(), draws);
            assert_eq!(commands.first_manual([true; 11]), Some(manual));
            assert_eq!(commands.battle().item_bag.attack_item(&data, false, 0, 10000), Some(6101));
            let events = commands.advance_to(0.).unwrap();
            assert_eq!(events.iter().filter(|e| matches!(e, CommandEvent::SpellReady { .. })).count(), manual);
            assert_eq!(events.iter().filter(|e| matches!(e, CommandEvent::AttackItemSpent {
                source: 0, item_id: 6101
            })).count(), usize::from(manual > 0));
            assert!(commands.advance_to(0.).unwrap().is_empty());
        }
    }

    #[test]
    fn pending_pearl_hit_survives_attack_914_and_manual_medicine_in_either_order() {
        use super::super::{
            casting::{SpellAnimationSignals, SpellTiming},
            commands::{BattleCommands, CommandEvent},
        };
        use crate::openpal3::{
            loaders::stats::test_data_with_combat_items,
            states::{magic::MagicState, persistent_state::PersistentState},
        };
        use fileformats::pal3::gdb::ItemDefinition;
        let mut pearl = ItemDefinition { id: 6121, category: 2, use_scope: 4, ..Default::default() };
        pearl.amounts[0] = -2000;
        let mut herb = ItemDefinition { id: 6201, category: 1, ..Default::default() };
        herb.amounts[0] = 100;
        let data = test_data_with_combat_items(&[], &[], &[pearl, herb]);
        for (use_before, use_after) in [(true, false), (false, true), (false, false)] {
            let mut state = PersistentState::new("OpenPAL3".into());
            assert!(state.add_item(6121, 1, &data));
            assert!(state.add_item(6201, 1, &data));
            assert!(state.spend_attack_item(6121) && state.spend_attack_item(6121));
            let mut b = control_fixture(910, 788);
            b.item_bag.load(state.inventory(), &data);
            let mut commands = BattleCommands::new(b);
            let id = commands.queue_automatic_party_order(
                0, [true; 11], &MagicState::default(), &data, |_| true,
            ).unwrap().unwrap();
            let events = commands.advance_to(0.).unwrap();
            assert!(events.contains(&CommandEvent::AttackItemSpent { source: 0, item_id: 6121 }));
            assert!(state.spend_attack_item(6121));
            commands.start_spell_presentation(id, SpellTiming {
                first_visual: 0., second_visual: 0., effect: 0.,
            }).unwrap();
            let signals = SpellAnimationSignals { group_valid: true, actor_idle: true, aborted: false };
            let step = commands.advance_cast_with_visual(id, 0., signals, [true; 11], &data, |start| start).unwrap();
            assert!(step.effect.is_none());
            if use_before {
                commands.consume_recovery_stack(6201);
                state.consume_battle_item(6201);
            }
            let b = commands.battle_mut_for_test();
            let draws = b.rng.draws();
            let loss = b.item_bag.take(&mut b.rng);
            assert_eq!(b.rng.draws() - draws, u32::from(!use_before));
            assert_eq!(loss, (!use_before).then_some(StackLoss { index: 0, id: 6121, count: 1 }));
            if let Some(loss) = loss {
                assert!(state.lose_battle_stack(loss));
            }
            if use_after {
                commands.consume_recovery_stack(6201);
                state.consume_battle_item(6201);
            }
            let hit = commands.advance_cast_with_visual(id, 0.1, signals, [true; 11], &data, |_| false).unwrap();
            assert_eq!(hit.effect.unwrap().targets[0].hp_change, -2000);
            assert_eq!(commands.battle().actor(10).unwrap().vitals.current.hp, 6000);
            assert_eq!(state.inventory().pearl_uses.remaining(6121), Some(0));
            assert_eq!(state.inventory().quantity(6121), i32::from(use_before));
            assert_eq!(state.inventory().quantity(6201), i32::from(!use_before && !use_after));
        }
    }

    #[test]
    fn confused_area_item_uses_mean_hp_but_keeps_disabled_slots_in_the_target_mask() {
        use super::super::automatic::Order;
        use crate::openpal3::{
            loaders::stats::test_data_with_combat_items,
            states::{inventory::InventoryState, magic::MagicState},
        };
        use fileformats::pal3::gdb::ItemDefinition;
        let mut bag = InventoryState::default();
        let items = [(6105, -30), (6110, -400), (6111, -600), (6123, -1200)].map(|(id, hp)| {
            bag.add_stack(id, 1);
            let mut item = ItemDefinition { id, category: 2, use_scope: 4, ..Default::default() };
            item.amounts[0] = hp;
            item
        });
        let data = test_data_with_combat_items(&[], &[], &items);
        for (hp, enabled, expected) in [(1500, true, 6123), (0, true, 6105), (0, false, 6110)] {
            let mut b = control_fixture(910, 133);
            b.actors[10].as_mut().unwrap().vitals.current.hp = 400;
            let mut other = b.actor(10).unwrap().clone();
            other.vitals.current.hp = hp;
            other.vitals.enabled = enabled;
            b.actors[5] = Some(other);
            b.item_bag.load(&bag, &data);
            let order = b.party_order(0, [true; 11], &MagicState::default(), &data, |_| true);
            let Some(Order::Throw { id, targets: SpellTargets::Group(mask) }) = order else {
                panic!("expected group item, got {order:?}");
            };
            assert_eq!(id, expected);
            assert_eq!(mask, std::array::from_fn(|i| i == 5 || i == 10));
            assert_eq!(b.rng.draws(), 1026);
        }
    }

    #[test]
    fn attack_items_keep_the_captured_target_and_apply_poison_before_hp_cleanup() {
        use fileformats::pal3::gdb::ItemDefinition;
        let mut dart = ItemDefinition { id: 6103, ..Default::default() };
        dart.conditions[4] = 1;
        dart.amounts[0] = -20;
        let mut b = control_fixture(910, 1);
        let victim = SpellTargets::Single(1);
        let miss = b.resolve_attack_item(0, &dart, victim, [false; 11]);
        assert!(miss.targets[0].missed);
        assert_eq!(b.actor(1).unwrap().vitals.current.hp, 10000);
        assert!(!b.actor(1).unwrap().poison.active[4]);
        b.actors[1].as_mut().unwrap().vitals.current.hp = 10;
        let hit = b.resolve_attack_item(0, &dart, victim, [true; 11]);
        assert_eq!(hit.targets[0].hp_change, -10);
        assert!(!b.actor(1).unwrap().poison.active[4]);
        // Same tick, still enabled: the second hit repeats lethal cleanup.
        b.resolve_attack_item(0, &dart, victim, [true; 11]);
        assert!(!b.actor(1).unwrap().poison.active[4]);
        // Next tick, disabled: the HP path stops after the poison write.
        assert!(b.normalize_resources()[1]);
        let late = b.resolve_attack_item(0, &dart, victim, [true; 11]);
        assert_eq!(late.targets[0].hp_change, 0);
        assert!(b.actor(1).unwrap().poison.active[4]);
        assert_eq!(b.actor(10).unwrap().vitals.current.hp, 8000);
        assert_eq!(b.rng.draws(), 0);
    }

    #[test]
    fn poison_pearl_skips_immune_or_poisoned_slots_and_restarts_charge_through_magic_barrier() {
        use fileformats::pal3::gdb::ItemDefinition;
        let mut pearl = ItemDefinition { id: 6125, use_kind: 1, ..Default::default() };
        pearl.amounts[0] = -1800;
        let mut b = control_fixture(910, 1);
        b.actors[10].as_mut().unwrap().poison_immune = true;
        b.set_defending(10, true);
        b.timeline.set_progress(10, 0, 900, true);
        let mask = SpellTargets::Group(std::array::from_fn(|i| i == 10));
        let hit = b.resolve_attack_item(0, &pearl, mask, [false; 11]);
        assert_eq!(hit.targets[0].hp_change, -900);
        assert!(hit.targets[0].charge_restarted);
        let meter = b.timeline.meter(10).unwrap();
        assert!(meter.preparing && meter.action == 0);
        assert_eq!(b.rng.draws(), 0);
        b.actors[10].as_mut().unwrap().poison_immune = false;
        for expected in [true, false] {
            let hit = b.resolve_attack_item(0, &pearl, mask, [true; 11]);
            assert_eq!(hit.targets[0].poison_changed, expected);
            assert_eq!(b.rng.draws(), 1);
            assert!(b.actor(10).unwrap().poison.active[1]);
        }
    }

    #[test]
    fn auto_party_retries_without_spending_ready_turns() {
        use super::super::automatic::Order;
        let (magic, data) = control_spells();
        let mut battle = control_fixture(910, 0);
        for draws in [1025, 2050, 3075, 4100] {
            assert!(battle.party_order(0, [true; 11], &magic, &data, |_| true).is_none());
            assert_eq!(battle.rng.draws(), draws);
            assert_eq!(battle.timeline.meter(0).unwrap().ready, READY_THRESHOLD);
            assert_eq!(battle.actor(0).unwrap().turn_effects.status, Some((TimedStatus::Confused, 32767)));
        }
        assert!(matches!(
            battle.party_order(0, [true; 11], &magic, &data, |_| true),
            Some(Order::Attack(10))
        ));
        assert_eq!(battle.rng.draws(), 5126);
    }

    #[test]
    fn auto_party_control_interrupts_preparation_and_can_be_cured() {
        for (attack, label) in [(910, "乱"), (916, "乱"), (911, "狂"), (917, "狂")] {
            let mut battle = control_fixture(attack, 0);
            battle.timeline.set_progress(0, 0, 900, true);
            battle.apply_control(0, TimedStatus::from_attack(attack).unwrap());
            let meter = battle.timeline.meter(0).unwrap();
            assert!(!meter.preparing && meter.action == 0);
            assert_eq!(battle.actor(0).unwrap().control_label(), Some(label));
            battle.apply_hp(0, -10, 10);
            assert_eq!(battle.actor(0).unwrap().control_label(), Some(label));
            let remedy = RecoveryEffect {
                amounts: [0; 3],
                clear_control: std::array::from_fn(|i| i == if label == "乱" { 4 } else { 5 }),
                ..Default::default()
            };
            assert!(battle.can_receive_recovery(0, remedy));
            battle.apply_recovery(0, remedy);
            assert!(battle.actor(0).unwrap().automatic_control().is_none());
        }
    }

    #[test]

    fn zhonglou_replaces_the_entire_slot_only_after_a_real_lethal_hit() {
        let mut actors = std::array::from_fn(|_| None);
        let mut first = actor();
        first.role_id = Some(738);
        first.vitals.maximum.hp = 20000;
        first.vitals.current.hp = 100;
        first.vitals.current.mp = 7;
        actors[10] = Some(first);
        let mut second = actor();
        second.role_id = Some(739);
        second.attributes.speed = 6;
        second.vitals.maximum.hp = 35000;
        second.vitals.maximum.mp = 500;
        second.vitals.current = second.vitals.maximum;
        let mut battle = BattleState::new(actors, Opening::EnemiesReady, 1, 50);
        battle.zhonglou_second_form = Some(Box::new((second, AttackPattern::Single)));
        battle.apply_control(10, TimedStatus::Silenced);
        battle.timeline.set_progress(10, 8801, 730, true);
        battle.timeline.hold_actor(10, true);
        battle.set_must_fail(true);
        battle.apply_hp(10, -1099, 2);
        let first = battle.actor(10).unwrap();
        assert_eq!(first.role_id, Some(738));
        assert_eq!(first.vitals.current.hp, 20000);
        assert!(first.silenced() && battle.timeline.meter(10).unwrap().held());
        battle.set_must_fail(false);
        battle.apply_hp(10, -19900, 2);
        assert_eq!(battle.actor(10).unwrap().role_id, Some(738));
        assert_eq!(battle.apply_hp(10, -1099, 2), -100);
        let next = battle.actor(10).unwrap();
        assert_eq!(next.role_id, Some(739));
        assert_eq!((next.vitals.current.hp, next.vitals.current.mp), (35000, 500));
        assert!(!next.silenced() && next.death_credit.is_none());
        assert!(!battle.take_deaths()[10]);
        let meter = battle.timeline.meter(10).unwrap();
        assert_eq!((meter.ready, meter.action, meter.ready_crossings), (0, 0, 0));
        assert_eq!((meter.ready_rate, meter.action_rate), (50, 50));
        assert!(!meter.held() && !meter.preparing);
        assert_eq!(battle.apply_hp(10, -35001, 1), -35000);
        assert!(battle.take_deaths()[10]);
        assert_eq!(battle.actor(10).unwrap().death_credit.unwrap().source, 1);
    }

    #[test]
    fn mogu_column_shares_the_critical_roll_but_seals_each_target_separately() {
        let mut actors = std::array::from_fn(|_| None);
        let mut positions = [None; ACTOR_SLOTS];
        for (slot, position) in [3, 5, 1, 2, 4].into_iter().enumerate() {
            let mut hero = actor();
            hero.attributes.defense = 100;
            hero.attributes.speed = 8;
            hero.attributes.luck = 1;
            actors[slot] = Some(hero);
            positions[slot] = Some(position);
        }
        let mut boss = actor();
        boss.role_id = Some(717);
        boss.level = 5;
        boss.normal_attack = 928;
        boss.reduced_pattern = true;
        boss.attributes.attack = 470;
        boss.attributes.speed = 2;
        boss.attributes.luck = 12;
        actors[10] = Some(boss);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 2_415_085_369, 0);
        let mut patterns = [AttackPattern::Single; ACTOR_SLOTS];
        patterns[10] = AttackPattern::Column;
        battle.set_formation(positions, patterns);
        for (terrain, expected) in [vec![0, 4], vec![3, 4], vec![4], vec![0, 4], vec![3, 4]]
            .into_iter().enumerate()
        {
            battle.set_arena_element(terrain);
            assert_eq!(battle.attack_targets(10, 4), expected);
            assert_eq!(battle.position_element(0), Some(2));
        }
        battle.set_arena_element(0);
        let hits = battle.resolve_physical_batch(10, 4, false, 1, [true; ACTOR_SLOTS], || true).unwrap();
        assert_eq!(hits.iter().map(|h| (h.target, h.hp_change)).collect::<Vec<_>>(), [(0, -259), (4, -294)]);
        assert_eq!(hits[0].critical, hits[1].critical);
        assert_eq!((battle.rng.draws(), battle.rng.state()), (15, 745_157_950));
        assert!(!battle.actor(0).unwrap().item_sealed());
        assert_eq!(battle.actor(4).unwrap().turn_effects.status, Some((TimedStatus::ItemSealed, 32767)));
        battle.process_turn_effects(4).unwrap();
        assert_eq!(battle.actor(4).unwrap().turn_effects.status, Some((TimedStatus::ItemSealed, 32766)));
        battle.apply_hp(4, -10, 10);
        assert!(battle.actor(4).unwrap().item_sealed());
        battle.apply_hp(4, -10000, 10);
        assert!(!battle.actor(4).unwrap().item_sealed());
    }

    #[test]
    fn m24_attack_929_is_single_target_and_keeps_the_effect_roll() {
        // 732 in M24, slot 10. The first seed reaches case 30, the
        // second misses. Both leave the adjacent party member untouched.
        for (seed, hp, draws, end) in [
            (1_161_830_751, -681, 6, 1_083_876_581),
            (3_668_339_987, 0, 4, 1_194_365_895),
        ] {
            let mut actors = std::array::from_fn(|_| None);
            for slot in [0, 1] {
                let mut hero = actor();
                hero.attributes.defense = 100;
                hero.attributes.speed = 8;
                hero.attributes.luck = 1;
                actors[slot] = Some(hero);
            }
            let mut boss = actor();
            boss.role_id = Some(732);
            boss.level = 14;
            boss.normal_attack = 929;
            boss.attributes.attack = 700;
            boss.attributes.speed = 1;
            boss.attributes.luck = 13;
            actors[10] = Some(boss);
            let mut battle = BattleState::new(actors, Opening::PartyReady, seed, 0);
            let hits = battle.resolve_physical_batch(10, 0, false, 1, [true; ACTOR_SLOTS], || true).unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!((hits[0].target, hits[0].hp_change), (0, hp));
            let target = battle.actor(0).unwrap();
            assert_eq!(target.turn_effects, TurnEffects::default());
            assert!(!target.poison.active.contains(&true));
            assert_eq!(battle.actor(1).unwrap().vitals.current.hp, 10000);
            assert_eq!((battle.rng.draws(), battle.rng.state()), (draws, end));
        }
    }

    #[test]
    fn control_on_lethal_hit_is_new_and_automatic_attacks_are_supported() {
        let mut hero = actor();
        hero.vitals.current.hp = 1;
        let mut enemy = actor();
        enemy.normal_attack = 928;
        enemy.attributes.luck = 200;
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(hero);
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        assert_eq!(battle.resolve_physical(5, 0).unwrap().hp_change, -1);
        assert!(battle.normalize_resources()[0]);
        assert!(battle.actor(0).unwrap().item_sealed());
        for id in [910, 911, 916, 917] {
            let mut enemy = actor();
            enemy.normal_attack = id;
            assert!(enemy.supports_enemy_normal_attack());
        }
    }

    #[test]
    fn control_replaces_barrier_and_only_sleep_breaks_on_damage() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        battle.actors[0].as_mut().unwrap().turn_effects.status = Some((TimedStatus::MagicBarrier, 4));
        battle.timeline.set_progress(0, 0, 901, true);
        battle.apply_control(0, TimedStatus::ItemSealed);
        assert!(!battle.actor(0).unwrap().has_magic_barrier());
        assert_eq!(battle.timeline.meter(0).unwrap().action, 901);
        battle.apply_control(0, TimedStatus::Asleep);
        assert_eq!(battle.actor(0).unwrap().turn_effects.status, Some((TimedStatus::Asleep, 8)));
        assert!(!battle.timeline.meter(0).unwrap().preparing);
        battle.apply_hp(0, -1, 10);
        assert!(!battle.actor(0).unwrap().cannot_act());
        battle.apply_control(0, TimedStatus::Immobilized);
        battle.apply_hp(0, -1, 10);
        assert!(battle.actor(0).unwrap().cannot_act());
    }

    #[test]
    fn attack_skill_uses_signed_variance_through_magic_barrier() {
        use fileformats::pal3::gdb::MagicDefinition;

        let mut flags = [false; 23];
        flags[21] = true;
        let mut enemy = actor();
        enemy.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        let mut caster = actor();
        caster.vitals.current.qi = 100;
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(caster);
        actors[10] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 2_654_435_761, 0);
        let mut skill = MagicDefinition {
            id: 4205,
            kind: 0,
            target_mode: 3,
            qi_cost: 25,
            prerequisite: -1,
            ..Default::default()
        };
        skill.resource_amounts[0] = -600;
        let report = battle
            .resolve_party_spell_packet(0, &skill, SpellTargets::Single(10), [true; ACTOR_SLOTS], false)
            .unwrap();
        assert_eq!(report.targets[0].hp_change, -562);
        assert_eq!((report.qi_change, report.mp_change), (-25, 0));
        assert_eq!(battle.rng.draws(), 2);
    }

    #[test]
    fn barriers_expire_separately_from_attributes_and_magic_still_costs_mp() {
        use fileformats::pal3::gdb::MagicDefinition;

        let mut flags = [false; 23];
        flags[7] = true;
        flags[20] = true;
        let mut physical = actor();
        physical.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        flags[21] = true;
        let mut magic = actor();
        magic.turn_effects = TurnEffects::from_initial(&flags).unwrap();
        assert!(!magic.has_physical_barrier());
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(physical);
        actors[6] = Some(magic);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 0);
        assert_eq!(battle.resolve_physical(0, 5).unwrap().outcome, AttackOutcome::Blocked);
        let mut spell = MagicDefinition {
            kind: 2,
            target_mode: 3,
            mp_cost: 4,
            prerequisite: -1,
            ..Default::default()
        };
        spell.resource_amounts[0] = -25;
        let cast = |battle: &mut BattleState, spell: &MagicDefinition, targets| {
            battle.resolve_party_spell_packet(0, spell, targets, [true; ACTOR_SLOTS], false).unwrap()
        };
        let before = battle.rng;
        let blocked = cast(&mut battle, &spell, SpellTargets::Single(6));
        assert!(blocked.targets.is_empty());
        assert_eq!(blocked.mp_change, -4);
        assert_eq!(battle.rng, before);
        spell.target_mode = 4;
        let group = SpellTargets::Group(std::array::from_fn(|i| matches!(i, 5 | 6)));
        let mixed = cast(&mut battle, &spell, group);
        assert_eq!(mixed.targets.len(), 1);
        assert_eq!(mixed.targets[0].target, 5);
        assert!(mixed.targets[0].hp_change < 0);
        assert_eq!(mixed.mp_change, -4);
        spell.kind = 0;
        assert_eq!(cast(&mut battle, &spell, group).targets.len(), 2);
        for turn in 1..=4 {
            for slot in [5, 6] {
                battle.process_turn_effects(slot).unwrap();
            }
            assert_eq!(battle.actor(5).unwrap().has_physical_barrier(), turn < 4);
            assert_eq!(battle.actor(6).unwrap().has_magic_barrier(), turn < 4);
        }
        assert_eq!(battle.actor(6).unwrap().effective_attributes().defense, 38);
        spell.kind = 2;
        assert_eq!(cast(&mut battle, &spell, group).targets.len(), 2);
    }

    #[test]
    fn lethal_normal_hit_can_apply_poison_after_death_cleanup() {
        let mut party = actor();
        party.vitals.current.hp = 1;
        let mut enemy = actor();
        enemy.attributes.luck = 200;
        enemy.normal_attack = 901;
        enemy.normal_attack_poison = Some([false, false, true, false, false]);
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(party);
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        battle.set_poison(0, 0, true).unwrap();
        assert_eq!(battle.resolve_physical(5, 0).unwrap().hp_change, -1);
        assert!(battle.normalize_resources()[0]);
        let defeated = battle.actor(0).unwrap();
        assert!(!defeated.vitals.enabled);
        assert_eq!(defeated.poison.active, [false, false, true, false, false]);
        assert_eq!(defeated.poison.remaining, [0, 0, 5, 0, 0]);
    }

    #[test]
    fn invalid_and_unsupported_actions_leave_everything_unchanged() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        let mut enemy = actor();
        enemy.normal_attack = 901;
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 200);
        let rng = *battle.rng();
        assert_eq!(
            battle.resolve_physical(11, 0),
            Err(AttackError::InvalidActor)
        );
        assert_eq!(
            battle.resolve_physical(0, 1),
            Err(AttackError::InvalidTarget)
        );
        assert_eq!(
            battle.resolve_physical(5, 0),
            Err(AttackError::UnsupportedOnHitEffect)
        );
        assert_eq!(*battle.rng(), rng);
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 10000);
        assert_eq!(battle.money(), 200);
    }

    #[test]
    fn must_fail_restores_only_the_final_enemy_slot_before_lethal_cleanup() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        for slot in [9, 10] {
            let mut enemy = actor();
            enemy.vitals.current.hp = 1;
            enemy.vitals.defending = slot == 10;
            actors[slot] = Some(enemy);
        }
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        battle.set_must_fail(true);
        battle.set_poison(10, 0, true).unwrap();
        assert_eq!(battle.resolve_physical(0, 10).unwrap().hp_change, 9999);
        assert_eq!(battle.actor(10).unwrap().vitals.current.hp, 10000);
        assert!(battle.actor(10).unwrap().vitals.defending);
        assert!(battle.actor(10).unwrap().poison.active[0]);
        assert_eq!(battle.resolve_physical(0, 9).unwrap().hp_change, -1);
        assert_eq!(battle.actor(9).unwrap().vitals.current.hp, 0);
    }

    #[test]
    fn death_credit_tracks_reflection_and_completed_hp_mutations_not_disabled_clears() {
        let mut actors = std::array::from_fn(|_| None);
        let mut party = actor();
        party.reflect = true;
        actors[0] = Some(party);
        let mut enemy = actor();
        enemy.vitals.current.hp = 1;
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        battle.timeline_mut().advance_to(1.0, [true; ACTOR_SLOTS]);
        assert!(battle.resolve_physical(5, 0).unwrap().reflected);
        assert_eq!(battle.take_deaths(), std::array::from_fn(|slot| slot == 5));
        assert_eq!(
            battle.actor(5).unwrap().death_credit,
            Some(DeathCredit {
                source: 0,
                time: 1.0
            })
        );
        battle.set_poison(5, 0, true).unwrap();
        battle.timeline_mut().advance_to(2.0, [true; ACTOR_SLOTS]);
        battle.apply_hp(5, 0, -1);
        assert!(battle.take_deaths()[5]);
        assert_eq!(
            battle.actor(5).unwrap().death_credit,
            Some(DeathCredit {
                source: -1,
                time: 2.0
            })
        );
        assert!(
            !battle
                .actor(5)
                .unwrap()
                .poison
                .active
                .iter()
                .any(|&value| value)
        );
        assert!(battle.normalize_resources()[5]);
        battle.set_poison(5, 0, true).unwrap();
        battle.apply_hp(5, 0, 0);
        assert_eq!(battle.take_deaths(), [false; ACTOR_SLOTS]);
        assert_eq!(
            battle.actor(5).unwrap().death_credit,
            Some(DeathCredit {
                source: -1,
                time: 2.0
            })
        );
        assert!(battle.actor(5).unwrap().poison.active[0]);
    }

    #[test]
    fn resource_update_disables_zero_hp_without_removing_or_reviving_actors() {
        let mut actors = std::array::from_fn(|_| None);
        let mut enemy = actor();
        enemy.vitals.current = Resources {
            hp: -1,
            qi: -1,
            mp: 20000,
        };
        enemy.death_credit = Some(DeathCredit {
            source: 0,
            time: 1.0,
        });
        actors[5] = Some(enemy);
        let mut disabled = actor();
        disabled.vitals.enabled = false;
        disabled.vitals.removed = true;
        actors[10] = Some(disabled);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        assert_eq!(
            battle.normalize_resources(),
            std::array::from_fn(|slot| slot == 5)
        );
        let enemy = battle.actor(5).unwrap();
        assert_eq!(
            (
                enemy.vitals.current.hp,
                enemy.vitals.current.qi,
                enemy.vitals.current.mp
            ),
            (0, 0, 20000)
        );
        assert!(!enemy.vitals.removed);
        assert_eq!(
            enemy.death_credit,
            Some(DeathCredit {
                source: 0,
                time: 1.0
            })
        );
        assert!(!battle.actor(10).unwrap().vitals.enabled);
        assert!(battle.actor(10).unwrap().vitals.removed);
        assert_eq!(battle.normalize_resources(), [false; ACTOR_SLOTS]);
        assert_eq!(battle.take_deaths(), [false; ACTOR_SLOTS]);
    }

    #[test]
    #[ignore = "requires PAL3_DEATH_ALPHA_ORACLE from the original executable"]
    fn fatal_presentation_requests_match_original_hp_mutations() {
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_DEATH_ALPHA_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in oracle["mutations"].as_array().unwrap() {
            let slot = case["source"].as_u64().unwrap() as usize;
            let mut actor = PhysicalActor::new(
                1,
                Attributes {
                    hp: 100,
                    ..Default::default()
                },
                Resources {
                    hp: case["hp"].as_i64().unwrap() as i32,
                    ..Default::default()
                },
            );
            actor.vitals.enabled = case["enabled"].as_bool().unwrap();
            actor.vitals.removed = case["removed"].as_bool().unwrap();
            actor.vitals.invulnerable = case["invulnerable"].as_bool().unwrap();
            let mut actors = std::array::from_fn(|_| None);
            actors[slot] = Some(actor);
            let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
            battle.apply_hp(slot, case["delta"].as_i64().unwrap() as i32, -1);
            assert_eq!(
                battle.actor(slot).unwrap().vitals.current.hp,
                case["hp_after"].as_i64().unwrap() as i32,
                "{case}"
            );
            let reset = !case["requests"].as_array().unwrap().is_empty();
            assert_eq!(
                battle.take_deaths(),
                std::array::from_fn(|index| index == slot && reset),
                "{case}"
            );
            assert_eq!(battle.take_deaths(), [false; ACTOR_SLOTS]);
        }
    }

    #[test]
    #[ignore = "requires PAL3_DEATH_UPDATE_ORACLE"]
    fn resource_update_matches_original_zero_hp_normalization() {
        use serde::Deserialize;

        #[derive(Deserialize)]
        struct Snapshot {
            current: [i32; 3],
            enabled: bool,
            removed: bool,
        }
        #[derive(Deserialize)]
        struct Case {
            slot: usize,
            current: [i32; 3],
            enabled: bool,
            removed: bool,
            result: Snapshot,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_DEATH_UPDATE_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for case in oracle.cases {
            let mut actors = std::array::from_fn(|_| None);
            let mut actor = actor();
            actor.vitals.maximum = Resources {
                hp: 100,
                qi: 100,
                mp: 100,
            };
            actor.vitals.current = Resources {
                hp: case.current[0],
                qi: case.current[1],
                mp: case.current[2],
            };
            actor.vitals.enabled = case.enabled;
            actor.vitals.removed = case.removed;
            actors[case.slot] = Some(actor);
            let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
            assert_eq!(
                battle.normalize_resources(),
                std::array::from_fn(|slot| {
                    slot == case.slot && case.enabled && !case.result.enabled
                })
            );
            let actor = battle.actor(case.slot).unwrap();
            assert_eq!(
                [
                    actor.vitals.current.hp,
                    actor.vitals.current.qi,
                    actor.vitals.current.mp
                ],
                case.result.current
            );
            assert_eq!(actor.vitals.enabled, case.result.enabled);
            assert_eq!(actor.vitals.removed, case.result.removed);
            assert_eq!(battle.normalize_resources(), [false; ACTOR_SLOTS]);
        }
    }

    #[test]
    fn hits_cancel_preparation_and_lethal_damage_resets_the_meter() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        let mut enemy = actor();
        enemy.vitals.current.hp = 1;
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 200);
        battle.timeline_mut().begin_action(5, 35);
        let report = battle.resolve_physical(0, 5).unwrap();
        assert_eq!(report.outcome, AttackOutcome::Hit);
        assert_eq!(report.hp_change, -1);
        assert_eq!(battle.actor(5).unwrap().vitals.current.hp, 0);
        let meter = battle.timeline().meter(5).unwrap();
        assert_eq!((meter.ready, meter.action, meter.preparing), (0, 0, false));
    }

    #[test]
    fn physical_charge_recoil_requires_damage_before_cast_completion() {
        for (progress, invulnerable, interrupted) in [
            (3590, false, true),
            (3590, true, false),
            (READY_THRESHOLD, false, false),
        ] {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(actor());
            let mut enemy = actor();
            enemy.vitals.invulnerable = invulnerable;
            actors[5] = Some(enemy);
            let mut battle = BattleState::new(actors, Opening::Normal, 1, 200);
            battle.timeline_mut().set_progress(5, 0, progress, true);
            let hit = battle.resolve_physical(0, 5).unwrap();
            assert_eq!(hit.charge_interrupted, interrupted);
            let meter = battle.timeline().meter(5).unwrap();
            let expected = if interrupted { (5750, 0, false) } else { (0, progress, true) };
            assert_eq!((meter.ready, meter.action, meter.preparing), expected);
        }
    }

    #[test]
    fn reflection_redirects_damage_without_interrupting_or_charging_the_defender() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        let mut enemy = actor();
        enemy.reflect = true;
        actors[5] = Some(enemy);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 200);
        battle.timeline_mut().begin_action(5, 35);
        let report = battle.resolve_physical(0, 5).unwrap();
        assert_eq!(report.outcome, AttackOutcome::Hit);
        assert!(report.reflected && report.hp_change < 0);
        assert_eq!(report.recipient, Some(0));
        assert_eq!(battle.actor(5).unwrap().vitals.current.hp, 10000);
        assert_eq!(battle.actor(5).unwrap().vitals.current.qi, 0);
        assert!(battle.timeline().meter(5).unwrap().preparing);
    }

    #[test]
    fn ordinary_on_hit_rng_uses_the_victim_not_other_party_members() {
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor());
        actors[5] = Some(actor());
        let mut baseline = BattleState::new(actors.clone(), Opening::Normal, 0, 200);
        let mut other = actor();
        other.level = 40;
        other.attributes.luck = 0;
        actors[1] = Some(other);
        let mut expanded = BattleState::new(actors, Opening::Normal, 0, 200);
        baseline.rng = CombatRng::new(0);
        expanded.rng = CombatRng::new(0);
        assert_eq!(
            baseline.resolve_physical(5, 0).unwrap(),
            expanded.resolve_physical(5, 0).unwrap()
        );
        assert_eq!(baseline.rng(), expanded.rng());
    }

    #[test]
    fn unsupported_equipment_on_either_participant_rejects_before_damage_or_rng() {
        for guarded in [0, 5] {
            let mut actors = std::array::from_fn(|_| None);
            actors[0] = Some(actor());
            actors[5] = Some(actor());
            actors[guarded].as_mut().unwrap().unsupported_equipment = true;
            let mut battle = BattleState::new(actors, Opening::PartyReady, 6, 200);
            let before = *battle.rng();
            assert_eq!(
                battle.resolve_physical(0, 5),
                Err(AttackError::UnsupportedEquipment)
            );
            assert_eq!(
                battle.resolve_physical(5, 0),
                Err(AttackError::UnsupportedEquipment)
            );
            assert_eq!(*battle.rng(), before);
            assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 10000);
            assert_eq!(battle.actor(5).unwrap().vitals.current.hp, 10000);
        }
    }

    #[test]
    fn unsupported_weapon_proc_blocks_its_owner_attack_not_incoming_damage() {
        let mut actors = std::array::from_fn(|_| None);
        let mut party = actor();
        party.unsupported_weapon_on_hit = true;
        actors[0] = Some(party);
        actors[5] = Some(actor());
        let mut battle = BattleState::new(actors, Opening::PartyReady, 6, 200);
        let before = *battle.rng();
        assert_eq!(
            battle.resolve_physical(0, 5),
            Err(AttackError::UnsupportedOnHitEffect)
        );
        assert_eq!(*battle.rng(), before);
        assert!(battle.resolve_physical(5, 0).unwrap().hp_change < 0);
    }

    #[test]
    #[ignore = "requires PAL3_ATTACK_ORACLE"]
    fn full_original_physical_actions_match_resources_meter_effects_and_rng() {
        compare_native_attacks("PAL3_ATTACK_ORACLE", "cases");
    }

    #[test]
    #[ignore = "requires PAL3_THEFT_ORACLE"]
    fn full_original_theft_attacks_match_pools_publications_and_rng() {
        compare_native_attacks("PAL3_THEFT_ORACLE", "attacks");
    }

    fn compare_native_attacks(environment: &str, collection: &str) {
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct ActorInput {
            level: i32,
            hp: i32,
            qi: i32,
            attack: i32,
            defense: i32,
            speed: i32,
            luck: i32,
            normal_attack: u32,
            qi_gain: i32,
            divisor: i32,
            reduced: bool,
            defending: bool,
            cannot_evade: bool,
            double_damage: bool,
            reflect: bool,
            barrier: bool,
            invulnerable: bool,
            removed: bool,
            money_shield: bool,
            counter: bool,
            critical_bonus: f32,
            elements: [u32; 5],
            enabled: bool,
            preparing: bool,
            #[serde(default)]
            weapon_on_hit_unsupported: bool,
        }
        #[derive(Deserialize)]
        struct Input {
            source: usize,
            target: usize,
            actors: [Option<ActorInput>; ACTOR_SLOTS],
            seed: u32,
            money: i32,
            #[serde(default)]
            chance: i32,
            #[serde(default)]
            pool: [i32; 3],
        }
        #[derive(Deserialize)]
        struct ActorResult {
            hp: i32,
            qi: i32,
            defending: bool,
            preparing: bool,
            ready: i32,
            action: i32,
        }
        #[derive(Deserialize)]
        struct ResultState {
            actors: [Option<ActorResult>; ACTOR_SLOTS],
            money: i32,
            seed: u32,
            draws: u32,
            critical: bool,
            evaded: bool,
            reflected: bool,
            missed: bool,
            blocked: bool,
            #[serde(default)]
            pool: [i32; 3],
            #[serde(default)]
            grants: Vec<(u32, i32)>,
            #[serde(default)]
            theft_called: bool,
        }
        #[derive(Deserialize)]
        struct Case {
            input: Input,
            result: ResultState,
        }
        let oracle: serde_json::Value =
            serde_json::from_slice(&std::fs::read(std::env::var(environment).unwrap()).unwrap())
                .unwrap();
        let cases: Vec<Case> = serde_json::from_value(oracle[collection].clone()).unwrap();
        assert!(!cases.is_empty());
        for (index, case) in cases.iter().enumerate() {
            let mut actors = std::array::from_fn(|slot| {
                case.input.actors[slot].as_ref().map(|a| {
                    let mut result = actor();
                    result.level = a.level;
                    result.attributes.attack = a.attack;
                    result.attributes.defense = a.defense;
                    result.attributes.speed = a.speed;
                    result.attributes.luck = a.luck;
                    result.vitals.current.hp = a.hp;
                    result.vitals.current.qi = a.qi;
                    result.normal_attack = a.normal_attack;
                    result.qi_gain = a.qi_gain;
                    result.hit_divisor = a.divisor;
                    result.reduced_pattern = a.reduced;
                    result.vitals.defending = a.defending;
                    result.cannot_evade = a.cannot_evade;
                    result.double_damage = a.double_damage;
                    result.reflect = a.reflect;
                    result.turn_effects.status = a.barrier.then_some((TimedStatus::PhysicalBarrier, 4));
                    result.vitals.invulnerable = a.invulnerable;
                    result.vitals.removed = a.removed;
                    result.vitals.money_shield = a.money_shield;
                    result.counter = a.counter;
                    result.critical_bonus_percent = a.critical_bonus;
                    result.element_table = a.elements;
                    result.vitals.enabled = a.enabled;
                    result.unsupported_weapon_on_hit = a.weapon_on_hit_unsupported;
                    result
                })
            });
            actors[case.input.source]
                .as_mut()
                .unwrap()
                .steal_chance_percent = case.input.chance;
            let [money, item_id, item_count] = case.input.pool;
            actors[case.input.target].as_mut().unwrap().steal_pool = StealPool {
                money,
                item_id: item_id as u32,
                item_count,
            };
            let mut battle =
                BattleState::new(actors, Opening::Normal, case.input.seed, case.input.money);
            // The native action fixtures start after meter/weapon initialization.
            battle.rng = CombatRng::new(case.input.seed);
            for (slot, actor) in case.input.actors.iter().enumerate() {
                if let Some(actor) = actor {
                    battle.timeline.set_progress(
                        slot,
                        1000,
                        if actor.preparing { 500 } else { 0 },
                        actor.preparing,
                    );
                }
            }
            let report = battle
                .resolve_physical(case.input.source, case.input.target)
                .unwrap();
            assert_eq!(
                (
                    report.critical,
                    report.evaded,
                    report.reflected,
                    report.outcome == AttackOutcome::Miss,
                    report.outcome == AttackOutcome::Blocked
                ),
                (
                    case.result.critical,
                    case.result.evaded,
                    case.result.reflected,
                    case.result.missed,
                    case.result.blocked
                ),
                "rolls case {index}"
            );
            assert_eq!(
                (battle.money(), battle.rng().state(), battle.rng().draws()),
                (case.result.money, case.result.seed, case.result.draws),
                "RNG/money case {index}"
            );
            let pool = battle.actor(case.input.target).unwrap().steal_pool;
            assert_eq!(
                [pool.money, pool.item_id as i32, pool.item_count],
                case.result.pool,
                "loot pool {index}"
            );
            assert_eq!(
                report.theft.is_some(),
                case.result.theft_called,
                "theft call {index}"
            );
            assert_eq!(
                report
                    .theft
                    .and_then(|theft| theft.item)
                    .into_iter()
                    .collect::<Vec<_>>(),
                case.result.grants,
                "theft publication {index}"
            );
            for (slot, expected) in case.result.actors.iter().enumerate() {
                if let Some(expected) = expected {
                    let actual = battle.actor(slot).unwrap();
                    let meter = battle.timeline().meter(slot).unwrap();
                    assert_eq!(
                        (
                            actual.vitals.current.hp,
                            actual.vitals.current.qi,
                            actual.vitals.defending,
                            meter.preparing,
                            meter.ready,
                            meter.action
                        ),
                        (
                            expected.hp,
                            expected.qi,
                            expected.defending,
                            expected.preparing,
                            expected.ready,
                            expected.action
                        ),
                        "actor case {index}, slot {slot}"
                    );
                }
            }
        }
        eprintln!("Compared {} full native physical actions", cases.len());
    }
}
