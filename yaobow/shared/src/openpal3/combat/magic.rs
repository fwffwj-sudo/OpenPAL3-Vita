use fileformats::pal3::gdb::MagicDefinition;

use super::{CombatRng, native_integer, timeline::ACTOR_SLOTS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellTargets {
    Single(usize),
    Group([bool; ACTOR_SLOTS]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellError {
    InvalidActor,
    InvalidTarget,
    UnknownSpell,
    UnknownRole,
    NotOwned,
    Silenced,
    InsufficientMp,
    UnsupportedKind,
    UnsupportedResources,
    UnsupportedConditions,
    UnsupportedPrerequisite,
    UnsupportedEquipment,
    UnsupportedBoss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpellTargetReport {
    pub target: usize,
    pub missed: bool,
    pub hp_change: i32,
    pub hp_delta: i32,
    pub poison_changed: bool,
    pub status_applied: Option<SpellStatus>,
    pub charge_restarted: bool,
}

/// 0x4f2fd5 returns -abs(before-after) for a nonpositive packet.
/// A must-fail refill can increase HP and still interrupt preparation.
pub(super) fn hp_return_negative(change: i32, delta: i32) -> bool {
    delta <= 0 && change != 0
}

impl SpellTargetReport {
    pub(super) fn hp_return_negative(&self) -> bool {
        hp_return_negative(self.hp_change, self.hp_delta)
    }

    pub(super) fn triggers_impact(&self) -> bool {
        !self.missed && self.hp_change < 0 && self.status_applied != Some(SpellStatus::InstantDeath)
    }
}

/// Pure status packets. Mixed damage and conditions need separate support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SpellStatus {
    // 244 writes four conditions and has no single native condition number.
    AllAttributesUp = 0,
    AttackUp = 6,
    AttackDown = 7,
    DefenseUp = 8,
    DefenseDown = 9,
    LuckUp = 10,
    LuckDown = 11,
    SpeedUp = 12,
    SpeedDown = 13,
    Silenced = 15,
    ItemSealed = 16,
    Asleep = 17,
    Confused = 18,
    Berserk = 19,
    Mirror = 20,
    PhysicalBarrier = 21,
    MagicBarrier = 22,
    Hidden = 23,
    InstantDeath = 25,
    // Multi-condition cures have no single native condition number.
    ClearControl = 253,
    ClearMind = 254,
    Cleanse = 255,
}

impl SpellStatus {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::AllAttributesUp => "武防运速升",
            Self::AttackUp => "武升",
            Self::AttackDown => "武降",
            Self::DefenseUp => "防升",
            Self::DefenseDown => "防降",
            Self::LuckUp => "运升",
            Self::LuckDown => "运降",
            Self::SpeedUp => "速升",
            Self::SpeedDown => "速降",
            Self::Silenced => "封",
            Self::ItemSealed => "禁",
            Self::Asleep => "眠",
            Self::Confused => "乱",
            Self::Berserk => "狂",
            Self::Mirror => "水镜",
            Self::PhysicalBarrier => "雷壁",
            Self::MagicBarrier => "雷界",
            Self::Hidden => "火隐",
            Self::InstantDeath => "夺魂",
            Self::ClearControl => "解定封禁眠乱狂",
            Self::ClearMind => "解眠乱狂",
            Self::Cleanse => "解定封禁",
        }
    }

    pub(super) fn from_magic(spell: &MagicDefinition) -> Option<Self> {
        let effect = match (spell.id, spell.kind, spell.target_mode) {
            // Mode 3 packets are executable, but neither 0x4f5070 (kind 2)
            // nor 0x4f5330 (friendly targets) proposes them.
            (205, 1, 3) => Self::LuckDown,
            (214, 1, 3) => Self::AttackDown,
            (222, 1, 3) => Self::SpeedDown,
            (238, 1, 3) => Self::DefenseDown,
            (250, 1, 3) => Self::Silenced,
            (257, 1, 4) => Self::ItemSealed,
            (259, 1, 3) if spell.mp_cost == 20 => Self::InstantDeath,
            // 255 is a zero-damage offensive candidate. 256/260 are
            // explicit group orders outside the ordinary AI selectors.
            (255, 2, 3) => Self::Asleep,
            (256, 1, 4) => Self::Confused,
            (260, 1, 4) => Self::Berserk,
            // 7355 and 7374 carry 222 but select 221 and 223 respectively.
            (206, 1, 1) => Self::SpeedUp,
            (209, 3, 1) => Self::Cleanse,
            (213, 1, 1) => Self::Hidden,
            (218, 1, 1) => Self::AttackUp,
            (221, 1, 1) => Self::MagicBarrier,
            (223, 1, 1) => Self::PhysicalBarrier,
            (226, 3, 1) if spell.mp_cost == 8 => Self::ClearMind,
            (229, 1, 1) => Self::Mirror,
            (235, 1, 1) => Self::DefenseUp,
            (239, 1, 1) if spell.mp_cost == 4 => Self::LuckUp,
            (242, 3, 1) if spell.mp_cost == 16 => Self::ClearControl,
            (244, 1, 1) => Self::AllAttributesUp,
            _ => return None,
        };
        let mut conditions = [0; 25];
        if let Some(range) = effect.clears() {
            conditions[range].fill(2);
        } else if effect == Self::AllAttributesUp {
            for attribute in [Self::AttackUp, Self::DefenseUp, Self::LuckUp, Self::SpeedUp] {
                conditions[attribute as usize - 1] = 1;
            }
        } else {
            conditions[effect as usize - 1] = 1;
        }
        (spell.special_effect == 0 && spell.conditions == conditions
            && spell.resource_amounts == [0; 12]
            && spell.qi_cost == 0
            && spell.mp_cost >= 0
            && spell.prerequisite == -1)
            .then_some(effect)
    }

    // Zero-based offsets in the 25 condition requests.
    pub(super) fn clears(self) -> Option<std::ops::Range<usize>> {
        match self {
            Self::Cleanse => Some(13..16),
            Self::ClearMind => Some(16..19),
            Self::ClearControl => Some(13..19),
            _ => None,
        }
    }
}

pub(super) fn special_packet(spell: &MagicDefinition) -> bool {
    // 0x4f1fa0 ignores special byte 18. It must not enter the
    // resource drain path used by attack 912.
    matches!((spell.id, spell.kind, spell.target_mode, spell.special_effect),
        (258, 1, 3, 18) | (263, 1, 4, 25))
        && spell.mp_cost == 20 && spell.qi_cost == 0 && spell.prerequisite == -1
        && spell.conditions == [0; 25] && spell.resource_amounts == [0; 12]
}

pub(super) fn condition_packet(spell: &MagicDefinition) -> bool {
    SpellStatus::from_magic(spell).is_some() || poison_spell(spell) || special_packet(spell)
}

// 0x4fb6b0 uses wind, fire, water, thunder, earth. This order differs
// from 0x4f3d10, which draws the native poison index directly on contact.
pub(super) const POISON_SELECTOR: u32 = 7711;
pub(super) const POISON_CHOICES: [u32; 5] = [207, 215, 232, 224, 240];

pub(super) fn poison_spell(spell: &MagicDefinition) -> bool {
    if spell.kind != 2 || spell.target_mode != 3 || spell.qi_cost != 0
        || spell.prerequisite != -1 || spell.resource_amounts != [0; 12]
    {
        return false;
    }
    let mut conditions = [0; 25];
    let (special, cost) = match spell.id {
        254 => (1, 15),
        POISON_SELECTOR => (31, 20),
        id => {
            let Some(index) = [207, 224, 232, 215, 240].iter().position(|&v| v == id) else {
                return false;
            };
            conditions[index] = 1;
            (0, 20)
        }
    };
    spell.special_effect == special && spell.mp_cost == cost && spell.conditions == conditions
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SpellReport {
    pub targets: Vec<SpellTargetReport>,
    pub consumed_item: Option<u32>,
    pub stolen_item: Option<(u32, i32)>,
    /// 4101 reached 0x4f17c0. The item is also exposed in stolen_item for
    /// the existing bag publisher. Publish it only once.
    pub theft: Option<super::loot::TheftReport>,
    pub summons: Vec<(usize, u32)>,
    /// 0x4f90f0 requested the two 7312 effects, including a resisted self-hit.
    pub self_burst: bool,
    pub qi_change: i32,
    pub mp_change: i32,
    /// Final positions after all per-target invocations of 0x4f2390.
    pub party_formation: Option<[Option<u8>; 5]>,
}

pub(super) fn enemy_hp_recovery(spell: &MagicDefinition) -> bool {
    spell.kind == 3
        && matches!(spell.target_mode, 1 | 2)
        && spell.qi_cost == 0
        && spell.mp_cost >= 0
        && spell.resource_amounts[0] > 0
        && (spell.resource_modes[0] == 0
            || (
                spell.id,
                spell.target_mode,
                spell.resource_modes[0],
                spell.resource_amounts[0],
            ) == (241, 1, 1, 100))
        && spell.special_effect == 0
        && spell.resource_amounts[1..]
            .iter()
            .all(|&amount| amount == 0)
        && spell.conditions.iter().all(|&condition| condition == 0)
}

/// Party actions whose entire packet is the authored HP effect.
pub(super) fn party_hp_effect(spell: &MagicDefinition) -> Option<i32> {
    let hp = i32::from(spell.resource_amounts[0]);
    let supported = match spell.kind {
        2 => hp < 0 && matches!(spell.target_mode, 3 | 4),
        3 => hp > 0 && matches!(spell.target_mode, 1 | 2),
        0 => (hp > 0 && matches!(spell.target_mode, 1 | 2))
            || (hp < 0 && matches!(spell.target_mode, 3 | 4)),
        _ => false,
    };
    (supported
        && spell.prerequisite == -1
        && spell.qi_cost >= 0
        && spell.mp_cost >= 0
        && spell.resource_modes[0] == 0
        && spell.resource_amounts[1..].iter().all(|&amount| amount == 0)
        && spell.conditions.iter().all(|&condition| condition == 0))
        .then_some(hp)
}

/// Native 0x4f98b0 case 2, enemy caster branch. Enemy damage uses 0.1+0.05*Lv,
/// FTOL truncation before variance, then restores the base effect's sign.
/// The original enemy branch does not initialize its formation-element locals.
pub fn enemy_spell_delta(level: i32, amount: i16, rng: &mut CombatRng) -> i32 {
    let value = f64::from(amount) * (f64::from(0.1f32) + f64::from(level) * f64::from(0.05f32));
    let truncated =
        if value.is_finite() && (-9223372036854775808.0..9223372036854775808.0).contains(&value) {
            value.trunc() as i64 as i32
        } else {
            0
        };
    let magnitude = vary_spell_value(truncated.wrapping_abs(), rng);
    if amount <= 0 {
        magnitude.wrapping_neg()
    } else {
        magnitude
    }
}

/// 0x104 varies a signed value, whereas 0x105 varies the absolute magnitude.
pub(super) fn vary_spell_value(mut value: i32, rng: &mut CombatRng) -> i32 {
    let spread = native_integer((f64::from(value) * f64::from(0.1f32)) as f32).unsigned_abs();
    if spread != 0 {
        let offset = (rng.next_u15() % spread) as i32;
        value = if rng.next_u15() % 1024 >= 512 {
            value.wrapping_add(offset)
        } else {
            value.wrapping_sub(offset)
        };
    }
    value
}

/// GDB values use twentieths of the per-level coefficient for elemental damage.
pub(super) fn party_spell_delta(
    level: i32,
    amount: i32,
    elements: [bool; 5],
    position_element: Option<usize>,
    rng: &mut CombatRng,
) -> i32 {
    let value = i64::from(amount.unsigned_abs()) * (i64::from(level) + 20);
    let magnitude = value.abs() / 20;
    let mut magnitude = vary_spell_value(magnitude.min(i64::from(i32::MAX / 4)) as i32, rng);
    if let Some(element) = position_element {
        if elements[element] {
            magnitude = magnitude * 3 / 2;
        }
        if elements[[1, 3, 4, 2, 0][element]] {
            magnitude = (magnitude + 1) / 2;
        }
    }
    -magnitude
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{
            ai::EnemyAiProfile,
            battle::{BattleState, PhysicalActor},
            timeline::Opening,
        },
        loaders::stats::{StatsData, test_data_with_magic},
        states::stats::{Attributes, Resources},
    };

    #[test]
    fn elemental_damage_uses_caster_level_and_the_formation_multiplier() {
        let wind = [false, false, true, false, false];
        for seed in 0..32 {
            let mut rng = CombatRng::new(seed);
            let neutral = -party_spell_delta(4, -25, wind, None, &mut rng);
            let mut rng = CombatRng::new(seed);
            let matched = -party_spell_delta(4, -25, wind, Some(2), &mut rng);
            let mut rng = CombatRng::new(seed);
            let opposed = -party_spell_delta(4, -25, wind, Some(3), &mut rng);
            assert_eq!(matched, neutral * 3 / 2);
            assert_eq!(opposed, (neutral + 1) / 2);
            assert!((28..=32).contains(&neutral));
        }
    }

    #[test]
    fn enemy_group_heal_targets_its_own_side_and_spends_mp_once() {
        let mut spell = MagicDefinition {
            id: 228, kind: 3, target_mode: 2, mp_cost: 32,
            prerequisite: -1, ..MagicDefinition::default()
        };
        spell.resource_amounts[0] = 200;
        let data = test_data_with_magic(&[spell]);
        let profile = EnemyAiProfile { role_id: 7303, spells: [228, 0, 0, 0], uses_items: false };
        let mut actors = std::array::from_fn(|slot| [0, 5, 6].contains(&slot).then(|| actor(3)));
        for slot in [0, 5, 6] {
            actors[slot].as_mut().unwrap().vitals.current.hp = 9900;
        }
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        let targets = SpellTargets::Group(std::array::from_fn(|slot| matches!(slot, 5 | 6)));
        let report = battle.resolve_enemy_spell(5, &profile, 228, targets, [true; ACTOR_SLOTS], &data).unwrap();
        assert_eq!(report.targets.iter().map(|target| target.hp_change).collect::<Vec<_>>(), [50, 46]);
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 9900);
        assert_eq!(report.mp_change, -32);
    }
    use fileformats::pal3::gdb::MagicDefinition;

    fn actor(level: i32) -> PhysicalActor {
        PhysicalActor::new(
            level,
            Attributes {
                hp: 10000,
                qi: 100,
                mp: 100,
                speed: 3,
                ..Default::default()
            },
            Resources {
                hp: 10000,
                qi: 100,
                mp: 100,
            },
        )
    }

    fn definition(id: u32, mode: u8) -> MagicDefinition {
        let mut spell = MagicDefinition {
            id,
            kind: 2,
            target_mode: mode,
            mp_cost: 20,
            prerequisite: -1,
            base_effect: -25,
            ..Default::default()
        };
        spell.resource_amounts[0] = -25;
        spell
    }

    #[test]
    fn warm_mist_heals_living_enemy_allies_without_reviving_or_overflowing_hp() {
        let mut spell = definition(202, 1);
        spell.kind = 3;
        spell.mp_cost = 6;
        spell.resource_amounts[0] = 40;
        let data = test_data_with_magic(&[spell]);
        let profile = EnemyAiProfile {
            role_id: 7303,
            spells: [202, 0, 0, 0],
            uses_items: false,
        };
        let mut actors = std::array::from_fn(|_| None);
        for slot in [0, 5, 6] {
            actors[slot] = Some(actor(3));
        }
        actors[0].as_mut().unwrap().vitals.current.hp = 9970;
        actors[6].as_mut().unwrap().vitals.current.hp = 9995;
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        let draws_before_cast = battle.rng().draws();
        assert_eq!(
            battle.resolve_enemy_spell(
                5,
                &profile,
                202,
                SpellTargets::Single(0),
                [true; ACTOR_SLOTS],
                &data
            ),
            Err(SpellError::InvalidTarget)
        );
        let report = battle
            .resolve_enemy_spell(
                5,
                &profile,
                202,
                SpellTargets::Single(6),
                [true; ACTOR_SLOTS],
                &data,
            )
            .unwrap();
        assert_eq!(report.targets[0].hp_change, 5);
        assert_eq!(report.mp_change, -6);
        assert_eq!(battle.actor(6).unwrap().vitals.current.hp, 10000);
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 9970);
        assert_eq!(battle.rng().draws(), draws_before_cast + 2);
        // An already chosen recipient can be at full HP by the time the
        // command is issued. Native 0x4d9920 checks enabled, not missing HP.
        let full = battle
            .resolve_enemy_spell(
                5,
                &profile,
                202,
                SpellTargets::Single(6),
                [true; ACTOR_SLOTS],
                &data,
            )
            .unwrap();
        assert_eq!(full.targets[0].hp_change, 0);
        assert_eq!(battle.rng().draws(), draws_before_cast + 4);
        let moved = battle
            .resolve_enemy_spell(
                5,
                &profile,
                202,
                SpellTargets::Single(6),
                [false; ACTOR_SLOTS],
                &data,
            )
            .unwrap();
        assert!(moved.targets[0].missed);
        assert_eq!(battle.rng().draws(), draws_before_cast + 4);
        assert_eq!(battle.actor(5).unwrap().vitals.current.mp, 82);

        let mut actors = std::array::from_fn(|_| None);
        actors[5] = Some(actor(3));
        let mut fallen = actor(3);
        fallen.vitals.current.hp = 0;
        fallen.vitals.enabled = false;
        actors[6] = Some(fallen);
        let mut battle = BattleState::new(actors, Opening::Normal, 1, 0);
        let report = battle
            .resolve_enemy_spell_packet(
                5,
                &profile,
                202,
                SpellTargets::Single(6),
                [true; ACTOR_SLOTS],
                &data,
                false,
            )
            .unwrap();
        assert!(report.targets[0].missed);
        assert_eq!(battle.actor(6).unwrap().vitals.current.hp, 0);
    }

    #[test]
    fn moving_single_target_misses_but_spends_cost_once() {
        let data = test_data_with_magic(&[definition(208, 3)]);
        let profile = EnemyAiProfile {
            role_id: 7307,
            spells: [208, 0, 0, 0],
            uses_items: false,
        };
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor(20));
        actors[5] = Some(actor(20));
        let mut state = BattleState::new(actors, Opening::EnemiesReady, 6, 200);
        let before = *state.rng();
        let mut rest = [true; ACTOR_SLOTS];
        rest[0] = false;
        let report = state
            .resolve_enemy_spell(5, &profile, 208, SpellTargets::Single(0), rest, &data)
            .unwrap();
        assert!(report.targets[0].missed);
        assert_eq!(report.targets[0].hp_change, 0);
        assert_eq!(report.mp_change, -20);
        assert_eq!(*state.rng(), before);
        assert_eq!(state.actor(0).unwrap().vitals.current.hp, 10000);
    }

    #[test]
    fn unsupported_status_and_insufficient_raw_mp_reject_atomically() {
        let mut poison = definition(207, 3);
        poison.resource_amounts[0] = 0;
        poison.conditions[5] = 1;
        let data = test_data_with_magic(&[poison, definition(208, 3)]);
        let profile = EnemyAiProfile {
            role_id: 706,
            spells: [207, 208, 0, 0],
            uses_items: false,
        };
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(actor(20));
        let mut caster = actor(20);
        caster.vitals.current.mp = 19;
        caster.vitals.mp_discount_percent = 100.0;
        actors[5] = Some(caster);
        let mut state = BattleState::new(actors, Opening::EnemiesReady, 6, 200);
        let before = *state.rng();
        assert_eq!(
            state.resolve_enemy_spell(
                5,
                &profile,
                207,
                SpellTargets::Single(0),
                [true; ACTOR_SLOTS],
                &data
            ),
            Err(SpellError::UnsupportedConditions)
        );
        assert_eq!(
            state.resolve_enemy_spell(
                5,
                &profile,
                208,
                SpellTargets::Single(0),
                [true; ACTOR_SLOTS],
                &data
            ),
            Err(SpellError::InsufficientMp)
        );
        assert_eq!(*state.rng(), before);
        assert_eq!(state.actor(5).unwrap().vitals.current.mp, 19);
        assert_eq!(state.actor(0).unwrap().vitals.current.hp, 10000);
    }

    #[test]
    fn poison_spell_has_no_immediate_damage_but_real_accepted_turn_damage() {
        let mut spell = definition(207, 3);
        spell.base_effect = 0;
        spell.resource_amounts[0] = 0;
        spell.conditions[0] = 1;
        let data = test_data_with_magic(&[spell]);
        let profile = EnemyAiProfile {
            role_id: 706,
            spells: [207, 215, 0, 0],
            uses_items: false,
        };
        let mut target = actor(20);
        target.vitals.maximum.hp = 100;
        target.vitals.current.hp = 100;
        let mut roles = std::array::from_fn(|_| None);
        roles[0] = Some(target);
        roles[5] = Some(actor(20));
        let mut battle = BattleState::new(roles, Opening::EnemiesReady, 6, 200);
        let report = battle
            .resolve_enemy_spell(
                5,
                &profile,
                207,
                SpellTargets::Single(0),
                [true; ACTOR_SLOTS],
                &data,
            )
            .unwrap();
        assert!(report.targets[0].poison_changed);
        assert_eq!(report.targets[0].hp_change, 0);
        assert_eq!(report.mp_change, -20);
        for _ in 0..3 {
            battle.process_poison_turn(0).unwrap();
        }
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 100);
        battle.process_poison_turn(0).unwrap();
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 25);
        battle.process_poison_turn(0).unwrap();
        assert_eq!(battle.actor(0).unwrap().vitals.current.hp, 0);
        assert!(!battle.actor(0).unwrap().poison.active.contains(&true));
    }

    #[test]
    #[ignore = "requires PAL3_POISON_ORACLE and original assets"]
    fn native_poison_spell_flags_timers_and_costs_match() {
        use common::store_ext::StoreExt2;
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct Snapshot {
            active: [u8; 5],
            delay: [i16; 5],
            remaining: [i16; 5],
            earth_bits: u32,
            hp: i32,
            money: i32,
            defending: bool,
            ready: i32,
        }
        #[derive(Deserialize)]
        struct Case {
            spell_id: u32,
            previous: usize,
            invulnerable: bool,
            immune: bool,
            moving: bool,
            hp: i32,
            result: Snapshot,
            mp: i32,
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Oracle {
            spells: Vec<Case>,
        }
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_POISON_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.spells.is_empty());
        for (index, case) in oracle.spells.iter().enumerate() {
            let mut target = actor(20);
            target.vitals.maximum.hp = 100;
            target.vitals.current.hp = case.hp;
            target.vitals.enabled = case.hp > 0;
            target.vitals.current.qi = 0;
            if case.previous > 0 {
                target.poison.set(case.previous - 1, true, false, false);
            }
            target.vitals.invulnerable = case.invulnerable;
            target.poison_immune = case.immune;
            let before = target.poison.clone();
            let mut roles = std::array::from_fn(|_| None);
            roles[0] = Some(target);
            roles[5] = Some(actor(20));
            let mut battle = BattleState::new(roles, Opening::EnemiesReady, 6, 200);
            let profile = EnemyAiProfile {
                role_id: 706,
                spells: [207, 215, 0, 0],
                uses_items: false,
            };
            let mut rest = [true; ACTOR_SLOTS];
            rest[0] = !case.moving;
            let report = battle
                .resolve_enemy_spell(
                    5,
                    &profile,
                    case.spell_id,
                    SpellTargets::Single(0),
                    rest,
                    &data,
                )
                .unwrap();
            let target = battle.actor(0).unwrap();
            assert_eq!(
                target.poison.active.map(u8::from),
                case.result.active,
                "spell flags {index}"
            );
            assert_eq!(
                target.poison.delay, case.result.delay,
                "spell delay {index}"
            );
            assert_eq!(
                target.poison.remaining, case.result.remaining,
                "spell duration {index}"
            );
            assert_eq!(target.poison.earth_damage.to_bits(), case.result.earth_bits);
            assert_eq!(
                (
                    target.vitals.current.hp,
                    battle.money(),
                    target.vitals.defending,
                    battle.timeline().meter(0).unwrap().ready
                ),
                (
                    case.result.hp,
                    case.result.money,
                    case.result.defending,
                    case.result.ready
                )
            );
            assert_eq!(report.targets[0].poison_changed, target.poison != before);
            assert_eq!(
                (
                    battle.actor(5).unwrap().vitals.current.mp,
                    battle.rng().state(),
                    battle.rng().draws()
                ),
                (case.mp, case.seed, case.draws),
                "spell cost/RNG {index}"
            );
        }
        eprintln!(
            "Compared {} complete native poison spell actions",
            oracle.spells.len()
        );
    }

    #[test]
    #[ignore = "requires PAL3_SPELL_EFFECT_ORACLE and original assets"]
    fn original_enemy_spell_effects_match_hp_costs_interruptions_and_rng() {
        use common::store_ext::StoreExt2;
        use serde::Deserialize;
        #[derive(Deserialize)]
        struct ActorResult {
            slot: usize,
            hp: i32,
            qi: i32,
            mp: i32,
            defending: bool,
            preparing: bool,
            ready: i32,
            action: i32,
        }
        #[derive(Deserialize)]
        struct ResultState {
            actors: Vec<ActorResult>,
            money: i32,
            seed: u32,
            draws: u32,
            returned: u8,
        }
        #[derive(Deserialize)]
        struct Case {
            spell_id: u32,
            source: usize,
            level: i32,
            seed: u32,
            variant: String,
            discount: f32,
            formation: i32,
            mode: u8,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SPELL_EFFECT_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let mut actors = std::array::from_fn(|_| None);
            for slot in [0, 4, case.source] {
                actors[slot] = Some(actor(case.level));
            }
            let target = actors[0].as_mut().unwrap();
            match case.variant.as_str() {
                "defending" => target.vitals.defending = true,
                "shield" => target.vitals.money_shield = true,
                "lethal" => target.vitals.current.hp = 1,
                "invulnerable" => target.vitals.invulnerable = true,
                "disabled" => {
                    target.vitals.current.hp = 0;
                    target.vitals.enabled = false;
                }
                "removed" => target.vitals.removed = true,
                _ => {}
            }
            actors[case.source]
                .as_mut()
                .unwrap()
                .vitals
                .mp_discount_percent = case.discount;
            let mut state = BattleState::new(actors, Opening::EnemiesReady, case.seed, 200);
            for slot in [0, 4, case.source] {
                let preparing =
                    slot == 0 && matches!(case.variant.as_str(), "preparing" | "ready_action");
                let action = if preparing {
                    if case.variant == "ready_action" {
                        11500
                    } else {
                        500
                    }
                } else {
                    0
                };
                state
                    .timeline_mut()
                    .set_progress(slot, 1000, action, preparing);
            }
            let profile = EnemyAiProfile {
                role_id: 701,
                spells: [case.spell_id, 0, 0, 0],
                uses_items: false,
            };
            let mut rest = [true; ACTOR_SLOTS];
            rest[0] = case.variant != "moving";
            let targets = if case.mode == 3 {
                SpellTargets::Single(0)
            } else {
                let mut mask = [false; ACTOR_SLOTS];
                mask[0] = true;
                mask[4] = true;
                SpellTargets::Group(mask)
            };
            let report = state
                .resolve_enemy_spell(case.source, &profile, case.spell_id, targets, rest, &data)
                .unwrap();
            assert_eq!(case.result.returned, 1);
            // The original enemy branch ignores formation, including these
            // controlled nonzero slots; only the party-caster branch uses it.
            let _ = case.formation;
            assert_eq!(report.targets.len(), if case.mode == 3 { 1 } else { 2 });
            let caster = case
                .result
                .actors
                .iter()
                .find(|actor| actor.slot == case.source)
                .unwrap();
            assert_eq!(
                (report.qi_change, report.mp_change),
                (caster.qi - 100, caster.mp - 100)
            );
            assert_eq!(
                (state.money(), state.rng().state(), state.rng().draws()),
                (case.result.money, case.result.seed, case.result.draws),
                "spell RNG {index}"
            );
            for expected in &case.result.actors {
                let actor = state.actor(expected.slot).unwrap();
                let meter = state.timeline().meter(expected.slot).unwrap();
                assert_eq!(
                    (
                        actor.vitals.current.hp,
                        actor.vitals.current.qi,
                        actor.vitals.current.mp,
                        actor.vitals.defending,
                        meter.preparing,
                        meter.ready,
                        meter.action
                    ),
                    (
                        expected.hp,
                        expected.qi,
                        expected.mp,
                        expected.defending,
                        expected.preparing,
                        expected.ready,
                        expected.action
                    ),
                    "spell actor {index}:{}",
                    expected.slot
                );
            }
        }
        eprintln!(
            "Compared {} complete native HP-only spell actions",
            oracle.cases.len()
        );
    }
}
