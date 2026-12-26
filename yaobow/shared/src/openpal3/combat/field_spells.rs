//! Inventory-screen casting, 0x48c610 → 0x48c9a0 → 0x4890a0.
//! In the PAL3 table the only positive field amounts are HP. The only
//! field condition checks concern the first five entries (poisons).
//! No battle actor, preparation time, resistance, combo or reward is involved.

use super::{CombatRng, native_integer};
use crate::openpal3::{loaders::stats::StatsData, states::persistent_state::PersistentState};
use fileformats::pal3::gdb::MagicDefinition;

#[derive(Debug)]
pub(crate) struct FieldSpell<'a> {
    spell: &'a MagicDefinition,
    eligible: i32,
    hint: i32,
    coins: i32,
    healing: [i32; 5],
    ready: bool,
}

impl<'a> FieldSpell<'a> {
    pub fn select(
        state: &PersistentState,
        data: &'a StatsData,
        caster: i32,
        id: i32,
    ) -> Option<Self> {
        let spell = data.magic(u32::try_from(id).ok()?)?;
        if !state.party().contains(caster)
            || !spell.usable_by[caster as usize]
            || state.magic().progress(caster, spell.id).is_none()
            || !matches!(spell.kind, 0..=3)
            || !matches!(spell.target_mode, 1 | 2)
            || (spell.resource_amounts[0] <= 0 && spell.conditions[..5].iter().all(|&x| x == 0))
        {
            return None;
        }
        let source = state.stats().character(caster)?;
        let mut eligible = 0;
        let mut hint = -1;
        let mut highest = 0;
        let mut healing = [0; 5];
        let mut coins = 0;
        for role in state.party().members() {
            let member = state.stats().character(role)?;
            let missing = state.stats().attributes(role, data)?.hp - member.current().hp;
            let mut score = if spell.resource_amounts[0] > 0 {
                missing
            } else {
                0
            };
            for (&poison, &change) in member.poisons().iter().zip(&spell.conditions) {
                if change != 0 {
                    score += i32::from(poison);
                }
            }
            if score <= 0 {
                continue;
            }
            eligible |= 1 << role;
            if score > highest {
                highest = score;
                hint = role;
            }
            if spell.prerequisite == 10 {
                let cost = missing.min(source.level() * 2 + 40);
                healing[role as usize] = cost;
                coins += cost;
            }
        }
        let ready = eligible != 0
            && source.current().qi >= spell.qi_cost
            && source.current().mp >= spell.mp_cost
            && (spell.prerequisite != 10 || (coins > 0 && state.money() >= coins));
        if spell.target_mode == 2 {
            hint = -1;
        }
        Some(Self {
            spell,
            eligible,
            hint,
            coins,
            healing,
            ready,
        })
    }

    /// The field UI can highlight a spell that the second gate will refuse.
    pub fn value(&self, field: i32) -> i32 {
        match field {
            0 => i32::from(self.spell.target_mode),
            1 if self.ready => self.eligible,
            2 => self.spell.qi_cost,
            3 => self.spell.mp_cost,
            4 => self.coins,
            5 if self.ready && self.hint >= 0 => 1 << self.hint,
            5 if self.ready => self.eligible,
            _ => 0,
        }
    }
}

/// 0x489461 and 0x489759 use the level-scaled amount even on the two
/// percentage-marked skills. The fluctuation is 0x489030, in CRT order.
fn gain(level: i32, amount: i16, rng: &mut CombatRng) -> i32 {
    let base = (f64::from(level) * f64::from(0.05_f32) * f64::from(amount) * 1.5) as i32;
    let width = native_integer(base as f32 * 0.1);
    if width <= 0 {
        return base;
    }
    let shift = (rng.next_u15() % width as u32) as i32;
    if rng.next_u15() & 1023 < 512 {
        base - shift
    } else {
        base + shift
    }
}

