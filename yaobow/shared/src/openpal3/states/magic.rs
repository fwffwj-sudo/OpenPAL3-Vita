use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::openpal3::loaders::stats::StatsData;

// Native script-level setter 0x40ff70 uses this schedule, not the battle
// metadata. In particular, it does not auto-grant 4106 at level 58.
const SCRIPT_LEVEL_SKILLS: [&[(u32, i32)]; 5] = [
    &[(4102, 4), (4105, 44)],
    &[(4202, 15), (4203, 20), (4204, 55), (4205, 50)],
    &[(4301, 3), (4302, 10), (4303, 15), (4304, 20)],
    &[(4401, 4), (4403, 13), (4404, 35), (4405, 58)],
    &[(4501, 8), (4502, 24), (4503, 38), (4504, 50), (4505, 64)],
];

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpellProgress {
    pub level: u8,
    pub uses: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MagicGain {
    Learned(u32),
    Rank { spell: u32, level: u8 },
}

/// The last successful 0x4f6c60 result within one 0x4fa930 call. Coordinates
/// are shared by the actors in that pass, never stored between victories.
#[derive(Default)]
pub(crate) struct MagicCatalogCursor(Option<usize>);

impl MagicCatalogCursor {
    fn locate(&mut self, slots: &[u32; 48], spell: u32) -> bool {
        if let Some(position) = slots.iter().position(|&id| id == spell && id != 0) {
            self.0 = Some(position);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagicState {
    learned: [BTreeMap<u32, SpellProgress>; 5],
}

impl Default for MagicState {
    fn default() -> Self {
        let mut learned: [BTreeMap<u32, SpellProgress>; 5] = Default::default();
        // Preserve the fallback used by older saves with no magic field.
        learned[0].insert(301, SpellProgress::default());
        Self { learned }
    }
}

impl MagicState {
    pub(super) fn new_pal3() -> Self {
        // PAL3 0x40957e..0x40bd98 initializes even the absent characters.
        // 0x40f620 unpacks the zero-based rank and the cast count separately.
        let mut learned: [BTreeMap<u32, SpellProgress>; 5] = Default::default();
        for (role, id, level, uses) in [
            (0, 301, 0, 0),
            (1, 321, 0, 0),
            (2, 4301, 0, 0),
            (2, 4302, 0, 0),
            (2, 311, 3, 45),
            (2, 312, 0, 0),
            (3, 4401, 0, 0),
            (3, 316, 3, 45),
            (3, 317, 3, 15),
            (3, 318, 0, 0),
            (4, 4501, 0, 0),
            (4, 306, 3, 45),
            (4, 307, 3, 15),
            (4, 308, 0, 0),
        ] {
            learned[role].insert(id, SpellProgress { level, uses });
        }
        Self { learned }
    }

    pub fn progress(&self, role: i32, id: u32) -> Option<&SpellProgress> {
        usize::try_from(role)
            .ok()
            .and_then(|role| self.learned.get(role))
            .and_then(|spells| spells.get(&id))
    }

    pub(crate) fn record_cast(&mut self, role: usize, id: u32) {
        if let Some(progress) = self.learned.get_mut(role).and_then(|spells| spells.get_mut(&id)) {
            progress.uses = progress.uses.saturating_add(1);
        }
    }

    /// 0x489ed0 stores the menu's 16-bit count through the one-byte field
    /// catalog. 0x489ba0 promotes just the selected spell, once per use.
    pub(crate) fn record_field_cast(
        &mut self,
        role: i32,
        id: u32,
        level: i32,
        data: &StatsData,
    ) -> Option<u32> {
        let definition = data.magic(id)?;
        if !matches!(definition.kind, 1..=3) {
            return None;
        }
        let progress = self.learned.get_mut(role as usize)?.get_mut(&id)?;
        let uses = u16::from(progress.uses) + 1;
        progress.uses = uses as u8;
        if progress.level >= 3
            || uses < u16::from(definition.proficiency_uses[progress.level as usize])
        {
            return None;
        }
        progress.level += 1;
        let next = definition.successor;
        (progress.level == 3
            && level >= i32::from(definition.learning_level)
            && definition.successor_rank < 4
            && next != 0
            && self.learn_new(role, next, data))
        .then_some(next)
    }

    pub fn learn(&mut self, role: i32, id: u32, data: &StatsData) -> bool {
        let Some(definition) = data.magic(id) else {
            return false;
        };
        let Some(role) = usize::try_from(role).ok().filter(|&role| role < 5) else {
            return false;
        };
        if !matches!(definition.kind, 0..=3) || !definition.usable_by[role] {
            return false;
        }
        self.learned[role].entry(id).or_default();
        true
    }

    fn learn_new(&mut self, role: i32, id: u32, data: &StatsData) -> bool {
        self.progress(role, id).is_none() && self.learn(role, id, data)
    }

    pub fn learn_from_script_level(&mut self, role: i32, level: i32, data: &StatsData) -> Vec<u32> {
        let Some(schedule) = usize::try_from(role)
            .ok()
            .and_then(|r| SCRIPT_LEVEL_SKILLS.get(r))
        else {
            return vec![];
        };
        let mut learned = vec![];
        for &(id, required) in *schedule {
            if level >= required && self.learn_new(role, id, data) {
                learned.push(id);
            }
        }
        learned
    }

    pub fn learn_after_level_up(&mut self, role: i32, level: i32, data: &StatsData) -> Vec<u32> {
        learned_ids(self.learn_after_level_up_gains(role, level, data))
    }

    pub(crate) fn learn_after_level_up_gains(
        &mut self,
        role: i32,
        level: i32,
        data: &StatsData,
    ) -> Vec<MagicGain> {
        self.victory_gains(role, level, data, true, &mut MagicCatalogCursor::default())
    }

    pub(crate) fn victory_gains(
        &mut self,
        role: i32,
        level: i32,
        data: &StatsData,
        leveled_up: bool,
        cursor: &mut MagicCatalogCursor,
    ) -> Vec<MagicGain> {
        let Some(index) = usize::try_from(role).ok().filter(|&r| r < 5) else {
            return vec![];
        };
        let mut learned = vec![];
        if leveled_up {
            for definition in data.magics() {
                if definition.kind == 0
                    && definition.usable_by[index]
                    && definition.learning_level != 0
                    && level >= i32::from(definition.learning_level)
                    && self.learn_new(role, definition.id, data)
                {
                    learned.push(MagicGain::Learned(definition.id));
                }
            }
        }
        learned.extend(self.refresh_catalog(role, level, data, cursor));
        learned
    }

    /// Native 0x4fae8d..0x4fb328 evaluates recorded uses and prerequisites.
    /// It does not cast spells or manufacture usage credit.
    pub fn refresh_spell_learning(&mut self, role: i32, level: i32, data: &StatsData) -> Vec<u32> {
        learned_ids(self.refresh_spell_learning_gains(role, level, data))
    }

    pub(crate) fn refresh_spell_learning_gains(
        &mut self,
        role: i32,
        level: i32,
        data: &StatsData,
    ) -> Vec<MagicGain> {
        self.victory_gains(role, level, data, false, &mut MagicCatalogCursor::default())
    }

    fn refresh_catalog(
        &mut self,
        role: i32,
        level: i32,
        data: &StatsData,
        cursor: &mut MagicCatalogCursor,
    ) -> Vec<MagicGain> {
        let Some(index) = usize::try_from(role).ok().filter(|&r| r < 5) else {
            return vec![];
        };
        let in_catalog = |definition: &fileformats::pal3::gdb::MagicDefinition| {
            matches!(definition.kind, 1..=3)
                && definition.usable_by[index]
                && definition.elements.iter().any(|&element| element)
        };
        let mut catalog: Vec<_> = data.magics().filter(|d| in_catalog(d)).collect();
        let group = |d: &fileformats::pal3::gdb::MagicDefinition| {
            if d.elements.iter().filter(|&&element| element).count() > 1 {
                5
            } else {
                [0, 1, 3, 2, 4]
                    .iter()
                    .position(|&element| d.elements[element])
                    .unwrap()
            }
        };
        catalog.sort_by_key(|d| (group(d), d.id));
        // 0x40ec20 packs each elemental row independently before sorting.
        let mut counts = [0usize; 6];
        let mut slots = [0u32; 48];
        for definition in &catalog {
            let row = group(definition);
            if counts[row] < 8 {
                slots[row * 8 + counts[row]] = definition.id;
                counts[row] += 1;
            }
        }
        let mut learned = vec![];
        loop {
            for definition in &catalog {
                let Some(progress) = self.learned[index].get_mut(&definition.id) else {
                    continue;
                };
                if progress.level < 3
                    && progress.uses >= definition.proficiency_uses[progress.level as usize]
                {
                    if let Some(rank) = (0..3)
                        .rev()
                        .find(|&rank| progress.uses >= definition.proficiency_uses[rank])
                    {
                        progress.level = rank as u8 + 1;
                        learned.push(MagicGain::Rank {
                            spell: definition.id,
                            level: progress.level + 1,
                        });
                    }
                }
            }
            for definition in &catalog {
                let Some(rank) = self
                    .progress(role, definition.id)
                    .map(|p| u16::from(p.level) + 1)
                else {
                    continue;
                };
                for recipe in &definition.mixed_recipes {
                    if recipe.spell != 0
                        && recipe.other_spell != 0
                        && rank >= u16::from(recipe.source_rank)
                        && level >= i32::from(recipe.character_level)
                        && cursor.locate(&slots, recipe.other_spell)
                        && self
                            .progress(role, recipe.other_spell)
                            .is_some_and(|p| u16::from(p.level) + 1 >= u16::from(recipe.other_rank))
                        && cursor.locate(&slots, recipe.spell)
                    {
                        if self.learn_new(role, recipe.spell, data) {
                            learned.push(MagicGain::Learned(recipe.spell));
                        }
                    }
                }
            }
            let mut successor_learned = false;
            for definition in &catalog {
                let Some(rank) = self
                    .progress(role, definition.id)
                    .map(|p| u16::from(p.level) + 1)
                else {
                    continue;
                };
                if definition.successor != 0
                    && rank >= u16::from(definition.successor_rank)
                    && level >= i32::from(definition.learning_level)
                {
                    // 0x4fb257 ignores failure. A prior successful lookup can
                    // select a different spell, e.g. 319 for Jing Tian's 313.
                    // Never use uninitialized coordinates or a vacant slot.
                    cursor.locate(&slots, definition.successor);
                    if let Some(id) = cursor.0.map(|position| slots[position])
                        && id != 0
                        && self.learn_new(role, id, data)
                    {
                        learned.push(MagicGain::Learned(id));
                        successor_learned = true;
                    }
                }
            }
            // The original repeats only after a newly learned successor;
            // mixed-spell learning alone does not restart the pass.
            if !successor_learned {
                break;
            }
        }
        learned
    }
}

fn learned_ids(gains: Vec<MagicGain>) -> Vec<u32> {
    gains
        .into_iter()
        .filter_map(|gain| match gain {
            MagicGain::Learned(id) => Some(id),
            MagicGain::Rank { .. } => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        loaders::stats::test_data_with_magic, states::persistent_state::PersistentState,
    };
    use fileformats::pal3::gdb::MagicDefinition;

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_SETTLEMENT_GAINS_ORACLE"]
    fn original_automatic_gain_order_matches_rank_recipe_and_successor_passes() {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SETTLEMENT_GAINS_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for (index, case) in oracle["learning"].as_array().unwrap().iter().enumerate() {
            if case["unsafe_successor"].as_bool().unwrap_or(false) {
                continue;
            }
            let role = case["role"].as_i64().unwrap() as i32;
            let level = case["level"].as_i64().unwrap() as i32;
            let mut state = MagicState {
                learned: Default::default(),
            };
            for (id, progress) in case["learned"].as_object().unwrap() {
                let id = id.parse().unwrap();
                assert!(state.learn(role, id, &data));
                state.learned[role as usize].insert(
                    id,
                    SpellProgress {
                        level: progress[0].as_u64().unwrap() as u8,
                        uses: progress[1].as_u64().unwrap() as u8,
                    },
                );
            }
            let gains = if case["mode"] == "level_up" {
                state.learn_after_level_up_gains(role, level, &data)
            } else {
                state.refresh_spell_learning_gains(role, level, &data)
            };
            let gains: Vec<_> = gains
                .into_iter()
                .map(|gain| match gain {
                    MagicGain::Learned(spell) => serde_json::json!(["learned", role, spell]),
                    MagicGain::Rank { spell, level } => {
                        serde_json::json!(["rank", role, spell, level])
                    }
                })
                .collect();
            assert_eq!(
                serde_json::json!(gains),
                case["gains"],
                "case {index}: {case}"
            );
            let progress: BTreeMap<_, _> = state.learned[role as usize]
                .iter()
                .map(|(&id, p)| (id, [p.level, p.uses]))
                .collect();
            assert_eq!(
                serde_json::to_value(progress).unwrap(),
                case["result"],
                "case {index}"
            );
        }
    }

    #[test]
    #[ignore = "requires original PAL3 assets and PAL3_AUTO_MAGIC_ORACLE"]
    fn original_automatic_learning_matches_native_rules() {
        use common::store_ext::StoreExt2;
        #[derive(Deserialize)]
        struct Case {
            mode: String,
            role: i32,
            level: i32,
            learned: BTreeMap<u32, [u8; 2]>,
            result: BTreeMap<u32, [u8; 2]>,
            #[serde(default)]
            unsafe_successor: bool,
        }
        #[derive(Deserialize)]
        struct Oracle {
            cases: Vec<Case>,
        }
        let path = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(path, None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let oracle: Oracle = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_AUTO_MAGIC_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        let mut compared = 0;
        let mut undefined = 0;
        for (index, case) in oracle.cases.into_iter().enumerate() {
            if case.unsafe_successor {
                undefined += 1;
                continue;
            }
            compared += 1;
            let mut state = MagicState {
                learned: Default::default(),
            };
            for (&id, &[level, uses]) in &case.learned {
                assert!(state.learn(case.role, id, &data));
                *state.learned[case.role as usize].get_mut(&id).unwrap() =
                    SpellProgress { level, uses };
            }
            match case.mode.as_str() {
                "script" => {
                    state.learn_from_script_level(case.role, case.level, &data);
                }
                "level_up" => {
                    state.learn_after_level_up(case.role, case.level, &data);
                }
                "spells" => {
                    state.refresh_spell_learning(case.role, case.level, &data);
                }
                _ => panic!("Unknown original oracle mode"),
            }
            let actual: BTreeMap<_, _> = state.learned[case.role as usize]
                .iter()
                .map(|(&id, p)| (id, [p.level, p.uses]))
                .collect();
            assert_eq!(
                actual, case.result,
                "original case {index}, {}, role {}, level {}, seed {:?}",
                case.mode, case.role, case.level, case.learned
            );
        }
        assert!(compared > 0);
        eprintln!(
            "Compared {compared} defined original cases; {undefined} original cases have undefined successor slots"
        );
    }

    fn learning_data() -> StatsData {
        use fileformats::pal3::gdb::MagicRecipe;
        let starter = MagicDefinition {
            id: 301,
            kind: 2,
            elements: [false, false, true, false, false],
            usable_by: [true, false, false, false, false],
            proficiency_uses: [15, 30, 45],
            learning_level: 4,
            successor_rank: 2,
            successor: 302,
            ..Default::default()
        };
        let mut warm = MagicDefinition {
            id: 302,
            proficiency_uses: [20, 35, 45],
            learning_level: 5,
            successor: 303,
            ..starter.clone()
        };
        warm.mixed_recipes[0] = MagicRecipe {
            spell: 326,
            other_spell: 316,
            source_rank: 3,
            other_rank: 2,
            character_level: 35,
        };
        let mut definitions = vec![
            starter.clone(),
            warm,
            MagicDefinition {
                id: 303,
                successor: 0,
                ..starter.clone()
            },
            MagicDefinition {
                id: 316,
                elements: [true, false, false, false, false],
                successor: 0,
                ..starter.clone()
            },
            MagicDefinition {
                id: 326,
                elements: [true, false, true, false, false],
                proficiency_uses: [5, 10, 15],
                successor: 0,
                ..starter.clone()
            },
            MagicDefinition {
                id: 313,
                elements: [false, false, false, true, false],
                learning_level: 25,
                successor_rank: 3,
                successor: 314,
                ..starter.clone()
            },
            MagicDefinition {
                id: 314,
                elements: [false, false, false, true, false],
                usable_by: [false, false, true, false, false],
                successor: 0,
                ..starter
            },
        ];
        for (id, learning_level, role) in [
            (4101, 0, 0),
            (4102, 4, 0),
            (4105, 44, 0),
            (4106, 58, 0),
            (4202, 15, 1),
        ] {
            definitions.push(MagicDefinition {
                id,
                kind: 0,
                learning_level,
                usable_by: std::array::from_fn(|i| i == role),
                ..Default::default()
            });
        }
        test_data_with_magic(&definitions)
    }

    #[test]
    fn level_learning_keeps_script_schedule_distinct_from_ordinary_level_up() {
        let data = learning_data();
        let mut ordinary = MagicState::default();
        assert!(ordinary.learn_after_level_up(0, 3, &data).is_empty());
        assert_eq!(ordinary.learn_after_level_up(0, 4, &data), [4102]);
        assert!(ordinary.progress(0, 4101).is_none());
        assert_eq!(ordinary.learn_after_level_up(0, 58, &data), [4105, 4106]);
        assert!(ordinary.learn_after_level_up(0, 99, &data).is_empty());
        let mut script = MagicState::default();
        assert_eq!(script.learn_from_script_level(0, 58, &data), [4102, 4105]);
        assert!(script.progress(0, 4106).is_none());
        assert!(script.progress(0, 4202).is_none());
        let before = serde_json::to_string(&script).unwrap();
        assert!(script.learn_from_script_level(-1, 99, &data).is_empty());
        assert!(script.learn_after_level_up(5, 99, &data).is_empty());
        assert_eq!(serde_json::to_string(&script).unwrap(), before);
    }

    #[test]
    fn battle_gain_events_keep_skills_ranks_recipes_and_successors_in_native_order() {
        let data = learning_data();
        let mut magic = MagicState::default();
        magic.learned[0].insert(301, SpellProgress { level: 0, uses: 45 });
        magic.learned[0].insert(302, SpellProgress { level: 2, uses: 45 });
        magic.learned[0].insert(316, SpellProgress { level: 1, uses: 0 });
        assert_eq!(
            magic.learn_after_level_up_gains(0, 35, &data),
            [
                MagicGain::Learned(4102),
                MagicGain::Rank {
                    spell: 301,
                    level: 4
                },
                MagicGain::Rank {
                    spell: 302,
                    level: 4
                },
                MagicGain::Learned(326),
                MagicGain::Learned(303),
            ]
        );
        assert!(magic.refresh_spell_learning_gains(0, 35, &data).is_empty());
        assert_eq!(magic.progress(0, 326).unwrap(), &SpellProgress::default());
        assert_eq!(magic.progress(0, 303).unwrap(), &SpellProgress::default());
    }

    #[test]
    fn elemental_learning_requires_proficiency_and_level_without_creating_usage_credit() {
        let data = learning_data();
        let mut magic = MagicState::default();
        assert!(magic.refresh_spell_learning(0, 99, &data).is_empty());
        magic.learned[0].get_mut(&301).unwrap().uses = 14;
        assert!(magic.refresh_spell_learning(0, 4, &data).is_empty());
        magic.learned[0].get_mut(&301).unwrap().uses = 15;
        assert!(magic.refresh_spell_learning(0, 3, &data).is_empty());
        assert_eq!(magic.refresh_spell_learning(0, 4, &data), [302]);
        let progress = magic.progress(0, 301).unwrap();
        assert_eq!((progress.level, progress.uses), (1, 15));
        *magic.learned[0].get_mut(&302).unwrap() = SpellProgress { level: 2, uses: 19 };
        assert!(magic.refresh_spell_learning(0, 4, &data).is_empty());
        assert_eq!(magic.refresh_spell_learning(0, 5, &data), [303]);
        let progress = magic.progress(0, 302).unwrap();
        assert_eq!((progress.level, progress.uses), (2, 19));
        assert!(magic.refresh_spell_learning(0, 99, &data).is_empty());
    }

    #[test]
    fn mixed_learning_checks_both_owned_spells_ranks_and_character_level() {
        let data = learning_data();
        let mut magic = MagicState::default();
        magic.learn(0, 302, &data);
        magic.learn(0, 316, &data);
        magic.learned[0].get_mut(&302).unwrap().level = 2;
        assert!(
            magic
                .refresh_spell_learning(0, 35, &data)
                .iter()
                .all(|&id| id != 326)
        );
        magic.learned[0].get_mut(&316).unwrap().level = 1;
        assert!(
            magic
                .refresh_spell_learning(0, 34, &data)
                .iter()
                .all(|&id| id != 326)
        );
        assert_eq!(magic.refresh_spell_learning(0, 35, &data), [326]);
        *magic.learned[0].get_mut(&326).unwrap() = SpellProgress { level: 2, uses: 7 };
        assert!(magic.refresh_spell_learning(0, 99, &data).is_empty());
        let progress = magic.progress(0, 326).unwrap();
        assert_eq!((progress.level, progress.uses), (2, 7));
    }

    #[test]
    fn unavailable_successor_never_grants_an_unrelated_catalog_slot() {
        let data = learning_data();
        let mut magic = MagicState::default();
        magic.learn(0, 313, &data);
        *magic.learned[0].get_mut(&313).unwrap() = SpellProgress {
            level: 3,
            uses: 255,
        };
        assert!(magic.refresh_spell_learning(0, 99, &data).is_empty());
        assert!(magic.progress(0, 314).is_none());
        assert!(magic.progress(0, 316).is_none());
    }

    #[test]
    fn ordinary_level_hooks_preserve_injuries_exp_and_saved_learning() {
        use crate::openpal3::states::stats::Resource;
        let data = learning_data();
        let mut state = PersistentState::new("test".into());
        state.stats_mut().set_resource(0, Resource::Hp, 8, &data);
        state.stats_mut().set_resource(0, Resource::Mp, 3, &data);
        for _ in 0..3 {
            assert!(state.advance_level(0, &data));
        }
        assert!(state.magic().progress(0, 4102).is_some());
        state.magic_mut().learned[0].get_mut(&301).unwrap().uses = 15;
        assert!(state.advance_level(0, &data));
        assert!(state.magic().progress(0, 302).is_some());
        let character = state.stats().character(0).unwrap();
        assert_eq!(
            (
                character.experience(),
                character.current().hp,
                character.current().mp
            ),
            (0, 8, 3)
        );
        let restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_string(state.magic()).unwrap(),
            serde_json::to_string(restored.magic()).unwrap()
        );
        assert!(!state.advance_level(-1, &data));
    }

    #[test]
    fn averaging_learns_only_after_native_setter_runs_even_without_a_level_increase() {
        let data = learning_data();
        let mut state = PersistentState::new("test".into());
        while state.stats().character(0).unwrap().level() < 60 {
            state.stats_mut().advance_level(0, &data);
        }
        *state.magic_mut().learned[0].get_mut(&301).unwrap() = SpellProgress { level: 1, uses: 15 };
        assert!(state.average_level(0, 0, &data));
        assert!(
            state.magic().progress(0, 4102).is_none(),
            "No other party members means no setter"
        );
        state.party_mut().set_in_team(1, true);
        assert!(state.average_level(0, 0, &data));
        assert_eq!(state.stats().character(0).unwrap().level(), 60);
        assert!(state.magic().progress(0, 4102).is_some());
        assert!(state.magic().progress(0, 4105).is_some());
        assert!(state.magic().progress(0, 4106).is_none());
        assert!(
            state.magic().progress(0, 302).is_none(),
            "Script-level path does not run elemental learning"
        );
    }

    fn data() -> StatsData {
        test_data_with_magic(&[
            MagicDefinition {
                id: 306,
                kind: 2,
                elements: [false, true, false, false, false],
                usable_by: [true, true, false, true, true],
                ..Default::default()
            },
            MagicDefinition {
                id: 4101,
                kind: 0,
                usable_by: [true, false, false, false, false],
                ..Default::default()
            },
            MagicDefinition {
                id: 2209,
                kind: 4,
                usable_by: [true; 5],
                ..Default::default()
            },
        ])
    }

    #[test]
    fn script_grants_validate_catalog_roles_and_preserve_duplicate_proficiency() {
        let data = data();
        let mut magic = MagicState::default();
        assert!(magic.learn(0, 306, &data));
        assert!(magic.learn(0, 4101, &data));
        *magic.learned[0].get_mut(&306).unwrap() = SpellProgress { level: 3, uses: 27 };
        assert!(magic.learn(0, 306, &data));
        let progress = magic.progress(0, 306).unwrap();
        assert_eq!((progress.level, progress.uses), (3, 27));
        let before = serde_json::to_string(&magic).unwrap();
        for (role, id) in [
            (-1, 306),
            (5, 306),
            (2, 306),
            (1, 4101),
            (0, 999),
            (0, 2209),
        ] {
            assert!(!magic.learn(role, id, &data));
        }
        assert!(magic.progress(-1, 306).is_none());
        assert!(magic.progress(5, 306).is_none());
        assert_eq!(serde_json::to_string(&magic).unwrap(), before);
    }

    #[test]
    fn saved_skill_ownership_roundtrips_and_old_saves_get_only_native_baseline() {
        let mut state = PersistentState::new("test".into());
        assert!(state.magic_mut().learn(1, 306, &data()));
        assert!(state.magic_mut().learn(0, 4101, &data()));
        *state.magic_mut().learned[1].get_mut(&306).unwrap() = SpellProgress { level: 2, uses: 19 };
        let mut json = serde_json::to_value(&state).unwrap();
        let restored: PersistentState = serde_json::from_value(json.clone()).unwrap();
        assert!(restored.magic().progress(0, 4101).is_some());
        let progress = restored.magic().progress(1, 306).unwrap();
        assert_eq!((progress.level, progress.uses), (2, 19));
        json.as_object_mut().unwrap().remove("magic");
        let restored: PersistentState = serde_json::from_value(json).unwrap();
        assert!(restored.magic().progress(0, 301).is_some());
        assert!(restored.magic().progress(0, 4101).is_none());
        assert!(restored.magic().progress(1, 306).is_none());
        for role in 1..5 {
            assert!(restored.magic().learned[role].is_empty());
        }
    }
}
