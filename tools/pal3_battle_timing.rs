//! Run from the repository with rustc --edition=2024 tools/pal3_battle_timing.rs.
//! The PC columns are fixed observations. See docs/PAL3_BATTLE_DIFF.md.
#![allow(dead_code)]

#[path = "../yaobow/shared/src/openpal3/combat/timeline.rs"]
mod timeline;
use timeline::{ACTOR_SLOTS, InitiativeTimeline, Opening};

// PartyReady has no random draws. Disallow accidental reliance on the regular opener.
struct CombatRng;
impl CombatRng {
    fn next_u15(&mut self) -> u32 {
        panic!("unexpected random draw in the deterministic opening")
    }
}

fn timeline_at_zero() -> InitiativeTimeline {
    let mut speeds = [None; ACTOR_SLOTS];
    speeds[0] = Some(3);
    let mut t = InitiativeTimeline::new(speeds, Opening::PartyReady, &mut CombatRng);
    assert!(t.set_progress(0, 0, 0, false));
    t.set_running(true);
    t
}

// Reproduce the f32 host timestamp passed into advance_to. No long frames here.
fn replay(hz: i32, casting: bool) -> (i32, Option<i32>) {
    let mut t = timeline_at_zero();
    if casting {
        assert!(t.begin_action(0, 70));
    }
    let mut at_one_second = 0;
    let dt = 1.0 / hz as f32;
    for frame in 1..=8 * hz {
        let now = (f64::from(t.time()) + f64::from(dt)) as f32;
        assert!(t.advance_to(now, [true; ACTOR_SLOTS]));
        let meter = t.meter(0).unwrap();
        if frame == hz {
            if casting {
                return (meter.action, None);
            }
            at_one_second = meter.ready;
        }
        if meter.ready_crossings > 0 {
            return (at_one_second, Some(frame));
        }
    }
    panic!("no readiness crossing within eight seconds")
}

fn main() {
    let mut differences = 0;
    println!("sample\tHz\tPC\tRust");
    let mut compare = |name: &str, hz: i32, pc: i32, rust: i32| {
        println!("{name}\t{hz}\t{pc}\t{rust}");
        differences += i32::from(pc != rust);
    };
    for (hz, pc_frame) in [(30, 198), (60, 395)] {
        let (ready, frame) = replay(hz, false);
        compare("ready_1s", hz, 1750, ready);
        compare("first_ready", hz, pc_frame, frame.unwrap());
        compare("charge_1s", hz, 3500, replay(hz, true).0);
    }

    let mut t = timeline_at_zero();
    assert!(t.begin_action(0, 70));
    assert!(t.advance_to(0.125, [true; ACTOR_SLOTS]));
    assert!(t.cancel_action(0));
    let meter = t.meter(0).unwrap();
    compare("cancel_ready", 8, 5750, meter.ready);
    compare("cancel_charge", 8, 0, meter.action);
    println!("{differences} differences");
    if differences > 0 && std::env::args().any(|a| a == "--strict") {
        std::process::exit(1);
    }
}