/// Recheck the caster, membership, costs and recipients together at release.
/// Returns -1 for rejection, 0 for a cast, or the newly learned successor.
pub(crate) fn cast(
    state: &mut PersistentState,
    data: &StatsData,
    caster: i32,
    id: i32,
    target: i32,
    rng: &mut CombatRng,
) -> i32 {
    let Some(plan) = FieldSpell::select(state, data, caster, id) else {
        return -1;
    };
    let spell = plan.spell;
    let source = state.stats().character(caster).unwrap();
    let level = source.level();
    if !plan.ready
        || source.base().qi < spell.qi_cost
        || source.base().mp < spell.mp_cost
        || (spell.prerequisite == 10 && state.money() < spell.prerequisite_value)
    {
        return -1;
    }
    let recipients = match spell.target_mode {
        1 if state.party().contains(target) && plan.eligible & (1 << target) != 0 => 1 << target,
        2 if target == -1 || state.party().contains(target) => plan.eligible,
        _ => return -1,
    };
    for role in 0..5 {
        if recipients & (1 << role) == 0 {
            continue;
        }
        let hp = if spell.prerequisite == 10 {
            plan.healing[role as usize]
        } else {
            gain(level, spell.resource_amounts[0], rng)
        };
        let max = state.stats().attributes(role, data).unwrap().hp;
        let mut current = state.stats().character(role).unwrap().current();
        current.hp = current.hp.saturating_add(hp).clamp(0, max.max(0));
        state
            .stats_mut()
            .set_battle_resources(role as usize, current);
        for (index, &change) in spell.conditions[..5].iter().enumerate() {
            if change >= 2 {
                state.stats_mut().set_poison(role, index, 0);
            }
        }
    }
    if spell.prerequisite == 10 {
        state.add_money(-plan.coins);
    }
    let mut current = state.stats().character(caster).unwrap().current();
    current.qi -= spell.qi_cost;
    current.mp -= spell.mp_cost;
    state
        .stats_mut()
        .set_battle_resources(caster as usize, current);
    state
        .magic_mut()
        .record_field_cast(caster, spell.id, level, data)
        .unwrap_or(0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::store_ext::StoreExt2;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Deserialize)]
    struct Sample {
        skill: i32,
        role: i32,
        level: i32,
        mask: u8,
        hp: [i32; 5],
        qi: i32,
        mp: i32,
        money: i32,
        rank: u8,
        uses: u8,
        seed: u32,
        poisoned: bool,
        ready: bool,
        hint: Option<i32>,
        target: Option<i32>,
        used: bool,
        after: [[i32; 3]; 5],
        poison: [u8; 5],
        gold: i32,
        known: Vec<[u32; 3]>,
        draws: u32,
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_FIELD_ORACLE from pal3_party_field.py"]
    fn pc_field_spell_selection_payment_and_promotion() {
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let raw = std::fs::read(std::env::var("PAL3_FIELD_ORACLE").unwrap()).unwrap();
        let rows: Vec<Sample> = serde_json::from_slice(&raw).unwrap();
        let mut available = std::collections::BTreeSet::new();
        for row in rows {
            let mut state = PersistentState::new("OpenPAL3".into());
            state.set_battle_money(row.money);
            let mut stats = serde_json::to_value(state.stats()).unwrap();
            for role in 0..5 {
                state
                    .party_mut()
                    .set_in_team(role as i32, row.mask & (1 << role) != 0);
                let member = &mut stats["characters"][role];
                member["level"] = json!(row.level);
                member["equipment"] = json!([null, null, null, null, null, null]);
                member["base"]["hp"] = json!(1000);
                member["base"]["qi"] = json!(100);
                member["base"]["mp"] = json!(100);
                member["current"] = json!({"hp":row.hp[role],"qi":row.qi,"mp":row.mp});
            }
            if row.poisoned {
                stats["characters"][1]["poisons"] = json!([1, 0, 3, 0, 5]);
            }
            *state.stats_mut() = serde_json::from_value(stats).unwrap();
            let mut magic = json!({"learned":[{},{},{},{},{}]});
            magic["learned"][row.role as usize][row.skill.to_string()] =
                json!({"level":row.rank-1,"uses":row.uses});
            *state.magic_mut() = serde_json::from_value(magic).unwrap();
            let mut rng = CombatRng::new(row.seed);
            let select = FieldSpell::select(&state, &data, row.role, row.skill);
            assert_eq!(
                select.as_ref().is_some_and(|p| p.ready),
                row.ready,
                "{}",
                row.skill
            );
            if let Some(hint) = row.hint {
                assert_eq!(select.unwrap().hint, hint, "{}", row.skill);
            }
            let result = cast(
                &mut state,
                &data,
                row.role,
                row.skill,
                row.target.unwrap_or(-1),
                &mut rng,
            );
            assert_eq!(result >= 0, row.used, "{}", row.skill);
            if row.used {
                available.insert(row.skill);
            }
            assert_eq!(rng.draws(), row.draws, "{}", row.skill);
            assert_eq!(state.money(), row.gold);
            assert_eq!(state.stats().character(1).unwrap().poisons(), &row.poison);
            for (role, expected) in row.after.iter().enumerate() {
                let res = state.stats().character(role as i32).unwrap().current();
                assert_eq!(
                    [res.hp, res.qi, res.mp],
                    *expected,
                    "{} → {role}",
                    row.skill
                );
            }
            let mut known: Vec<_> = data
                .magics()
                .filter_map(|m| {
                    state
                        .magic()
                        .progress(row.role, m.id)
                        .map(|p| [m.id, u32::from(p.level) + 1, u32::from(p.uses)])
                })
                .collect();
            known.sort();
            assert_eq!(known, row.known);
        }
        assert_eq!(
            available.into_iter().collect::<Vec<_>>(),
            [302, 318, 320, 324, 326, 328, 4102, 4202, 4203, 4204]
        );
    }
}
