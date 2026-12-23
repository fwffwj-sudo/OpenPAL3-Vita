//! World-loop handoff of an already selected battle outcome.
//! UI and map-object assertions describe the PC boundary for the caller.

use super::{BattleOutcome, BattleReturn, BattleSettings, Opening, StoryBattleLifecycle};
use serde::Deserialize;

#[derive(Deserialize)]
struct Trace {
    flows: Vec<Flow>,
}

#[derive(Deserialize)]
struct Flow {
    mode: String,
    path: String,
    settings: (i32, bool, bool),
    prior: bool,
    hold: bool,
    enabled: bool,
    stored_exit: bool,
    changes: Vec<i32>,
    copied: [i32; 6],
    start: Snapshot,
    frames: Vec<Frame>,
    post: [bool; 4],
    released: bool,
}

#[derive(Deserialize)]
struct Frame {
    result: i32,
    done: bool,
    state: Snapshot,
    read: i32,
    wait: i32,
    tracks: Vec<String>,
    audio: Vec<(String, i32)>,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Snapshot {
    linked: bool,
    role: i32,
    story: bool,
    sce: bool,
    settings: (i32, bool, bool),
    last: bool,
    ui: i32,
    previous: i32,
}

fn settings((max_rounds, must_fail, game_over_enabled): (i32, bool, bool)) -> BattleSettings {
    BattleSettings {
        max_rounds,
        must_fail,
        game_over_enabled,
    }
}

#[test]
#[ignore = "requires PAL3_SETTLEMENT_RETURN"]
fn native_map_story_and_row_game_returns_publish_once_and_release_waiters() {
    let path = std::env::var("PAL3_SETTLEMENT_RETURN").unwrap();
    let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(trace.flows.len(), 66);
    assert_eq!(
        trace
            .flows
            .iter()
            .map(|row| row.frames.len())
            .sum::<usize>(),
        354
    );
    for row in trace.flows {
        let story = row.mode == "story";
        let ordinary = row.mode == "map";
        let row_game = row.mode == "special";
        assert!(story || ordinary || row_game);
        let previous = if row_game { 12 } else { 0 };
        assert_eq!((row.start.ui, row.start.previous), (6, previous));
        assert_eq!(
            (row.start.story, row.start.sce, row.start.linked),
            (story, story, ordinary)
        );
        assert_eq!(row.start.role, i32::from(!row_game));
        let mut lifecycle = StoryBattleLifecycle::default();
        lifecycle.last_result = Some(row.prior);
        lifecycle.configure(settings(row.settings)).unwrap();
        let id = if story {
            lifecycle.request(row.copied, true).unwrap()
        } else {
            // The Row game detaches its contact before returning. Reuse
            // the ordinary lifecycle only for result and settings checks.
            lifecycle
                .request_encounter(12, row.copied, true, Opening::Normal)
                .unwrap()
        };
        lifecycle.begin(id).unwrap();
        assert_eq!(lifecycle.settings(), settings(row.start.settings));
        assert_eq!(
            lifecycle.current().unwrap().settings,
            settings(row.start.settings)
        );
        let (last, earlier) = row.frames.split_last().unwrap();
        for frame in earlier {
            assert!(!frame.done && lifecycle.suspended());
            assert_eq!((frame.result, frame.wait), (0, 1));
            assert_eq!(&frame.state, &row.start);
            assert_eq!(frame.read, i32::from(lifecycle.last_result()));
            assert_eq!(frame.tracks, ["0x513060", "0x4059de"]);
        }
        assert!(last.done);
        let mut commits = 0;
        let commit = || {
            commits += 1;
            Ok::<_, ()>(())
        };
        if row.path == "escape" {
            assert!(!story);
            lifecycle.escape_encounter(id, commit).unwrap();
        } else {
            let outcome = match row.path.as_str() {
                "victory" => BattleOutcome::Victory,
                "defeat" => BattleOutcome::Defeat,
                "other" => BattleOutcome::Other,
                _ => unreachable!(),
            };
            lifecycle.finish_presentation(id, outcome).unwrap();
            lifecycle.settle(id, commit).unwrap();
        }
        let action = lifecycle.take_return(id).unwrap().unwrap();
        assert!(!matches!(lifecycle.take_return(id), Ok(Some(_))));
        assert_eq!(commits, 1);
        let game_over = action == BattleReturn::GameOver;
        let active = story || (ordinary && game_over);
        assert_eq!(row.post, [active; 4]);
        assert_eq!(last.state.role, i32::from(active));
        assert_eq!(lifecycle.script_result(), Some(last.state.last));
        assert_eq!(lifecycle.last_result(), last.result == 2);
        assert_eq!(i32::from(lifecycle.last_result()), last.read);
        assert_eq!(lifecycle.settings(), settings(last.state.settings));
        assert!(!last.state.story);
        let mut ui = vec![6, previous];
        if game_over {
            ui.push(15)
        }
        assert_eq!(row.changes, ui);
        assert_eq!(last.state.ui, *ui.last().unwrap());
        assert_eq!(last.wait, i32::from(row.hold));
        assert!(row.released);
        let mut calls = vec!["0x513060", "0x513330", "0x4059de", "0x405a20", "0x423540"];
        let mut stops = vec![];
        if row.enabled {
            if !story {
                stops.extend([1, 0]);
            }
            if !row.stored_exit {
                stops.extend([2, 1]);
                calls.push("0x53e950");
            } else if !story {
                calls.push("0x53ea60");
            }
        }
        if game_over {
            calls.push("0x432550");
        }
        if ordinary && !game_over {
            calls.push("0x405b0f");
        }
        calls.push("0x405b19");
        assert_eq!(last.tracks, calls);
        assert_eq!(
            last.audio,
            stops
                .into_iter()
                .map(|n| ("stop".into(), n))
                .collect::<Vec<_>>()
        );
    }
}
