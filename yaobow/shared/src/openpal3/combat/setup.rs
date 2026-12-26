use super::{
    CombatRng,
    ai::EnemyAiProfile,
    battle::{AttackPattern, TurnEffects, BattleState, PhysicalActor},
    loot::StealPool,
    sword::MagicSwordCharge,
    timeline::{ACTOR_SLOTS, Opening},
};
use crate::openpal3::{
    loaders::stats::StatsData,
    states::{
        party::PartyState,
        stats::{Attributes, Resources, StatsState},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupError {
    UnknownRole(u32),
    UnknownEquipment(u32),
    UnsupportedConditions,
}

enum Entry {
    Fixed(Opening),
    Encounter(Opening),
}

/// Scalar combat-entry state, before arena/presentation and death-animation setup.
/// Unsupported equipment remains marked and cannot enter physical execution.
pub struct BattleSetup {
    pub opening: Opening,
    pub battle: BattleState,
    pub enemy_profiles: [Option<EnemyAiProfile>; 6],
    pub formation_slots: [Option<u8>; ACTOR_SLOTS],
}

impl BattleSetup {
    pub(super) fn build_enemy(
        data: &StatsData,
        id: u32,
    ) -> Result<(PhysicalActor, AttackPattern, EnemyAiProfile), SetupError> {
        let definition = data.combat_role(id).ok_or(SetupError::UnknownRole(id))?;
        let effects = TurnEffects::from_initial(&definition.initial_conditions)
            .ok_or(SetupError::UnsupportedConditions)?;
        let [
            hp,
            qi,
            mp,
            attack,
            defense,
            speed,
            luck,
            water,
            fire,
            wind,
            thunder,
            earth,
        ] = definition.attributes;
        let mut actor = PhysicalActor::new(
            definition.level,
            Attributes {
                hp,
                qi,
                mp,
                attack,
                defense,
                speed,
                luck,
                elements: [water, fire, wind, thunder, earth],
            },
            Resources { hp, qi, mp },
        );
        actor.turn_effects = effects;
        actor.normal_attack = definition.normal_attack;
        let pattern = match data
            .magic(definition.normal_attack)
            .map(|attack| attack.target_mode)
        {
            Some(5) => AttackPattern::Row,
            Some(6) => AttackPattern::Column,
            _ => AttackPattern::Single,
        };
        actor.normal_attack_poison = data.magic(definition.normal_attack).and_then(|attack| {
            if (901..=929).contains(&attack.id)
                && attack.kind == 2
                && matches!(attack.target_mode, 1 | 5 | 6)
                && attack.resource_amounts.iter().all(|&amount| amount == 0)
                && attack.conditions[..5]
                    .iter()
                    .all(|&value| matches!(value, 0 | 1))
                && attack.conditions[5..].iter().all(|&value| value == 0)
                && attack.conditions[..5].contains(&1)
            {
                Some(std::array::from_fn(|index| attack.conditions[index] == 1))
            } else {
                None
            }
        });
        actor.role_id = Some(id);
        actor.enemy_cues = super::enemy_cues::EnemyCues::from_role(definition, pattern);
        actor.qi_gain = definition.qi_gain;
        // 0x4ed494 tests RoleDefinition +0x206. Only this branch sets
        // the flag consulted by 0x4ed060 after a failed area attempt.
        actor.boss_model = definition.model.starts_with(['B', 'b']);
        actor.poison_immune = definition.status_immune || actor.boss_model;
        actor.turn_escape_chance = definition.turn_escape_chance;
        actor.unsupported_turn_effects = !(0.0..=100.0).contains(&actor.turn_escape_chance);
        actor.corpse_drop = super::loot::CorpseDrop {
            item: definition.corpse_item,
            spell: definition.corpse_spell,
            chance: definition.corpse_chance,
        };
        actor.steal_pool = StealPool {
            money: i32::from(definition.stealable_money),
            item_id: definition.stealable_item,
            item_count: i32::from(definition.stealable_item_count),
        };
        actor.reduced_pattern = matches!(actor.normal_attack, 916..=923 | 926..=928);
        actor.element_table = definition.attack_elements.map(|value| {
            let value = value as u32;
            (value << 16) | value
        });
        Ok((actor, pattern, EnemyAiProfile::from_role(definition)))
    }

    pub(super) fn build_replacement(
        data: &StatsData,
        id: u32,
    ) -> Result<(PhysicalActor, AttackPattern), SetupError> {
        let (actor, pattern, _) = Self::build_enemy(data, id)?;
        Ok((actor.replacement(), pattern))
    }

    /// An already resolved opening, with enemies in runtime order.
    pub fn new(
        party: &PartyState,
        stats: &StatsState,
        data: &StatsData,
        enemies: [Option<u32>; 6],
        opening: Opening,
        rng: CombatRng,
        money: i32,
    ) -> Result<Self, SetupError> {
        Self::build(
            party,
            stats,
            data,
            enemies,
            Entry::Fixed(opening),
            rng,
            money,
            0.,
        )
    }

    pub(in crate::openpal3) fn for_request(
        party: &PartyState,
        stats: &StatsState,
        data: &StatsData,
        request: &super::lifecycle::StoryBattleRequest,
        rng: CombatRng,
        money: i32,
        items: super::encounter_items::EncounterItems,
    ) -> Result<Self, SetupError> {
        let entry = if request.encounter_role.is_some() {
            Entry::Encounter(request.opening)
        } else {
            Entry::Fixed(Opening::Normal)
        };
        Self::build(
            party,
            stats,
            data,
            request.enemies,
            entry,
            rng,
            money,
            items.experience_bonus(),
        )
    }

    fn build(
        party: &PartyState,
        stats: &StatsState,
        data: &StatsData,
        mut enemies: [Option<u32>; 6],
        entry: Entry,
        mut rng: CombatRng,
        money: i32,
        experience_bonus: f32,
    ) -> Result<Self, SetupError> {
        if matches!(entry, Entry::Encounter(_)) {
            shuffle_enemy_slots(&mut enemies, &mut rng);
        }
        let mut actors = std::array::from_fn(|_| None);
        let mut formation_slots = [None; ACTOR_SLOTS];
        let mut attack_patterns = [AttackPattern::Single; ACTOR_SLOTS];
        let mut enemy_profiles = std::array::from_fn(|_| None);
        let mut second_form = None;
        for (index, id) in enemies.into_iter().enumerate() {
            let Some(id) = id else { continue };
            let (actor, pattern, profile) = Self::build_enemy(data, id)?;
            // 0x4f2c70 tests the occupant's ID, independently of the
            // slot-10 must-fail refill. One pristine template is enough.
            if id == 738 && second_form.is_none() {
                second_form = Some(Box::new(Self::build_replacement(data, 739)?));
            }
            actors[5 + index] = Some(actor);
            attack_patterns[5 + index] = pattern;
            formation_slots[5 + index] = Some(index as u8 + 1);
            enemy_profiles[index] = Some(profile);
        }
        // 0x4ed8c0 initializes weapon patterns for all five saved characters,
        // even absent ones, and falls back to the magic sword when unequipped.
        for role in 0..5 {
            let character = stats.character(role as i32).unwrap();
            let weapon_id = character.equipment()[5].unwrap_or(6603);
            let weapon = data
                .item(weapon_id)
                .ok_or(SetupError::UnknownEquipment(weapon_id))?;
            let mut reduced = match weapon.subtype {
                0 => {
                    if rng.next_u15() % 1024 >= 307 {
                        rng.next_u15();
                    }
                    true
                }
                1 | 3 | 4 | 7 => true,
                _ => false,
            };
            if role == 0 {
                reduced = true;
            }
            if !party.contains(role as i32) {
                continue;
            }
            // 0x4ed8c0 starts with empty combat poison counters. Field poison
            // bytes remain in the persistent character, including on defeat.
            let mut actor = PhysicalActor::new(
                character.level(),
                stats.attributes(role as i32, data).unwrap(),
                character.current(),
            );
            // 0x4ed297 snapshots 6406 on entry before applying equipment.
            actor.experience_bonus_percent = experience_bonus;
            actor.reduced_pattern = reduced;
            actor.hit_divisor = weapon.hit_divisor.max(1);
            actor.weapon_subtype = weapon.subtype;
            attack_patterns[role] = match (role, weapon.subtype) {
                (0, _) | (3, 3) | (4, 1) => AttackPattern::Column,
                (2, 7) | (3, 4) => AttackPattern::Row,
                _ => AttackPattern::Single,
            };
            actor.magic_sword = role == 0 && weapon.id == 6603;
            if actor.magic_sword {
                let (spell_id, gain) = stats.magic_sword_charge_config();
                let mut charge = MagicSwordCharge::new(spell_id, gain);
                charge.charge = stats.magic_sword_charge();
                actor.magic_sword_charge = Some(charge);
            }
            for (slot, id) in character.equipment().iter().enumerate() {
                let item = if slot == 5 {
                    Some(weapon)
                } else {
                    id.map(|id| data.item(id).ok_or(SetupError::UnknownEquipment(id)))
                        .transpose()?
                };
                let Some(item) = item else { continue };
                for (element, &flag) in item.elements.iter().enumerate() {
                    if slot == 5 {
                        actor.element_table[element] |= u32::from(flag) << 16;
                    } else {
                        actor.element_table[element] += u32::from(flag);
                    }
                }
                actor.apply_combat_equipment(slot, item);
            }
            actor.finish_combat_equipment(character.equipment());
            actors[role] = Some(actor);
            formation_slots[role] = party.formation_slot(role as i32);
        }
        // 0x4edc60 runs only after 0x4ed8c0 has processed all five weapons.
        let opening = match entry {
            Entry::Fixed(opening) => opening,
            Entry::Encounter(candidate) => {
                super::lifecycle::contact::roll_opening(candidate, false, &mut rng)
            }
        };
        let mut battle = BattleState::with_rng(actors, opening, rng, money);
        battle.timeline_mut().enable_patch_precision();
        battle.zhonglou_second_form = second_form;
        // 0x4ed250 copies strategy bytes only for participating roles.
        for role in 0..5 {
            if battle.actor(role).is_some() {
                battle.tactics[role] =
                    super::tactics::Tactics::from_world(stats.battle_tactics(role));
            }
        }
        battle.sword_cultivation = stats.magic_sword_cultivation();
        battle.combinations = data.combined_actions().to_vec();
        battle.set_formation(formation_slots, attack_patterns);
        battle.apply_stealth_ornaments();
        Ok(Self {
            opening,
            battle,
            enemy_profiles,
            formation_slots,
        })
    }
}

// OpenPAL3 99ff2c94, verified against the PAL3 1.04 CRT and 0x4ed170.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormationError {
    TooManyEnemies,
    EmptyPalette,
}

/// Native 0x4118d0/0x569020 ordinary formation, before combat slot shuffling.
/// The caller supplies the EXE CRT stream, not the separate combat RNG.
pub fn generate_ordinary_enemy_slots(
    count: u8,
    palette: [u32; 3],
    crt_seed: &mut u32,
) -> Result<[Option<u32>; 6], FormationError> {
    let mut crt = CombatRng::new(*crt_seed);
    let result = draw_ordinary_enemies(count, palette, &mut crt);
    *crt_seed = crt.state();
    result
}

pub(crate) fn draw_ordinary_enemies(
    count: u8,
    palette: [u32; 3],
    crt: &mut CombatRng,
) -> Result<[Option<u32>; 6], FormationError> {
    if count > 6 {
        return Err(FormationError::TooManyEnemies);
    }
    let mut choices = [0; 3];
    let mut choice_count = 0;
    for id in palette.into_iter().filter(|&id| id != 0) {
        choices[choice_count] = id;
        choice_count += 1;
    }
    if count != 0 && choice_count == 0 {
        return Err(FormationError::EmptyPalette);
    }
    let mut enemies = [None; 6];
    for slot in &mut enemies[..usize::from(count)] {
        *slot = Some(choices[crt.next_u15() as usize % choice_count]);
    }
    Ok(enemies)
}

/// Native 0x4ed170 ordinary-encounter permutation: 100 pairs of slot draws,
/// including empty slots and self-swaps. Scripted/fixed formations skip it.
pub fn shuffle_enemy_slots(enemies: &mut [Option<u32>; 6], rng: &mut CombatRng) {
    for _ in 0..100 {
        let left = (rng.next_u15() % 6) as usize;
        let right = (rng.next_u15() % 6) as usize;
        enemies.swap(left, right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::store_ext::StoreExt2;
    use serde::Deserialize;

    #[test]
    fn setup_rejects_unknown_data_and_preserves_field_poison_outside_combat() {
        let data = crate::openpal3::loaders::stats::test_data();
        let party = PartyState::default();
        let stats = StatsState::default();
        let build = |stats: &StatsState, enemies| {
            BattleSetup::new(
                &party,
                stats,
                &data,
                enemies,
                Opening::Normal,
                CombatRng::new(6),
                123,
            )
        };
        assert!(matches!(
            build(&stats, [Some(999); 6]),
            Err(SetupError::UnknownRole(999))
        ));
        // The missing weapon belongs to an absent character, but native entry
        // still accesses it during the five-character pattern initialization.
        assert!(matches!(
            build(&stats, [None; 6]),
            Err(SetupError::UnknownEquipment(82101))
        ));
        let (_, mut stats) = states(
            1,
            &std::array::from_fn(|_| Character {
                level: 1,
                base: [100, 10, 10, 12, 10, 3, 1, 0, 0, 0, 0, 0],
                current: [100, 10, 10],
                equipment: [None; 6],
            }),
        );
        let baseline = build(&stats, [None; 6]).unwrap();
        for index in 0..5 {
            stats.set_poison(0, index, 1);
        }
        let before = stats.clone();
        let entry = build(&stats, [None; 6]).unwrap();
        assert_eq!(entry.battle.actor(0).unwrap().poison, Default::default());
        assert_eq!(entry.battle.rng().state(), baseline.battle.rng().state());
        assert_eq!(stats, before);
    }

    #[test]
    fn sword_energy_and_cultivation_default_to_zero_in_older_saves() {
        let (party, stats) = states(
            1,
            &std::array::from_fn(|_| Character {
                level: 1,
                base: [100, 10, 10, 12, 10, 3, 1, 0, 0, 0, 0, 0],
                current: [100, 10, 10],
                equipment: [None; 6],
            }),
        );
        let mut old = serde_json::to_value(stats).unwrap();
        let sword = old["magic_sword"].as_object_mut().unwrap();
        sword.remove("charge_bits");
        sword.remove("cultivation");
        let mut restored: StatsState = serde_json::from_value(old).unwrap();
        assert_eq!(restored.magic_sword_charge(), 0.0);
        assert_eq!(restored.magic_sword_cultivation(), 0);
        restored.set_magic_sword_charge(157.5);
        let saved = serde_json::to_vec(&restored).unwrap();
        let restored: StatsState = serde_json::from_slice(&saved).unwrap();
        let setup = BattleSetup::new(
            &party,
            &restored,
            &crate::openpal3::loaders::stats::test_data(),
            [None; 6],
            Opening::PartyReady,
            CombatRng::new(1),
            0,
        )
        .unwrap();
        let charge = setup.battle.actor(0).unwrap().magic_sword_charge.unwrap();
        assert_eq!(
            (charge.spell_id, charge.gain_per_marker, charge.charge),
            (2224, 10, 157.5)
        );
    }

    #[test]
    fn ordinary_formations_compact_holes_without_deduplicating_palette_weights() {
        for (palette, expected) in [
            ([0, 7302, 7303], [7302, 7303, 7303, 7303, 7302, 7303]),
            ([7301, 7301, 7303], [7301, 7301, 7303, 7301, 7301, 7301]),
        ] {
            let mut seed = 6;
            assert_eq!(
                generate_ordinary_enemy_slots(6, palette, &mut seed),
                Ok(expected.map(Some))
            );
            assert_eq!(seed, 2317203060);
        }
    }

    #[test]
    fn ordinary_formations_draw_for_single_choices_but_not_empty_formations() {
        let mut seed = 6;
        assert_eq!(
            generate_ordinary_enemy_slots(3, [7301, 0, 0], &mut seed),
            Ok([Some(7301), Some(7301), Some(7301), None, None, None])
        );
        assert_eq!(seed, 1973904051);
        assert_eq!(
            generate_ordinary_enemy_slots(0, [0; 3], &mut seed),
            Ok([None; 6])
        );
        assert_eq!(seed, 1973904051);
        for (count, palette, error) in [
            (7, [7301, 0, 0], FormationError::TooManyEnemies),
            (1, [0; 3], FormationError::EmptyPalette),
        ] {
            assert_eq!(
                generate_ordinary_enemy_slots(count, palette, &mut seed),
                Err(error)
            );
            assert_eq!(seed, 1973904051);
        }
    }

    #[test]
    fn encounter_request_orders_shuffle_weapon_rolls_ambush_and_meters() {
        use super::super::lifecycle::StoryBattleLifecycle;
        use Opening::{EnemiesReady, Normal, PartyReady};
        use fileformats::pal3::gdb::RoleDefinition;
        let (party, stats) = states(
            1,
            &std::array::from_fn(|_| Character {
                level: 1,
                base: [100, 10, 10, 12, 10, 3, 1, 0, 0, 0, 0, 0],
                current: [100, 10, 10],
                equipment: [None; 6],
            }),
        );
        let data = crate::openpal3::loaders::stats::test_data_with_combat(
            &[RoleDefinition {
                id: 7313,
                level: 6,
                normal_attack: 903,
                attributes: [80, 0, 0, 77, 26, 3, 2, 0, 0, 0, 0, 0],
                ..Default::default()
            }],
            &[],
        );
        // All five saved weapons default to subtype 0. With a successful
        // opening there are no per-actor random meter draws.
        for (seed, candidate, opening, enemy, ready, state, draws) in [
            (1, None, Normal, 5, [1924, 2080], 1766988168, 9),
            (1, Some(Normal), Normal, 7, [2208, 2382], 3641609232, 209),
            (
                1,
                Some(PartyReady),
                Normal,
                7,
                [2382, 2231],
                4133436051,
                210,
            ),
            (
                1,
                Some(EnemiesReady),
                Normal,
                7,
                [2382, 2231],
                4133436051,
                210,
            ),
            (6, Some(Normal), Normal, 10, [1932, 2054], 218264186, 212),
            (
                6,
                Some(PartyReady),
                PartyReady,
                10,
                [11500, 0],
                2692240067,
                211,
            ),
            (
                6,
                Some(EnemiesReady),
                EnemiesReady,
                10,
                [0, 11500],
                2692240067,
                211,
            ),
        ] {
            let mut lifecycle = StoryBattleLifecycle::default();
            let roster = [7313, 0, 0, 0, 0, 0];
            if let Some(candidate) = candidate {
                lifecycle
                    .request_encounter(12, roster, true, candidate)
                    .unwrap();
            } else {
                lifecycle.request(roster, true).unwrap();
            }
            let setup = BattleSetup::for_request(
                &party,
                &stats,
                &data,
                lifecycle.current().unwrap(),
                CombatRng::new(seed),
                0,
                Default::default(),
            )
            .unwrap();
            let battle = setup.battle;
            assert_eq!(setup.opening, opening);
            assert_eq!(battle.actor(enemy).unwrap().role_id, Some(7313));
            assert_eq!(
                [0, enemy].map(|slot| battle.timeline().meter(slot).unwrap().ready),
                ready
            );
            assert_eq!((battle.rng().state(), battle.rng().draws()), (state, draws));
        }
    }

    #[test]
    fn setup_uses_initial_speed_before_opening_and_rejects_mixed_unknown_statuses() {
        use fileformats::pal3::gdb::RoleDefinition;
        let (party, stats) = states(1, &std::array::from_fn(|_| Character {
            level: 1,
            base: [100, 10, 10, 12, 10, 3, 1, 0, 0, 0, 0, 0],
            current: [100, 10, 10],
            equipment: [None; 6],
        }));
        let mut enemy = RoleDefinition {
            id: 7313,
            level: 6,
            normal_attack: 903,
            attributes: [80, 0, 0, 77, 26, 3, 2, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        let build = |enemy: RoleDefinition| {
            let data = crate::openpal3::loaders::stats::test_data_with_combat(&[enemy], &[]);
            BattleSetup::new(
                &party,
                &stats,
                &data,
                [None, None, None, None, None, Some(7313)],
                Opening::Normal,
                CombatRng::new(1),
                0,
            )
        };
        let plain = build(enemy.clone()).unwrap();
        enemy.initial_conditions[11] = true;
        let quick = build(enemy.clone()).unwrap();
        let actor = quick.battle.actor(10).unwrap();
        assert_eq!(actor.attributes.speed, 3);
        assert_eq!(actor.effective_attributes().speed, 4);
        let meter = quick.battle.timeline().meter(10).unwrap();
        assert_eq!(meter.ready - plain.battle.timeline().meter(10).unwrap().ready, 638);
        assert_eq!((meter.ready_rate, meter.action_rate), (40, 40));
        enemy.initial_conditions[15] = true;
        assert!(matches!(build(enemy), Err(SetupError::UnsupportedConditions)));
    }

    #[derive(Deserialize)]
    struct Character {
        level: i32,
        base: [i32; 12],
        current: [i32; 3],
        equipment: [Option<u32>; 6],
    }

    fn attributes(values: [i32; 12]) -> Attributes {
        let [
            hp,
            qi,
            mp,
            attack,
            defense,
            speed,
            luck,
            water,
            fire,
            wind,
            thunder,
            earth,
        ] = values;
        Attributes {
            hp,
            qi,
            mp,
            attack,
            defense,
            speed,
            luck,
            elements: [water, fire, wind, thunder, earth],
        }
    }

    fn states(members: u32, characters: &[Character; 5]) -> (PartyState, StatsState) {
        let party = serde_json::from_value(serde_json::json!({
            "members": std::array::from_fn::<_, 5, _>(|role| members & (1 << role) != 0),
            "formation_slots": [1, 2, 3, 4, 5]
        }))
        .unwrap();
        let mut value = serde_json::to_value(StatsState::default()).unwrap();
        for (role, character) in characters.iter().enumerate() {
            let saved = &mut value["characters"][role];
            saved["level"] = character.level.into();
            saved["base"] = serde_json::to_value(attributes(character.base)).unwrap();
            let [hp, qi, mp] = character.current;
            saved["current"] = serde_json::to_value(Resources { hp, qi, mp }).unwrap();
            saved["equipment"] = serde_json::to_value(character.equipment).unwrap();
        }
        (party, serde_json::from_value(value).unwrap())
    }

    #[test]
    #[ignore = "requires original assets and PAL3_SETUP_ORACLE"]
    fn original_scalar_entry_preserves_roster_resources_equipment_and_rng() {
        #[derive(Deserialize)]
        struct Actor {
            level: i32,
            attributes: [i32; 7],
            current: [i32; 3],
            enabled: bool,
            normal_attack: u32,
            qi_gain: i32,
            reduced: bool,
            weapon_subtype: u8,
            magic_sword: bool,
            sword_state: Option<[i32; 3]>,
            elements: [u32; 5],
            percentages: [f32; 3],
            steal_chance: i32,
            pool: [i32; 3],
            formation: u8,
            ready: i32,
        }
        #[derive(Deserialize)]
        struct ResultState {
            actors: [Option<Actor>; ACTOR_SLOTS],
            seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            members: u32,
            enemies: [Option<u32>; 6],
            characters: [Character; 5],
            seed: u32,
            opening: u8,
            random_patterns: bool,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Shuffle {
            enemies: [Option<u32>; 6],
            seed: u32,
            result: [Option<u32>; 6],
            next_seed: u32,
            draws: u32,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
            shuffle: Vec<Shuffle>,
        }
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let mut database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &combat).unwrap();
        let offset = u32::from_le_bytes(database[0x90..0x94].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(database[0x94..0x98].try_into().unwrap()) as usize;
        let record = database[offset..offset + count * 800]
            .chunks_exact_mut(800)
            .find(|record| u32::from_le_bytes(record[..4].try_into().unwrap()) == 82101)
            .unwrap();
        record[0x265] = 0;
        let random_data = StatsData::load(&database, &combat).unwrap();
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETUP_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!oracle.cases.is_empty() && !oracle.shuffle.is_empty());
        for (index, case) in oracle.cases.iter().enumerate() {
            let (party, stats) = states(case.members, &case.characters);
            let setup = BattleSetup::new(
                &party,
                &stats,
                if case.random_patterns {
                    &random_data
                } else {
                    &data
                },
                case.enemies,
                match case.opening {
                    1 => Opening::PartyReady,
                    2 => Opening::EnemiesReady,
                    _ => Opening::Normal,
                },
                CombatRng::new(case.seed),
                123,
            )
            .unwrap();
            for slot in 0..ACTOR_SLOTS {
                let expected = &case.result.actors[slot];
                let actual = setup.battle.actor(slot);
                assert_eq!(
                    actual.is_some(),
                    expected.is_some(),
                    "setup {index} slot {slot}"
                );
                let Some(expected) = expected else { continue };
                let actual = actual.unwrap();
                let a = actual.attributes;
                assert_eq!(
                    [a.hp, a.qi, a.mp, a.attack, a.defense, a.speed, a.luck],
                    expected.attributes,
                    "stats {index}:{slot}"
                );
                let c = actual.vitals.current;
                assert_eq!(
                    [c.hp, c.qi, c.mp],
                    expected.current,
                    "resources {index}:{slot}"
                );
                assert_eq!(
                    (
                        actual.level,
                        actual.vitals.enabled,
                        actual.normal_attack,
                        actual.qi_gain,
                        actual.reduced_pattern
                    ),
                    (
                        expected.level,
                        expected.enabled,
                        expected.normal_attack,
                        expected.qi_gain,
                        expected.reduced
                    ),
                    "actor {index}:{slot}"
                );
                assert_eq!(
                    actual.element_table, expected.elements,
                    "elements {index}:{slot}"
                );
                assert_eq!(
                    [
                        actual.vitals.qi_discount_percent,
                        actual.vitals.mp_discount_percent,
                        actual.critical_bonus_percent
                    ],
                    expected.percentages,
                    "percentages {index}:{slot}"
                );
                assert_eq!(actual.steal_chance_percent, expected.steal_chance);
                assert_eq!(
                    (actual.weapon_subtype, actual.magic_sword),
                    (expected.weapon_subtype, expected.magic_sword)
                );
                assert_eq!(
                    actual.magic_sword_charge.map(|state| [
                        state.spell_id as i32,
                        state.gain_per_marker,
                        state.charge.to_bits() as i32,
                    ]),
                    expected.sword_state
                );
                assert_eq!(
                    [
                        actual.steal_pool.money,
                        actual.steal_pool.item_id as i32,
                        actual.steal_pool.item_count
                    ],
                    expected.pool
                );
                assert_eq!(setup.formation_slots[slot], Some(expected.formation));
                assert_eq!(
                    setup.battle.timeline().meter(slot).unwrap().ready,
                    expected.ready,
                    "meter {index}:{slot}"
                );
            }
            assert_eq!(
                (setup.battle.rng().state(), setup.battle.rng().draws()),
                (case.result.seed, case.result.draws),
                "setup RNG {index}"
            );
        }
        for case in &oracle.shuffle {
            let mut enemies = case.enemies;
            let mut rng = CombatRng::new(case.seed);
            shuffle_enemy_slots(&mut enemies, &mut rng);
            assert_eq!(enemies, case.result);
            assert_eq!((rng.state(), rng.draws()), (case.next_seed, case.draws));
        }
        use super::super::commands::{AttackMarkers, BattleCommands, CommandError};
        for role in 0..5 {
            let mut party = PartyState::default();
            party.set_in_team(0, false);
            party.set_in_team(role, true);
            let setup = BattleSetup::new(
                &party,
                &StatsState::default(),
                &data,
                [Some(7301), None, None, None, None, None],
                Opening::PartyReady,
                CombatRng::new(6),
                123,
            )
            .unwrap();
            assert_eq!(
                setup
                    .battle
                    .actor(role as usize)
                    .unwrap()
                    .steal_chance_percent,
                0
            );
            let mut commands = BattleCommands::new(setup.battle);
            match role {
                1 => {
                    assert_eq!(
                        commands.queue_attack(1, 5),
                        Err(CommandError::UnsupportedMultiHit)
                    );
                    assert!(
                        commands
                            .queue_attack_with_markers(
                                1,
                                5,
                                AttackMarkers {
                                    primary: 10,
                                    secondary: 20,
                                }
                            )
                            .is_ok()
                    );
                }
                3 => {
                    // 82301's on-hit effect is supported by the equipment
                    // packet. The attack is admitted like the other staves.
                    assert_eq!(commands.battle().actor(3).unwrap().weapon_subtype, 3);
                    assert!(commands.queue_attack(3, 5).is_ok());
                }
                0 => assert!(
                    commands
                        .queue_attack_with_markers(
                            0,
                            5,
                            AttackMarkers {
                                primary: 10,
                                secondary: 20,
                            }
                        )
                        .is_ok()
                ),
                _ => assert!(commands.queue_attack(role as usize, 5).is_ok()),
            }
        }
        eprintln!(
            "Compared {} native scalar battle setups and {} permutations",
            oracle.cases.len(),
            oracle.shuffle.len()
        );
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_SETUP_ORACLE"]
    fn original_contacts_weapons_formation_and_opening_meters_run_in_order() {
        use super::super::lifecycle::{
            StoryBattleLifecycle,
            contact::{ContactBody, ContactGate, ordinary},
        };

        #[derive(Deserialize)]
        struct Trace {
            requests: Vec<Case>,
            thresholds: Vec<[u32; 6]>,
        }
        #[derive(Deserialize)]
        struct Case {
            members: u32,
            enemies: [Option<u32>; 6],
            characters: [Character; 5],
            seed: u32,
            random_patterns: bool,
            request: Request,
            result: ResultState,
        }
        #[derive(Deserialize)]
        struct Request {
            mode: String,
            look: f32,
            objects: Vec<(f32, f32, bool, bool)>,
            attempts: Vec<Attempt>,
        }
        #[derive(Deserialize)]
        struct Attempt {
            object: Option<usize>,
            roll: u8,
            accepted: u8,
        }
        #[derive(Deserialize)]
        struct ResultState {
            actors: [Option<Actor>; ACTOR_SLOTS],
            opening: u8,
            seed: u32,
            draws: u32,
            weapons: [[u32; 5]; 5],
        }
        #[derive(Deserialize)]
        struct Actor {
            id: u32,
            formation: u8,
            ready: i32,
            rates: [u8; 2],
            flags: [u8; 2],
        }

        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let mut database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let ini = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &ini).unwrap();
        // Synthetic control for the otherwise unused weapon subtype 0.
        let start = u32::from_le_bytes(database[0x90..0x94].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(database[0x94..0x98].try_into().unwrap()) as usize;
        let weapon = database[start..start + 800 * count]
            .chunks_exact_mut(800)
            .find(|item| item[..4] == 82101_u32.to_le_bytes())
            .unwrap();
        weapon[0x265] = 0;
        let random_data = StatsData::load(&database, &ini).unwrap();
        let path = std::env::var("PAL3_SETUP_ORACLE").unwrap();
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((trace.requests.len(), trace.thresholds.len()), (120, 1024));
        let body = |x, facing| ContactBody {
            position: [x, 0., 0.],
            forward: [facing, 0., 0.],
            radius: 10.,
            ground: 0.,
        };
        for (index, case) in trace.requests.iter().enumerate() {
            let request = &case.request;
            let enemies = case.enemies.map(|e| e.unwrap_or(0) as i32);
            let mut lifecycle = StoryBattleLifecycle::default();
            if request.mode == "map" {
                let mut attempts = request.attempts.iter();
                for (id, &(x, facing, active, visible)) in request.objects.iter().enumerate() {
                    if !active || !visible {
                        continue;
                    }
                    let Some(opening) = ordinary(
                        Some(body(0., request.look)),
                        body(x, facing),
                        ContactGate::default(),
                    ) else {
                        continue;
                    };
                    let attempt = attempts.next().unwrap();
                    assert_eq!(attempt.object, Some(id));
                    assert_eq!(
                        attempt.roll,
                        match opening {
                            Opening::Normal => 0,
                            Opening::PartyReady => 2,
                            Opening::EnemiesReady => 1,
                        }
                    );
                    let battle_id = lifecycle
                        .request_encounter(id as u8, enemies, true, opening)
                        .unwrap();
                    if attempt.accepted != 0 {
                        break;
                    }
                    lifecycle.cancel_encounter(battle_id).unwrap();
                }
                assert!(attempts.next().is_none());
            } else if request.mode == "special" {
                lifecycle
                    .request_encounter(0, enemies, true, Opening::Normal)
                    .unwrap();
            } else {
                assert!(matches!(request.mode.as_str(), "story" | "story4"));
                lifecycle.request(enemies, true).unwrap();
            }
            let (party, stats) = states(case.members, &case.characters);
            let setup = BattleSetup::for_request(
                &party,
                &stats,
                if case.random_patterns {
                    &random_data
                } else {
                    &data
                },
                lifecycle.current().unwrap(),
                CombatRng::new(case.seed),
                123,
                Default::default(),
            )
            .unwrap();
            let expected = &case.result;
            assert_eq!(
                setup.opening,
                [Opening::Normal, Opening::PartyReady, Opening::EnemiesReady]
                    [expected.opening as usize],
                "opening {index}"
            );
            for (slot, actor) in expected.actors.iter().enumerate() {
                let actual = setup.battle.actor(slot);
                assert_eq!(actual.is_some(), actor.is_some(), "presence {index}:{slot}");
                let Some(actor) = actor else {
                    continue;
                };
                let actual = actual.unwrap();
                if slot >= 5 {
                    assert_eq!(actual.role_id, Some(actor.id));
                }
                assert_eq!(actual.reduced_pattern, actor.flags != [0, 0]);
                assert_eq!(setup.formation_slots[slot], Some(actor.formation));
                let meter = setup.battle.timeline().meter(slot).unwrap();
                assert_eq!(
                    (meter.ready, [meter.ready_rate, meter.action_rate]),
                    (actor.ready, actor.rates),
                    "meter {index}:{slot}"
                );
            }
            let rng = setup.battle.rng();
            assert_eq!(
                (rng.state(), rng.draws()),
                (expected.seed, expected.draws),
                "final {index}"
            );
            let mut rng = CombatRng::new(case.seed);
            if matches!(request.mode.as_str(), "map" | "special") {
                let mut initial = case.enemies;
                shuffle_enemy_slots(&mut initial, &mut rng);
            }
            for [draws, state, kind, _, _] in expected.weapons {
                if kind == 0 && rng.next_u15() % 1024 >= 307 {
                    rng.next_u15();
                }
                assert_eq!((rng.state(), rng.draws()), (state, draws));
            }
        }
        let mut characters = trace.requests.into_iter().next().unwrap().characters;
        characters[1].equipment[5] = Some(82101);
        let (party, stats) = states(1, &characters);
        // Role 1 is absent. A fixed opening isolates just its weapon draws.
        for (n, [roll, seed, state, draws, row, column]) in trace.thresholds.into_iter().enumerate()
        {
            assert_eq!(n, roll as usize);
            assert_eq!([row, column], if roll < 307 { [1, 0] } else { [0, 1] });
            let setup = BattleSetup::new(
                &party,
                &stats,
                &random_data,
                [Some(7313), None, None, None, None, None],
                Opening::PartyReady,
                CombatRng::new(seed),
                123,
            )
            .unwrap();
            let rng = setup.battle.rng();
            assert_eq!((rng.state(), rng.draws()), (state, draws), "roll {roll}");
        }
    }
}
