//! 0x4f17c0 reserves a group at impact. The ledger write precedes group
//! playback. Group 28 only publishes the label and never grants a second copy.
use super::*;
use crate::openpal3::combat::{
    ending_group::GROUP_CAPACITY,
    ending_rewards::{RewardLabels, TheftNotices},
    loot::TheftReport,
};

#[derive(Default)]
pub(super) struct TheftPresentation {
    notices: TheftNotices,
    labels: Option<RewardLabels>,
}

impl BattlePresentationHost {
    pub(in crate::openpal3::combat) fn theft_notice(&self) -> Option<&str> {
        self.theft.notices.text()
    }

    // Count dispatch groups, not actor handles or queue cells. Group 14
    // can retire one scan before the command polling it is removed.
    pub(in crate::openpal3::combat) fn occupied_groups(&self) -> usize {
        self.theft.notices.active_count()
            + self.commands.battle().feedback.occupied()
            + self.escape.group_count()
            + self.revival_count()
            + self.departures.iter().flatten().count()
            + self.melees.iter().flatten().count()
            + self.melee_tails.iter().flatten().count()
            + self.guards.iter().flatten().count()
            + self
                .casts
                .iter()
                .flatten()
                .filter(|cast| cast.group_state().0)
                .count()
            + usize::from(self.commands.battle().protection_active())
            + self.idle_reactions.iter().flatten().count()
            + self
                .status_opacity
                .iter()
                .flatten()
                .filter(|fade| fade.active())
                .count()
            + self
                .victory_opacity
                .iter()
                .flatten()
                .flatten()
                .filter(|fade| fade.active())
                .count()
            + self.ending.as_ref().map_or(0, |g| {
                g.terminal_signals(self.commands.rounds())
                    .active_presentations as usize
            })
    }

    pub(super) fn free_notice_groups(&self) -> usize {
        GROUP_CAPACITY.saturating_sub(self.occupied_groups())
    }

    pub(super) fn theft_group_count(&self) -> usize {
        self.theft.notices.active_count()
    }

    pub(super) fn cancel_victory_notices(&mut self) {
        // 0x4f8af0 calls 0x4fcd50 once per occupied party slot. Group
        // 28 uses source field 0 even when another character stole.
        if self.commands.battle().actor(0).is_some() {
            self.theft.notices.cancel_all();
        }
    }

    pub(super) fn present_theft(&mut self, report: TheftReport) -> Result<()> {
        if !report.presented {
            return Ok(());
        }
        if self.theft.labels.is_none() {
            self.theft.labels = Some(RewardLabels::load(
                self.trial_assets
                    .as_deref()
                    .context("Missing reward labels for theft")?,
            )?);
        }
        let (data, _) = self
            .trial_casting
            .as_ref()
            .context("Missing stolen item data")?;
        self.theft
            .notices
            .publish(report, self.theft.labels.as_ref().unwrap(), data, self.time)?;
        Ok(())
    }

    pub(super) fn scan_theft_groups(&mut self, input: EndingUiInput) -> Result<()> {
        if self.theft.notices.active_count() != 0 {
            self.theft.notices.advance_to(self.time, input)?;
        }
        Ok(())
    }
}
