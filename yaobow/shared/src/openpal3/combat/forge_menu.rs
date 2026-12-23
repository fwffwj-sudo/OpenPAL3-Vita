//! Field-menu ownership of a purification. Only close/confirm touch the world.
//! Keep one snapshot, including the learned catalog and the live charge, so
//! a load or an external inventory change cannot be overwritten by a preview.

use super::{ForgeControls, ForgeSession, ForgeState, MAX_POINTS, STONE, SWORD};
use crate::openpal3::{
    combat::settlement::BattleFields,
    loaders::stats::StatsData,
    states::{inventory::ItemStack, persistent_state::PersistentState},
};
use std::rc::Rc;

pub(crate) struct ForgeDraft {
    before: BattleFields,
    pub session: ForgeSession<Rc<StatsData>>,
}

fn equipped(state: &PersistentState) -> u32 {
    state
        .stats()
        .character(0)
        .and_then(|c| c.equipment()[5])
        .unwrap_or(0)
}

impl ForgeDraft {
    pub fn start(
        state: &mut PersistentState,
        data: Rc<StatsData>,
        element: i32,
        side: i32,
    ) -> Option<Self> {
        let controls = ForgeControls {
            equipped_weapon: equipped(state),
            panel_active: state.sword_enabled(),
            buttons_enabled: true,
            visible_side: u8::try_from(side).ok()?,
        };
        let before = state.battle_fields();
        let mut session = ForgeSession::new(before.stats.sword_state(), &before.inventory, data);
        if !session.select(controls, u8::try_from(element).ok()?, controls.visible_side) {
            // Only a marked face reaches the element write on rejection.
            if session.state().element != before.stats.sword_state().element {
                state.stats_mut().set_sword_state(session.state());
            }
            return None;
        }
        Some(Self { before, session })
    }

    pub fn finish(mut self, state: &mut PersistentState, confirm: bool) -> bool {
        if !state.sword_enabled()
            || equipped(state) != SWORD
            || (confirm && !self.session.confirm())
        {
            return false;
        }
        let (sword, bag) = self.session.close();
        let mut next = self.before.clone();
        next.stats.set_sword_state(sword);
        next.inventory = bag;
        state.commit_battle_fields(&self.before, next).is_ok()
    }

    pub fn phase(&self) -> i32 {
        if self.session.pending.is_some() { 2 } else { 1 }
    }

    pub fn row(&self, reserved: bool, row: i32, field: i32) -> i32 {
        let data = &self.session.data;
        let stacks = if reserved {
            self.session.selected()
        } else {
            self.session.inventory().stacks()
        };
        let mut material = stacks.iter().filter(|s| {
            reserved
                || (s.count > 0
                    && data.item(s.id).is_some_and(|item| {
                        matches!(item.category, 7..=11)
                            && (1..=MAX_POINTS).contains(&item.forge_points)
                    }))
        });
        if row == -1 {
            return material.count() as i32;
        }
        let Some(&ItemStack { id, count }) =
            usize::try_from(row).ok().and_then(|i| material.nth(i))
        else {
            return 0;
        };
        match field {
            0 => id as i32,
            1 => count,
            2 => data.item(id).map_or(0, |item| item.forge_points),
            _ => 0,
        }
    }
}

pub(crate) fn sword_value(
    state: &PersistentState,
    draft: Option<&ForgeDraft>,
    field: i32,
    preview: bool,
) -> i32 {
    let sword = if preview {
        draft.and_then(|d| d.session.pending).map(|p| p.result)
    } else {
        None
    }
    .unwrap_or_else(|| state.stats().sword_state());
    match field {
        0 => sword.attack_bonus,
        1 => sword.charge.spell_id as i32,
        2 => sword.charge.gain_per_marker,
        3 => draft.map_or(sword.element, |d| d.session.state().element) as i32,
        4 => sword.cultivation,
        5 => state.inventory().quantity(STONE),
        6 => draft.map_or(0, |d| d.session.points()),
        7 => draft.map_or(0, ForgeDraft::phase),
        8 => i32::from(equipped(state) == SWORD),
        9 => draft.and_then(|d| d.session.side).map_or(-1, i32::from),
        10..=19 => face_marked(sword, field - 10),
        _ => 0,
    }
}

fn face_marked(sword: ForgeState, index: i32) -> i32 {
    let face = if index % 2 == 0 {
        sword.face_zero
    } else {
        sword.face_one
    };
    i32::from((face | sword.completed) & (1 << (index / 2)) != 0)
}
