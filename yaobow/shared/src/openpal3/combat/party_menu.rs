//! Display rows for the battle command menu. An enabled display row can
//! still fail submission, which also checks actor, stock and target state.
use super::*;
use crate::openpal3::{
    combat::{loot::recovery_candidate, party_support::catalog_row},
    loaders::stats::StatsData,
};
use fileformats::pal3::gdb::ItemDefinition;

pub(in crate::openpal3::combat) struct PartySpellRow<'a> {
    pub page: usize,
    pub spell: &'a MagicDefinition,
    pub rank: u8,
    pub uses: u8,
    pub enabled: bool,
}

pub(in crate::openpal3::combat) struct PartyItemRow<'a> {
    pub page: usize,
    pub item: &'a ItemDefinition,
    pub count: i32,
    pub remaining: Option<u8>,
    pub enabled: bool,
}

impl BattleState {
    /// 0x4f91b0, 0x4f9390. Read the battle copy of learned skills and uses.
    /// Skill rows have two columns. The third column of a spell contains
    /// its one-based rank and the number of uses, even when greyed out.
    pub(in crate::openpal3::combat) fn party_spell_rows<'a>(
        &self,
        data: &'a StatsData,
        magic: &MagicState,
        source: usize,
        skill: bool,
    ) -> Vec<PartySpellRow<'a>> {
        let mut rows = Vec::new();
        let Some(actor) = self.actor(source).filter(|_| source < 5) else {
            return rows;
        };
        let learned = self.party_magic.as_ref().unwrap_or(magic);
        for spell in data.magics() {
            if !spell.usable_by[source] || spell.kind > 3 || (spell.kind == 0) != skill {
                continue;
            }
            let Some(progress) = learned.progress(source as i32, spell.id) else {
                continue;
            };
            let v = &actor.vitals;
            let enough = if skill {
                v.current.qi >= spell.qi_cost
            } else {
                v.current.mp >= spell.mp_cost
            };
            rows.push(PartySpellRow {
                page: if skill { 0 } else { catalog_row(spell) },
                spell,
                rank: if skill {
                    1
                } else {
                    progress.level.saturating_add(1)
                },
                uses: if skill { 0 } else { progress.uses },
                enabled: v.enabled && enough && self.party_extra_resources(spell),
            });
        }
        rows.sort_by_key(|row| (row.page, row.spell.id));
        rows
    }

    /// 0x4f95f0 builds pages 14, 2 and 15 independently. 0x40d6b0(3)
    /// orders the working vector by unsigned ID without changing the main
    /// bag. Only exhausted pearls are greyed out by this list builder.
    pub(in crate::openpal3::combat) fn party_item_rows<'a>(
        &self,
        data: &'a StatsData,
    ) -> Vec<PartyItemRow<'a>> {
        let mut rows = Vec::new();
        for (id, count, remaining) in self.item_bag.menu_entries() {
            let Some(item) = data.item(id) else { continue };
            let condition = item.category == 1
                && item.conditions[..26]
                    .iter()
                    .enumerate()
                    .any(|(i, &n)| !matches!(i, 23 | 24) && matches!(n, 1 | 2));
            let pages = [recovery_candidate(item), item.category == 2, condition];
            for (page, included) in pages.into_iter().enumerate() {
                if included {
                    rows.push(PartyItemRow {
                        page,
                        item,
                        count,
                        remaining,
                        enabled: remaining != Some(0),
                    });
                }
            }
        }
        rows.sort_by_key(|row| (row.page, row.item.id));
        rows
    }
}
