//! Compare field HP, in-battle enable bits, first actor scans and 0x4f7500.
use super::*;
use crate::openpal3::combat::reaction_presentation::idle_clip;

type Status = (i32, [u8; 8], u32, [i32; 6], Vec<u32>);
type Entry = (usize, i32, bool, Vec<u32>, Status, Vec<(Status, f32)>);

fn check(
    b: &BattleState,
    data: &StatsData,
    magic: &MagicState,
    slot: usize,
    ids: &[u32],
    expected: &Status,
    first: bool,
    ctx: &str,
) {
    let actor = b.actor(slot).unwrap();
    let v = &actor.vitals;
    let meter = b.timeline().meter(slot).unwrap();
    assert_eq!(v.current.hp, expected.0, "{ctx}");
    // +10a is not set by HP normalization. +110 mirrors +242 after the
    // first scan under these empty-queue, normal-dispatch model conditions.
    let flags = [
        1,
        u8::from(v.enabled),
        u8::from(v.removed),
        u8::from(actor.low_hp_latched),
        u8::from(actor.death_condition),
        u8::from(actor.poison_immune),
        0,
        u8::from(v.enabled),
    ];
    assert_eq!(flags, expected.1, "{ctx}");
    let clip = if first { "z04" } else { idle_clip(slot, actor) };
    let motion = match clip {
        "z04" => 32,
        "z17" => 46,
        "z18" => 47,
        _ => panic!("{ctx} unexpected idle clip {clip}"),
    };
    assert_eq!(motion, expected.2, "{ctx}");
    assert_eq!(
        [
            meter.ready,
            meter.action,
            meter.ready_crossings,
            i32::from(meter.ready_rate),
            i32::from(meter.action_rate),
            i32::from(meter.preparing),
        ],
        expected.3,
        "{ctx}"
    );
    let mut allowed = Vec::new();
    for &id in ids {
        let empty = [false; ACTOR_SLOTS];
        let pass = if let Some(spell) = data.magic(id) {
            b.repeat_spell_targets(slot, spell, magic, None, empty, false)
                .is_some()
        } else {
            b.repeat_item_targets(slot, data.item(id).unwrap(), None, empty, false)
                .is_some()
        };
        if pass {
            allowed.push(id);
        }
    }
    assert_eq!(allowed, expected.4, "{ctx}");
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_ENTRY_ORACLE from pal3_party_entry.py"]
fn pc_party_entry_all_roles_health_and_first_six_frames_match_x86() {
    let data = retail_stats();
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_ENTRY_ORACLE").unwrap()).unwrap();
    let rows: Vec<Entry> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(rows.len(), 80);
    let mut count = 0;
    for (slot, hp, immune, ids, initial, frames) in rows {
        let mut b = BattleState::new(state(false).actors, Opening::Normal, 1, 5000);
        let mut bag = InventoryState::default();
        let mut magic: MagicState =
            serde_json::from_str(r#"{"learned":[{},{},{},{},{}]}"#).unwrap();
        for &id in &ids {
            if data.magic(id).is_some() {
                assert!(magic.learn(slot as i32, id, &data));
            } else {
                bag.add_stack(id, 1);
            }
        }
        b.item_bag.load(&bag, &data);
        let actor = b.actor_mut_for_test(slot);
        actor.vitals.current.hp = hp;
        actor.poison_immune = immune;
        let timeline = b.timeline_mut();
        timeline.enable_patch_precision();
        timeline.set_running(true);
        timeline.set_paused(true);
        let ctx = format!("slot {slot} hp {hp} immune {immune}");
        check(&b, &data, &magic, slot, &ids, &initial, true, &ctx);
        assert_eq!(frames.len(), 6);
        count += (frames.len() + 1) * ids.len();
        for (frame, (status, rate)) in frames.into_iter().enumerate() {
            let message = format!("{ctx} frame {frame}");
            let enabled = std::array::from_fn(|i| b.actor(i).is_some_and(|a| a.vitals.enabled));
            let timeline = b.timeline_mut();
            if frame == 3 {
                timeline.set_paused(false);
            }
            assert!(timeline.advance_to((frame + 1) as f32 / 60., enabled));
            b.normalize_resources();
            check(&b, &data, &magic, slot, &ids, &status, false, &message);
            assert_eq!(
                rate,
                if frame == 0 || status.2 == 32 {
                    0.65
                } else {
                    1.3
                },
                "{message}"
            );
        }
    }
    assert_eq!(count, 51_296);
}
