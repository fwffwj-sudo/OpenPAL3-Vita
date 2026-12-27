//! Field pickups and rowing chests share one grant path. Only the owner
//! of the current HUD should receive the result.
use super::persistent_state::PersistentState;
use crate::openpal3::loaders::stats::StatsData;

pub(crate) enum PickupSource {
    Field,
    FloatingChest,
}

impl PickupSource {
    pub(crate) fn apply(
        self,
        persistent: &mut PersistentState,
        data: &StatsData,
        rewards: Vec<(i32, i32)>,
    ) -> (Vec<String>, usize) {
        let mut notices = vec![];
        let mut gain_sounds = 0;
        for (item_id, money) in rewards {
            if item_id != 0 {
                let id = item_id as u32;
                let before = persistent.inventory().quantity(id);
                let granted = persistent.grant_world_item(item_id, data);
                log::info!("PAL3 world pickup item {item_id}: granted={granted}");
                if granted {
                    let name = &data.item(id).unwrap().name;
                    let added = persistent.inventory().quantity(id) - before;
                    match self {
                        Self::Field => notices.push(format!("得到{name}")),
                        Self::FloatingChest if added > 0 => {
                            notices.push(format!("获得 {name} ×{added}"))
                        }
                        Self::FloatingChest => notices.push(format!("{name} 已满")),
                    }
                    gain_sounds += usize::from(matches!(self, Self::Field) || added > 0);
                }
            }
            if money != 0 {
                let before = persistent.money();
                persistent.add_money(money);
                let after = persistent.money();
                let delta = after - before;
                log::info!("PAL3 world pickup money: {money}, actual change: {delta}");
                if after == 0 {
                    notices.push("失去所有钱".into());
                } else if delta < 0 {
                    notices.push(format!("失去{}文钱", -delta));
                } else {
                    notices.push(format!("得到{delta}文钱"));
                    gain_sounds += 1;
                }
            }
        }
        (notices, gain_sounds)
    }
}

#[test]
fn floating_chest_reports_only_the_actual_gain() {
    let data = crate::openpal3::loaders::stats::test_data();
    let name = &data.item(42).unwrap().name;
    let mut st = PersistentState::new("OpenPAL3".into());
    st.inventory_mut()
        .add_stack(42, super::inventory::STACK_LIMIT - 1);
    let (rows, sounds) = PickupSource::FloatingChest.apply(
        &mut st,
        &data,
        vec![(42, 30), (42, 0), (-1, 0), (0, 50)],
    );
    assert_eq!(
        rows,
        [
            format!("获得 {name} ×1"),
            "得到30文钱".into(),
            format!("{name} 已满"),
            "得到50文钱".into()
        ]
    );
    assert_eq!(sounds, 3);
    assert_eq!(st.inventory().quantity(42), super::inventory::STACK_LIMIT);
    assert_eq!(st.money(), 80);
}
