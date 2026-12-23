//! Group 28 uses the same text widget as ordinary awards. Each accepted
//! theft creates an independent group. Presentation never credits a second
//! copy of money or items already granted by the battle transaction.

use super::super::{
    ending_group::{EndingGroup, GROUP_CAPACITY},
    ending_ui::EndingUiInput,
    loot::TheftReport,
};
use super::{Reward, RewardLabels, RewardNotice, StatsData};
use anyhow::{Result, bail};

struct NoticeGroup {
    group: EndingGroup,
    tasks: Vec<(RewardNotice, bool)>,
}

#[derive(Default)]
pub struct TheftNotices {
    slots: Vec<Option<NoticeGroup>>,
    text: Option<String>,
}

impl TheftNotices {
    pub fn active_count(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    /// 0x4fc700 logs a diagnostic at 246 entries but still searches all 256.
    /// Check in the allocation callback passed to StealPool::take, after
    /// deducting the pool and before applying any incoming grant.
    pub fn has_capacity(&self, other_groups: usize) -> bool {
        self.active_count().saturating_add(other_groups) < GROUP_CAPACITY
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// 0x4fcd50 sets the cancellation byte on existing tasks. Group 28
    /// stores owner slot 0 even when the actual thief is another actor.
    pub fn cancel_all(&mut self) {
        for entry in self.slots.iter_mut().flatten() {
            entry.group.cancel();
        }
    }

    /// 0x4f17c0 submits money before items and uses the same group if both
    /// succeeded. A failed allocation consumes the pool without a notice.
    pub fn publish(
        &mut self,
        report: TheftReport,
        labels: &RewardLabels,
        data: &StatsData,
        now: f32,
    ) -> Result<bool> {
        if !report.presented {
            return Ok(false);
        }
        if !self.has_capacity(0) {
            bail!("Theft allocation was not reserved");
        }
        let mut tasks = Vec::with_capacity(2);
        for reward in [
            (report.money > 0).then_some(Reward::Money(report.money)),
            report.item.map(|(id, count)| Reward::Item { id, count }),
        ]
        .into_iter()
        .flatten()
        {
            tasks.push((
                RewardNotice::create(reward, labels, data, now, Some(2.))?,
                false,
            ));
        }
        if tasks.is_empty() {
            bail!("Missing payload for theft notice")
        }
        let group = EndingGroup::new(now, &[-1., -1.][..tasks.len()])?;
        let entry = Some(NoticeGroup { group, tasks });
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.is_none()) {
            *slot = entry;
        } else {
            self.slots.push(entry);
        }
        Ok(true)
    }

    /// Group order also determines which write to widget 7 is visible.
    /// A hide always clears it, even after a different group showed a label.
    pub fn advance_to(&mut self, now: f32, input: EndingUiInput) -> Result<()> {
        self.scan(now, input, |_| {})
    }

    fn scan(
        &mut self,
        now: f32,
        input: EndingUiInput,
        mut observe: impl FnMut(Option<&str>),
    ) -> Result<()> {
        for slot in &mut self.slots {
            let Some(NoticeGroup { group, tasks }) = slot else {
                continue;
            };
            group.advance_to(now, input.cancelled, true, |index, start, cancelled| {
                let (notice, activated) = &mut tasks[index];
                if !*activated {
                    notice.activate_at(start)?;
                    *activated = true;
                }
                let step = notice.advance_to(now, EndingUiInput { cancelled, ..input }, true)?;
                if let Some(visible) = step.reward_notice {
                    self.text = visible.then(|| notice.text().to_owned());
                    observe(self.text.as_deref());
                }
                Ok(step.finished)
            })?;
            if !group.active() {
                *slot = None
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{CombatRng, loot::StealPool},
        loaders::stats::test_data_with_items,
        states::inventory::InventoryState,
    };
    use common::store_ext::StoreExt2;
    use fileformats::pal3::gdb::ItemDefinition;
    use serde::Deserialize;
    use serde_json::{Value, json};

    #[test]
    fn victory_cancels_existing_thefts_without_affecting_later_groups() {
        let labels = RewardLabels::parse("GetItem $Get&\nMoney $Gold&").unwrap();
        let data = test_data_with_items(&[]);
        let mut ui = TheftNotices::default();
        let input = EndingUiInput::default();
        let reward = |money| TheftReport {
            money,
            presented: true,
            item: None,
        };
        ui.publish(reward(5), &labels, &data, 1.).unwrap();
        ui.advance_to(1., input).unwrap();
        ui.cancel_all();
        ui.publish(reward(8), &labels, &data, 1.25).unwrap();
        ui.advance_to(1.25, input).unwrap();
        assert_eq!(ui.active_count(), 2);
        assert_eq!(ui.text(), Some("Get 8 Gold"));
        ui.advance_to(1.5, input).unwrap();
        assert_eq!(ui.active_count(), 1);
        assert_eq!(ui.text(), Some("Get 8 Gold"));
    }

    #[test]
    fn theft_uses_one_slot_for_both_notices_and_retires_after_the_last_hide() {
        let labels = RewardLabels::parse("GetItem $Get&\nMoney $Gold&").unwrap();
        let data = test_data_with_items(&[ItemDefinition {
            id: 42,
            name: "Herb".into(),
            ..Default::default()
        }]);
        let mut ui = TheftNotices::default();
        let mut rng = CombatRng::new(1);
        let mut pool = StealPool {
            money: 37,
            item_id: 42,
            item_count: 5,
        };
        let report = pool.take(&mut rng, || ui.has_capacity(255));
        assert_eq!((report.money, report.item), (5, Some((42, 3))));
        assert!(ui.publish(report, &labels, &data, 17.).unwrap());
        assert_eq!(ui.active_count(), 1);
        assert!(ui.has_capacity(254));
        assert!(!ui.has_capacity(255));
        let failed = pool.take(&mut rng, || ui.has_capacity(255));
        assert_eq!(failed, TheftReport::default());
        assert_eq!(rng.draws(), 4);
        assert!(!ui.publish(failed, &labels, &data, 17.).unwrap());
        let input = EndingUiInput::default();
        ui.advance_to(17., input).unwrap();
        assert_eq!(ui.text(), Some("Get 5 Gold"));
        ui.advance_to(19., input).unwrap();
        assert_eq!(ui.text(), Some("Get 5 Gold"));
        ui.advance_to(f32::from_bits(19.0f32.to_bits() + 1), input)
            .unwrap();
        assert_eq!(ui.text(), Some("Get Herb 3"));
        ui.advance_to(
            19.25,
            EndingUiInput {
                pressed: true,
                ..input
            },
        )
        .unwrap();
        assert_eq!(ui.text(), None);
        assert!(!ui.has_capacity(255));
        ui.advance_to(19.25, input).unwrap();
        assert!(ui.has_capacity(255));
    }

    #[derive(Deserialize)]
    struct Trace {
        cases: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Case {
        case: String,
        seed: u32,
        initial: Vec<(u32, i32)>,
        others: usize,
        frames: Vec<Frame>,
    }
    #[derive(Deserialize)]
    struct Frame {
        time: u32,
        requests: Vec<Request>,
        pressed: bool,
        cancelled: bool,
        events: Vec<Value>,
        visible: Option<String>,
        active: usize,
    }
    #[derive(Deserialize)]
    struct Request {
        pool: (i32, u32, i32),
        left: (i32, u32, i32),
        presented: bool,
        item: Option<(u32, i32)>,
        money: i32,
        bag: Vec<(u32, i32)>,
        sound: bool,
        draws: u32,
        end: u32,
    }

    #[test]
    #[ignore = "requires PAL3_SETTLEMENT_THEFT and PAL3_ASSET_PATH"]
    fn native_theft_tasks_and_shared_widget_match_pc() {
        let path = std::env::var("PAL3_SETTLEMENT_THEFT").unwrap();
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let labels = RewardLabels::parse(
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/lang.txt")
                .unwrap(),
        )
        .unwrap();
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        let data = StatsData::load(&database, &combat).unwrap();
        assert_eq!(trace.cases.len(), 127);
        let mut frames = 0;
        for (index, case) in trace.cases.into_iter().enumerate() {
            let mut rng = CombatRng::new(case.seed);
            let mut ui = TheftNotices::default();
            let mut bag = InventoryState::default();
            for (id, count) in case.initial {
                bag.add_stack(id, count)
            }
            for (n, frame) in case.frames.into_iter().enumerate() {
                let now = f32::from_bits(frame.time);
                let id = format!("case {index} {} frame {n}, {now}", case.case);
                for req in frame.requests {
                    let (money, item_id, item_count) = req.pool;
                    let mut pool = StealPool {
                        money,
                        item_id,
                        item_count,
                    };
                    let report = pool.take(&mut rng, || ui.has_capacity(case.others));
                    assert_eq!(
                        (pool.money, pool.item_id, pool.item_count),
                        req.left,
                        "{id}"
                    );
                    assert_eq!(
                        report,
                        TheftReport {
                            money: req.money,
                            item: req.item,
                            presented: req.presented
                        },
                        "{id}"
                    );
                    assert_eq!((rng.draws(), rng.state()), (req.draws, req.end), "{id}");
                    assert_eq!(report.item.is_some(), req.sound, "{id}");
                    if let Some((item, count)) = report.item {
                        bag.add_stack(item, count)
                    }
                    let stacks: Vec<_> = bag
                        .stacks()
                        .iter()
                        .map(|stack| (stack.id, stack.count))
                        .collect();
                    assert_eq!(stacks, req.bag, "{id}");
                    assert_eq!(
                        ui.publish(report, &labels, &data, now).unwrap(),
                        req.presented,
                        "{id}"
                    );
                }
                let mut events = Vec::new();
                ui.scan(
                    now,
                    EndingUiInput {
                        pressed: frame.pressed,
                        cancelled: frame.cancelled,
                        ..Default::default()
                    },
                    |text| {
                        if let Some(text) = text {
                            events.push(json!(["text", 7, text]))
                        }
                        events.push(json!(["visible", 7, text.is_some()]));
                    },
                )
                .unwrap();
                assert_eq!(events, frame.events, "{id}");
                assert_eq!(ui.text(), frame.visible.as_deref(), "{id}");
                assert_eq!(ui.active_count(), frame.active, "{id}");
                frames += 1;
            }
        }
        assert_eq!(frames, 830);
    }
}
