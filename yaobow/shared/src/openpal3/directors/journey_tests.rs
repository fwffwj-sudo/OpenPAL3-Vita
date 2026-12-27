//! Follow the main quest through the field director, starting at init/51.
//! The route exercising recovery only reloads its own in-game saves
//! at the "save" markers. Starting battle stats and presentation are
//! adapted for this desktop test.
//!
//! journey.txt uses NAV cells (x,z), event procedure numbers and object IDs.
//! c walks, b nudges one cell, e enters a trigger, s crosses a layer strip,
//! t talks, h stays at an inn, q queues a selection, p presses confirm.
//! k clears a barrier, g cycles the leader, o uses an object, a an area,
//! l a ladder, x clicks a projected target (r role, o object, k barrier).
//! j jumps from the first bank to the second. f selects a flight. w waits
//! in 30 Hz ticks, r and d wait for rocks and hammers. hp compares HP on
//! both sides of M24/2. ! and @ assert the current stage and scene.
use super::*;
use crate::openpal3::scene::{ClickTarget, LadderTestResult};
use crate::openpal3::states::persistent_state::PAL3_APP_NAME;
use std::collections::VecDeque;

#[path = "voyage_tests.rs"]
mod voyage_tests;

const DT: f32 = 1. / 30.;
type Cell = (i32, i32);

#[derive(Default, Clone)]
struct Trace {
    calls: Rc<RefCell<Vec<(String, u32)>>>,
    loads: Rc<RefCell<Vec<(String, String)>>>,
    movies: Rc<RefCell<Vec<String>>>,
    choices: Rc<RefCell<VecDeque<Key>>>,
}

impl SceProcHooks for Trace {
    fn proc_begin(&self, script: &str, id: u32, _: &mut GlobalState) {
        self.calls
            .borrow_mut()
            .push((script.to_ascii_uppercase(), id));
    }
    fn proc_end(&self, _: &str, _: u32, _: &mut GlobalState) {}
    fn scene_load(&self, source: &str, id: u32, offset: usize) {
        let site = format!("{source}/{id}+{offset}").to_ascii_uppercase();
        eprintln!("load {site}");
        self.loads.borrow_mut().push((site, String::new()));
    }

    fn scene_ready(&self, map: &str, room: &str) {
        let mut loads = self.loads.borrow_mut();
        let (source, registered) = loads.last_mut().expect("scene without a load command");
        assert!(registered.is_empty(), "duplicate arrival at {source}");
        *registered = format!("{map}/{room}").to_ascii_uppercase();
        eprintln!("ready {source} {registered}");
    }
}

struct Journey {
    route: Route,
    trace: Trace,
    fights: Vec<([u32; 6], bool)>,
    ended: bool,
    defend_final: bool,
    barriers: usize,
    hammer_hp: Option<i32>,
    stride: f32,
}

impl Journey {
    fn start(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, app: &str, defend_final: bool) -> Self {
        let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
        let input = Rc::new(RefCell::new(SyntheticInputBridge::new(Rc::new(
            RefCell::new(IdleInput),
        ))));
        let trace = Trace::default();
        let director = AdventureDirector::new(
            app,
            assets.clone(),
            Rc::new(MatchingAudio {
                wav: Arc::default(),
                plays: Arc::default(),
            }),
            input.clone(),
            ui.clone(),
            manager.clone(),
            Some(SceExecutionOptions {
                proc_hooks: vec![Box::new(trace.clone())],
            }),
            ComRc::from_object(Dialog),
            ComRc::from_object(Hud::default()),
        );
        // Provide combat stats for the
        // compulsory fights without recruiting anyone or changing inventory.
        {
            use crate::openpal3::states::stats::Attributes;
            let data = assets.stats_data();
            let mut vm = director.sce_vm_mut();
            let mut state = vm.global_state_mut().persistent_state_mut();
            assert_eq!([0, 1, 2, 3, 4, 5].map(|id| state.favor(id)), [20; 6]);
            for slot in 0..=4 {
                assert!(state.stats_mut().add_base_attributes(
                    slot,
                    Attributes {
                        hp: 6000,
                        attack: 12000,
                        speed: 12,
                        ..Default::default()
                    },
                    &data,
                ));
            }
            state.stats_mut().fill_all_resources(&data);
        }
        let route = Route {
            director,
            manager,
            input,
            ui: ui.clone(),
        };
        Self::from_route(route, trace, defend_final)
    }

    fn from_route(route: Route, trace: Trace, defend_final: bool) -> Self {
        Self::install_filter(&route, &trace);
        Self {
            route,
            trace,
            fights: vec![],
            ended: false,
            defend_final,
            barriers: 0,
            hammer_hp: None,
            stride: 18.,
        }
    }

    fn install_filter(route: &Route, trace: &Trace) {
        let recorder = trace.clone();
        let input = route.input.clone();
        route
            .director
            .sce_vm_mut()
            .state_mut()
            .context_mut()
            .command_filter = Some(Box::new(move |op, cmd| {
            match op {
                115 => {
                    // Do not unlock clips in the user's movie gallery.
                    let movie = cmd.debug().split('"').nth(1).unwrap().to_owned();
                    eprintln!("movie {movie}");
                    recorder.movies.borrow_mut().push(movie);
                    return false;
                }
                65 | 76 if op == 65 || !recorder.choices.borrow().is_empty() => {
                    let key = recorder
                        .choices
                        .borrow_mut()
                        .pop_front()
                        .unwrap_or(Key::Num1);
                    eprintln!("choice {key:?} {}", cmd.debug());
                    input.borrow().tap(key);
                }
                66 | 77 => input.borrow().end_frame(),
                _ => {}
            }
            true
        }));
    }

    fn resume(&mut self, assets: &Rc<AssetManager>, ui: &Rc<UiManager>, app: &str) {
        assert!(self.trace.choices.borrow().is_empty());
        if !self.route.director.can_save_here() {
            self.walk(Goal::Save)
                .unwrap_or_else(|err| panic!("no save point at {} -- {err}", self.at()));
            self.advance();
        }
        assert!(
            self.route.director.can_save_here(),
            "save disabled at {}",
            self.at()
        );
        let at = self.at();
        let pose = heading(&self.route);
        let p = self.position();
        eprintln!("saving {at}");
        self.press(Key::Num1);
        let saved = serde_json::to_value(PersistentState::try_load(app, 1).unwrap()).unwrap();
        let field = |r: &Route| {
            serde_json::to_value(&*r.director.sce_vm().global_state().persistent_state()).unwrap()
        };
        let compare = |r: &Route| {
            let active = field(r);
            for key in [
                "scene",
                "sub_scene",
                "global_vars",
                "party",
                "money",
                "inventory",
                "role_controlled",
                "nav_layer",
                "world_destinations",
                "skip_field_battles",
                "favor",
                "huaying_favor",
                "huaying_mode",
                "huaying_joined",
                "magic",
                "sword_enabled",
                "handbook_enabled",
                "stats",
                "scene_mechanisms",
                "scene_object_visibility",
            ] {
                assert_eq!(saved[key], active[key], "{key} at {at}");
            }
        };
        compare(&self.route);
        self.route = Route::load_with_audio(
            app,
            assets,
            ui,
            "wg005",
            Default::default(),
            self.trace.clone(),
        );
        if saved["skip_field_battles"] == true {
            self.route.director.props.borrow_mut().simulate_beta_encounters = true;
            assert!(self.route.director.sce_vm().global_state().menu_state().skip_field_battles());
        }
        Self::install_filter(&self.route, &self.trace);
        assert_eq!(self.at(), at);
        let offset = Vec3::sub(&self.position(), &p);
        assert!(
            offset.x.abs() < 0.01 && offset.y.abs() < 0.01 && offset.z.abs() < 0.01,
            "shifted {offset:?} at {at}"
        );
        check_heading(&self.route, pose);
        compare(&self.route);
        if let Some(elapsed) = saved["hide_fight_elapsed"].as_f64() {
            let resumed = field(&self.route)["hide_fight_elapsed"].as_f64().unwrap();
            assert!(
                resumed >= elapsed && resumed - elapsed < 0.5,
                "timer at {at}: {elapsed} -> {resumed}"
            );
            eprintln!("search timer at {at} {elapsed} -> {resumed}");
        }
        assert!(self.route.director.can_save_here());
        if at.starts_with("10600 M01/1 ") {
            let comp = self.route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!((scene.switch_state(8), scene.switch_state(9)), (1, 1));
            let water = &saved["scene_mechanisms"]["m01/1"]["22"];
            assert_eq!(water["height"], 119.);
            assert_eq!(water["native"]["completed"], true);
            assert_eq!(water["native"]["active"], false);
        }
        eprintln!("resumed {at}");
    }

    fn stage(&self) -> i32 {
        self.route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .get_global(i16::MIN)
            .unwrap_or(0)
    }

    fn layer(&self) -> usize {
        self.route
            .director
            .sce_vm()
            .global_state()
            .persistent_state()
            .nav_layer()
    }

    fn position(&self) -> Vec3 {
        self.route.director.controlled_role_position().unwrap()
    }

    fn at(&self) -> String {
        let r = &self.route;
        let Some(comp) = r.manager.scn_scene() else {
            return format!("{} (loading)", self.stage());
        };
        let s = comp.inner::<ScnScene>();
        let p = r.director.controlled_role_position();
        let l = self.layer();
        let cell = p.and_then(|p| s.nav().cell_at(l, &p)).unwrap_or((-1, -1));
        format!(
            "{} {}/{} L{l} {},{}",
            self.stage(),
            s.name(),
            s.sub_name(),
            cell.0,
            cell.1
        )
    }

    fn press(&self, key: Key) {
        let r = &self.route;
        r.input.borrow().tap(key);
        r.tick(DT);
        r.input.borrow().end_frame();
    }

    fn advance(&mut self) {
        let r = &self.route;
        let mut fighting = None;
        let mut swapped = false;
        let mut idle = 0;
        for tick in 0..120000 {
            if r.director.sce_vm().world_map_open() {
                return;
            }
            let combat = r.director.is_in_combat();
            if combat && fighting.is_none() {
                let vm = r.director.sce_vm();
                let req = vm.global_state().story_battle().current().unwrap();
                let ids = req.enemies.map(Option::unwrap_or_default);
                assert!(req.encounter_role.is_none());
                eprintln!("fight {ids:?} at {}", self.stage());
                swapped = false;
                if ids[5] == 726 {
                    assert_eq!(req.settings.must_fail, self.stage() == 41600);
                }
                fighting = Some((ids, req.settings));
            }
            let confirm = if combat {
                let defend = self.defend_final && fighting.as_ref().unwrap().0[5] == 738;
                r.director
                    .props_mut()
                    .combat_trial
                    .play_story_frame(defend, &mut swapped)
            } else if self.stage() == 10202 && r.manager.scn_scene().is_none() {
                // Appraisal's own preview scene requires a quiet period
                // before the player can decline with Cross.
                if tick % 15 == 0 {
                    r.input.borrow().tap(Key::GamePadSouth);
                }
                false
            } else {
                tick % 4 == 1 && !r.director.is_loading() && r.director.sce_vm().is_busy()
            };
            if confirm {
                r.input.borrow().tap(Key::GamePadEast);
            }
            r.tick(DT);
            r.input.borrow().end_frame();
            let vm = r.director.sce_vm();
            if combat && !vm.global_state().story_battle().suspended() {
                let (ids, settings) = fighting.take().unwrap();
                let won = vm.global_state().story_battle().script_result().unwrap();
                if ids == [0, 0, 0, 0, 0, 738] {
                    assert!(!settings.game_over_enabled && !settings.must_fail);
                    assert!(swapped, "final battle did not switch to 739");
                    assert_eq!(won, !self.defend_final);
                } else {
                    assert_eq!(won, !settings.must_fail, "{ids:?}");
                }
                self.fights.push((ids, won));
                eprintln!("returned {ids:?} won={won}");
            }
            if vm.state().take_menu_exit() {
                assert!(
                    fighting.is_none(),
                    "unexpected title return during {fighting:?}"
                );
                self.ended = true;
                return;
            }
            if !vm.is_busy()
                && !r.director.is_loading()
                && !r.director.is_in_combat()
                && r.director.props.borrow().ladder.is_none()
                && r.director.props.borrow().field_jump.is_none()
                && r.manager
                    .scn_scene()
                    .is_some_and(|c| !c.inner::<ScnScene>().mechanism_input_locked())
            {
                idle += 1;
                if idle >= 4 {
                    return;
                }
            } else {
                idle = 0;
            }
            if tick % 3000 == 2999 {
                eprintln!(
                    " {} ticks {} {:?} {:?}",
                    tick + 1,
                    self.at(),
                    vm.task_progress(),
                    vm.script_progress()
                );
            }
        }
        let vm = r.director.sce_vm();
        panic!(
            "{} stalled {:?} {:?}",
            self.at(),
            vm.task_progress(),
            vm.script_progress()
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Goal {
    Save,
    Step(Cell),
    Event(u32),
    Stairs(Cell),
    Talk(u32),
    Use(ClickTarget),
}

impl Journey {
    fn walk(&self, goal: Goal) -> Result<(), String> {
        let r = &self.route;
        let comp = r.manager.scn_scene().unwrap();
        let scene = comp.inner::<ScnScene>();
        let layer = self.layer();
        let nav = scene.nav();
        let from = self.position();
        let start = nav.cell_at(layer, &from).unwrap();
        let here = scene.test_nav_trigger(layer, &from);
        let initial_strip = r.director.props.borrow().layer_switch_triggered
            && scene.test_nav_layer_trigger(layer, &from);
        let leader = r.director.sce_vm().global_state().role_controlled();
        let origin = scene.nav_min_coord(layer);
        if r.director.sce_vm().global_state().pass_through_wall() {
            return Err("wall bypass".into());
        }
        let (w, h) = nav.get_map_size(layer);
        let index = |(x, z): Cell| z as usize * w + x as usize;
        if start.0 as usize >= w || start.1 as usize >= h {
            return Err("outside".into());
        }
        let mut via = vec![None; w * h];
        via[index(start)] = Some(start);
        let mut queue = VecDeque::from([(start, from, initial_strip)]);
        let mut doors = std::collections::BTreeMap::new();
        let mut strips = Vec::new();
        let mut count = 0;
        let anchor = match goal {
            Goal::Use(t) => Some(
                scene
                    .click_position(layer, t)
                    .ok_or_else(|| format!("inactive {t:?}"))?,
            ),
            _ => None,
        };
        let found = 'search: loop {
            let Some(((x, z), at, leaving)) = queue.pop_front() else {
                return Err(format!(
                    "reachable={count} events={doors:?} stairs={strips:?}"
                ));
            };
            count += 1;
            let reached = match goal {
                Goal::Save => scene.allows_saving(layer, at),
                Goal::Step(p) => (x, z) == p,
                Goal::Talk(pid) => scene.test_role_trigger(&at, leader) == Some(pid),
                Goal::Use(ClickTarget::Ladder(id)) => match scene.ladder_at(layer, &at, Some(id)) {
                    Some(LadderTestResult::Traverse { entry, .. }) => {
                        nav.cell_at(layer, &entry) == Some((x, z))
                    }
                    Some(LadderTestResult::SceProc(_)) => true,
                    _ => false,
                },
                Goal::Use(t) => {
                    let a = anchor.unwrap();
                    (at.x - a.x).hypot(at.z - a.z) < 160. && scene.journey_in_reach(layer, at, t, a)
                }
                _ => false,
            };
            if reached {
                break (x, z);
            }
            for (dx, dz) in entrance_tests::STEPS {
                let next = (x + dx, z + dz);
                if next.0 as usize >= w || next.1 as usize >= h || via[index(next)].is_some() {
                    continue;
                }
                let Some(p) = nav.get(layer, next.0, next.1) else {
                    continue;
                };
                if p.distance_to_border == 0 || (p.height - at.y).abs() > 45. {
                    continue;
                }
                let to = Vec3::new(
                    origin.x + next.0 as f32 * 12. + 6.,
                    p.height,
                    origin.z + next.1 as f32 * 12. + 6.,
                );
                let door = scene.test_nav_trigger(layer, &to);
                let seam = scene.test_nav_layer_trigger(layer, &to);
                via[index(next)] = Some((x, z));
                if let Some(id) = door {
                    doors.entry(id).or_insert(next);
                    if matches!(goal,Goal::Event(pid) if pid==id && here!=door) {
                        break 'search next;
                    }
                    if Some(id) != here {
                        continue;
                    }
                }
                if seam && !leaving {
                    strips.push(next);
                    if matches!(goal,Goal::Stairs(dest) if dest==next) {
                        break 'search next;
                    }
                    continue;
                }
                queue.push_back((next, to, seam && leaving));
            }
        };
        let mut path = vec![];
        let mut cursor = found;
        while cursor != start {
            path.push(cursor);
            cursor = via[index(cursor)].unwrap();
        }
        for &cell in path.iter().rev() {
            let to = layer_cell(scene, layer, cell.0, cell.1);
            let pos = self.position();
            let d = Vec3::sub(&to, &pos);
            // Cap the duration of each stick update. A trigger or a
            // ride may take control before we reach the cell center.
            let mut left = d.x.hypot(d.z).min(18.);
            while left > 0.001 {
                let stride = left.min(self.stride);
                r.step_toward(d.x, d.z, stride);
                left -= stride;
                if self.layer() != layer
                    || r.director.sce_vm().is_busy()
                    || scene.mechanism_input_locked()
                {
                    break;
                }
            }
            if (cell == found && matches!(goal, Goal::Stairs(_) | Goal::Event(_)))
                || r.director.sce_vm().is_busy()
            {
                if cell != found {
                    return Err(format!("interrupted at {cell:?} to {found:?}"));
                }
                break;
            }
            if self.layer() != layer
                || nav.cell_at(layer, &self.position()) != Some(cell)
                || scene.mechanism_input_locked()
            {
                if cell == found && matches!(goal, Goal::Step(_)) && scene.mechanism_input_locked()
                {
                    break;
                }
                return Err(format!(
                    "stopped {pos:?} -> {to:?} at {cell:?} to {found:?} locked={} now {:?}",
                    scene.mechanism_input_locked(),
                    self.position()
                ));
            }
        }
        if matches!(goal, Goal::Stairs(_)) && self.layer() == layer {
            return Err(format!("no change at {found:?}"));
        }
        Ok(())
    }
}

fn cell(s: &str) -> Cell {
    let (x, z) = s.split_once(',').unwrap();
    (x.parse().unwrap(), z.parse().unwrap())
}

impl Journey {
    fn instruction(&mut self, token: &str) -> Result<(), String> {
        if token == "hp" {
            let vm = self.route.director.sce_vm();
            let st = vm.global_state().persistent_state();
            let hp = st.stats().character(0).unwrap().current().hp;
            eprintln!("hammer crossing hp {hp}");
            if let Some(before) = self.hammer_hp.take() {
                assert_eq!(hp, before)
            } else {
                self.hammer_hp = Some(hp)
            }
            return Ok(());
        }
        let (op, arg) = token.split_at(1);
        let n = || arg.parse::<u32>().unwrap();
        let r = &self.route;
        let before = self.trace.calls.borrow().len();
        let mut expected = None;
        let barrier = match op {
            "k" => Some(n() as i32),
            "x" if arg.starts_with('k') => Some(arg[1..].parse().unwrap()),
            _ => None,
        };
        if let Some(id) = barrier {
            let c = r.manager.scn_scene().unwrap();
            assert!(
                c.inner::<ScnScene>().get_root_object(id).unwrap().visible(),
                "missing barrier {id} at {}",
                self.at()
            );
        }
        match op {
            "e" => {
                self.walk(Goal::Event(n()))?;
                expected = Some(n());
            }
            "s" => self.walk(Goal::Stairs(cell(arg)))?,
            "c" => self.walk(Goal::Step(cell(arg)))?,
            "t" => {
                self.walk(Goal::Talk(n()))?;
                self.press(Key::GamePadEast);
                expected = Some(n());
            }
            "h" => {
                let purse = || {
                    r.director
                        .sce_vm()
                        .global_state()
                        .persistent_state()
                        .money()
                };
                let cash = purse();
                match n() {
                    1415 => {
                        let vm = r.director.sce_vm();
                        let state = vm.global_state().persistent_state();
                        assert_eq!(state.party().members().collect::<Vec<_>>(), [0, 1]);
                        assert_eq!((self.stage(), cash), (11101, 100));
                    }
                    1407 => assert_eq!((self.stage(), cash), (120301, 2049)),
                    _ => unreachable!(),
                }
                self.walk(Goal::Talk(n()))?;
                for key in [
                    Key::GamePadEast,
                    Key::GamePadDPadDown,
                    Key::GamePadEast,
                    Key::GamePadEast,
                ] {
                    self.press(key);
                    r.tick(DT);
                    r.tick(DT);
                }
                assert!(
                    self.trace.calls.borrow()[before..]
                        .iter()
                        .any(|(_, pid)| *pid == n())
                );
                self.advance();
                let balance = self
                    .route
                    .director
                    .sce_vm()
                    .global_state()
                    .persistent_state()
                    .money();
                eprintln!("inn cost {cash} -> {balance}");
                assert_eq!(balance, cash - 50);
                assert_eq!(self.stage(), if n() == 1415 { 11200 } else { 120302 });
                return Ok(());
            }
            "o" | "a" | "l" => {
                let t = match op {
                    "o" => ClickTarget::Object(n() as u16),
                    "l" => ClickTarget::Ladder(n() as u16),
                    _ => ClickTarget::Area(n() as u16),
                };
                self.walk(Goal::Use(t))?;
                self.press(Key::GamePadEast);
            }
            "p" | "k" => self.press(Key::GamePadEast),
            "x" => {
                let comp = r.manager.scn_scene().unwrap();
                let s = comp.inner::<ScnScene>();
                let p = match &arg[..1] {
                    "o" | "k" => s
                        .get_root_object(arg[1..].parse().unwrap())
                        .unwrap()
                        .transform()
                        .borrow()
                        .position(),
                    "r" => s
                        .get_role_entity(arg[1..].parse().unwrap())
                        .unwrap()
                        .transform()
                        .borrow()
                        .position(),
                    _ => {
                        let (x, z) = cell(arg);
                        layer_cell(s, self.layer(), x, z)
                    }
                };
                r.manager
                    .scene()
                    .unwrap()
                    .camera_mut()
                    .set_aspect(960. / 544.);
                let tap = pointer_tests::project(r, p);
                pointer_tests::click(r, tap);
                for _ in 0..100 {
                    if r.director.sce_vm().is_busy() || s.mechanism_input_locked() {
                        break;
                    }
                    r.tick(DT);
                }
            }
            "w" => {
                for _ in 0..n() {
                    r.tick(DT);
                }
            }
            "d" => {
                let comp = r.manager.scn_scene().unwrap();
                let scene = comp.inner::<ScnScene>();
                let hammer = scene.get_root_object(n() as i32).unwrap();
                let height = || hammer.transform().borrow().position().y;
                for _ in 0..200 {
                    let prev = height();
                    r.tick(DT);
                    if prev < 211. && height() >= 211. {
                        return Ok(());
                    }
                }
                return Err(format!("hammer {arg} is down at {}", height()));
            }
            "g" => {
                for _ in 0..n() {
                    self.press(Key::GamePadR);
                    r.tick(DT);
                }
            }
            "r" => {
                let comp = r.manager.scn_scene().unwrap();
                let scene = comp.inner::<ScnScene>();
                for _ in 0..145 {
                    let phase = scene
                        .flying_rock_phase(n() as u16)
                        .ok_or_else(|| format!("missing rock {arg}"))?;
                    if (0.305..0.354).contains(&phase) {
                        return Ok(());
                    }
                    r.tick(DT);
                }
                return Err(format!("no safe window for rock {arg}"));
            }
            "b" => {
                let (dx, dz) = cell(arg);
                r.step_toward(dx as f32, dz as f32, 12.);
            }
            "j" => {
                let (a, b) = arg.split_once('-').unwrap();
                let (x, z) = cell(b);
                self.walk(Goal::Step(cell(a)))?;
                let c = r.manager.scn_scene().unwrap();
                let scene = c.inner::<ScnScene>();
                let from = self.position();
                let target = layer_cell(scene, self.layer(), x, z);
                r.input.borrow().tap(Key::GamePadNorth);
                r.step_toward(target.x - from.x, target.z - from.z, 175. / 60.);
                r.input.borrow().end_frame();
                if r.director.props.borrow().field_jump.is_none() {
                    return Err("jump failed".into());
                }
                self.advance();
                let landing = scene.nav().cell_at(self.layer(), &self.position()).unwrap();
                if landing.0.abs_diff(x) > 1 || landing.1.abs_diff(z) > 1 {
                    return Err(format!("unexpected jump landing {landing:?}"));
                }
                return Ok(());
            }
            "f" => {
                if !r.director.sce_vm().world_map_open() {
                    self.press(Key::GamePadR);
                }
                if !r.director.sce_vm().world_map_open() {
                    return Err("no world map".into());
                }
                let mask = r
                    .director
                    .sce_vm()
                    .global_state()
                    .persistent_state()
                    .world_destinations();
                if mask & (1 << n()) == 0 {
                    return Err(format!("locked {mask:x}"));
                }
                world_tests::choose_destination(r, n());
            }
            "q" => {
                self.trace.choices.borrow_mut().push_back(match n() {
                    1 => Key::Num1,
                    2 => Key::Num2,
                    3 => Key::Num3,
                    4 => Key::Num4,
                    _ => unreachable!(),
                });
                return Ok(());
            }
            "!" => {
                if self.stage() != n() as i32 {
                    return Err(format!("expected story {arg}"));
                }
                if matches!(n(), 110600 | 140900 | 151100) {
                    let vm = r.director.sce_vm();
                    let state = vm.global_state().persistent_state();
                    let favor = [1, 2, 3, 5].map(|id| state.favor(id));
                    eprintln!("favor at {arg}: {favor:?}");
                }
                // Bargaining buys the soup. Q13/117 consumes it on entry,
                // before the innkeeper can accept the separate room fee.
                if let Some((money, soup)) = match n() {
                    120100 => Some((22049, 0)),
                    120300 => Some((2049, 1)),
                    120301 => Some((2049, 0)),
                    120302 => Some((1999, 0)),
                    _ => None,
                } {
                    let vm = r.director.sce_vm();
                    let state = vm.global_state().persistent_state();
                    assert_eq!(
                        (state.money(), state.inventory().quantity(6320)),
                        (money, soup)
                    );
                }
                return Ok(());
            }
            "@" => {
                let c = r.manager.scn_scene().unwrap();
                let scene = c.inner::<ScnScene>();
                if !format!("{}/{}", scene.name(), scene.sub_name()).eq_ignore_ascii_case(arg) {
                    return Err(format!("expected map {arg}"));
                }
                return Ok(());
            }
            _ => return Err(format!("unknown {token}")),
        }
        self.advance();
        if let Some(id) = barrier {
            let c = self.route.manager.scn_scene().unwrap();
            assert!(
                !c.inner::<ScnScene>().get_root_object(id).unwrap().visible(),
                "barrier {id} still visible at {}",
                self.at()
            );
            self.barriers += 1;
        }
        let trace = self.trace.calls.borrow();
        if let Some(pid) = expected
            && !trace[before..].iter().any(|(_, p)| *p == pid)
        {
            return Err(format!("missing event {pid}, got {:?}", &trace[before..]));
        }
        Ok(())
    }
}

// These loads are inside another procedure or cinematic. A check of the
// map at the next input opportunity would miss several intermediate maps.
// Source/offset, registered scene and the stage, map and layer at the
// next input. Numbering follows the list of unclassified transitions.
const INDIRECT: [(&str, &str, &str); 19] = [
    ("M02/1001+3241", "Q02/N14", "20200 Q02/N07 L0"),
    ("M03/1002+2267", "Q17/N04", "20700 Q17/N04 L0"),
    ("M04/1001+20", "Q03/Q03", "20901 Q03/Q03 L0"),
    ("M05/1001+8", "M06/1", "21300 M06/1 L0"),
    ("M06/1602+299", "Q05/Q05", "30200 Q05/Q05 L0"),
    ("M16/1001+6827", "Q08/Q08P", "90200 Q08/Q08P L1"),
    ("M24/1008+2748", "Q11/Q11", "111000 Q11/Q11 L0"),
    ("Q01/1012+8973", "M08/1A", "31400 M08/1A L0"),
    ("Q01/1003+2464", "Q05/N02", "10301 Q05/N04 L0"),
    ("Q03/1602+343", "Q17/N03", "21300 M06/1 L0"),
    ("Q05/1602+184", "Q09/C", "70100 Q09/C L0"),
    ("Q05/1001+2363", "Q05/N04", "10301 Q05/N04 L0"),
    ("Q05/1002+1114", "Q05/N23", "10400 Q01/YN02 L0"),
    ("Q08/1006+924", "Q08/HN02", "90500 M17/1 L0"),
    ("Q08/1006+1292", "M17/1", "90500 M17/1 L0"),
    ("Q08/1022+4110", "Q11/Q11", "111000 Q11/Q11 L0"),
    ("Q09/1006+219", "M15/1", "71800 M15/1 L0"),
    ("Q12/1003+1766", "Q08/Q08P", "110800 Q08/Q08P L1"),
    ("Q12/1003+1814", "M24/6", "110800 M24/6 L0"),
];

// The earlier dream, the sword and Chonglou's result are independent.
// Keep the choice of the sword separate from the heroine leading in Q12.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Xuejian,
    Longkui,
    Zixuan,
    ZixuanMagic,
    Huaying,
    Reunion,
    ReunionMagic,
}

impl Ending {
    fn movie(self) -> &'static str {
        match self {
            Self::Xuejian => "END1",
            Self::Longkui => "END2",
            Self::Zixuan | Self::ZixuanMagic => "END3",
            Self::Huaying => "END4",
            Self::Reunion | Self::ReunionMagic => "END5",
        }
    }

    fn ends_at_shushan(self) -> bool {
        matches!(self, Self::Zixuan | Self::ZixuanMagic | Self::Huaying)
    }

    fn magic_sword(self) -> bool {
        matches!(
            self,
            Self::Longkui | Self::ZixuanMagic | Self::Huaying | Self::ReunionMagic
        )
    }

    fn snow_first(self) -> bool {
        matches!(self, Self::Longkui | Self::ReunionMagic)
    }

    fn defend(self) -> bool {
        matches!(self, Self::Xuejian | Self::Longkui)
    }

    // A line without a tag runs in every walkthrough.
    fn includes(self, tag: &str, reload: bool) -> Option<bool> {
        Some(match tag {
            "L" => !self.snow_first(),
            "S" => self.snow_first(),
            "R" => reload,
            "A" => self.ends_at_shushan(),
            "H" => self == Self::Huaying,
            "M" => self.magic_sword(),
            "F" => !self.ends_at_shushan(),
            _ => return None,
        })
    }
}

impl Journey {
    fn verify_end(&self, ending: Ending, reload: bool) {
        assert!(self.ended && self.trace.choices.borrow().is_empty() && self.hammer_hp.is_none());
        assert_eq!(
            self.stage(),
            if ending.ends_at_shushan() {
                150600
            } else {
                151100
            }
        );
        assert_eq!(self.barriers, if reload { 52 } else { 51 });
        assert_eq!(
            self.fights.len(),
            if ending.ends_at_shushan() { 38 } else { 39 }
        );
        assert_eq!(
            self.fights.last(),
            Some(&(
                [
                    0,
                    0,
                    0,
                    0,
                    0,
                    if ending.ends_at_shushan() { 737 } else { 738 }
                ],
                !ending.defend()
            ))
        );
        let losses: Vec<_> = self
            .fights
            .iter()
            .filter_map(|(ids, won)| (!*won).then_some(ids[5]))
            .collect();
        assert_eq!(
            losses,
            if ending.defend() {
                vec![726, 738]
            } else {
                vec![726]
            }
        );
        let calls = self.trace.calls.borrow();
        let count = |name: &str, id| calls.iter().filter(|(s, i)| s == name && *i == id).count();
        assert_eq!(count("Q01", 2003), if ending.snow_first() { 2 } else { 1 });
        assert_eq!(count("Q01", 1420), 1);
        assert_eq!(count("Q13", 1413), 1);
        for id in [500, 111, 108, 107, 112] {
            assert_eq!(count("M01", id), usize::from(reload), "M01/{id}");
        }
        let locks: Vec<_> = calls
            .iter()
            .filter_map(|(map, pid)| (map == "M17" && matches!(*pid, 500..=502)).then_some(*pid))
            .collect();
        assert_eq!(
            locks,
            if reload {
                vec![500, 502, 501]
            } else {
                vec![500, 502]
            }
        );
        assert_eq!(count("M06", 500), usize::from(reload));
        assert_eq!(count("M06", 118), if reload { 2 } else { 0 });
        assert_eq!(count("M06", 501), 1);
        for id in 501..=507 {
            assert_eq!(count("M11", id), 1, "M11/{id}");
        }
        for id in [103, 502, 104, 105] {
            assert_eq!(count("M15", id), 1, "M15/{id}");
        }
        for id in [500, 501, 502] {
            assert_eq!(count("M22", id), 1, "M22/{id}");
        }
        assert_eq!(count("M23", 500), 4);
        assert_eq!(count("M23", 105), 1);
        assert_eq!(count("M11", 500), 4);
        for id in [500, 506, 507, 505] {
            assert_eq!(count("M24", id), 1, "M24/{id}");
        }
        let pair = |map, a, b, second: bool| {
            assert_eq!(
                (count(map, a), count(map, b)),
                if second { (0, 1) } else { (1, 0) },
                "{map}/{a}/{b}"
            );
        };
        pair("M21", 1001, 1002, ending.snow_first());
        pair("M24", 1005, 1006, ending.magic_sword());
        pair("Q08", 1024, 1025, ending.magic_sword());
        assert_eq!(count("Q08", 1026), 1);
        let huaying = ending == Ending::Huaying;
        let zixuan = ending.ends_at_shushan() && !huaying;
        pair("Q08", 1027, 1028, !zixuan);
        assert_eq!(count("Q08", 1029), usize::from(!ending.ends_at_shushan()));
        let vm = self.route.director.sce_vm();
        let state = vm.global_state().persistent_state();
        let favor = [1, 2, 3, 5].map(|id| state.favor(id));
        eprintln!("final favor {favor:?}");
        if huaying {
            for (name, pid, n, flag) in [
                ("Q03", 1102, 1, -32757),
                ("Q05", 1301, 2, -32751),
                ("Q09", 1302, 1, -32745),
            ] {
                assert_eq!(count(name, pid), n);
                assert_eq!(state.get_global(flag), Some(1));
            }
            assert_eq!(favor[3], 60);
            assert!(favor[0..3].iter().all(|v| *v < favor[3]));
        }
        if zixuan {
            assert!([favor[0], favor[1], favor[3]].iter().all(|v| *v < favor[2]));
        }
        if ending.ends_at_shushan() {
            assert!(!calls.iter().any(|(s, _)| s == "M25"));
        } else {
            pair("M25", 1002, 1003, ending.magic_sword());
            pair("M25", 1005, 1006, ending.defend());
        }
        let end = ending.movie();
        let movies = self.trace.movies.borrow();
        assert!(
            movies.ends_with(&[end.to_string(), "END".into()]),
            "{movies:?}"
        );
        let loads = self.trace.loads.borrow();
        let expected_loads = match ending {
            Ending::Zixuan | Ending::ZixuanMagic => 319,
            Ending::Huaying => 320,
            _ if reload => 330,
            _ => 322,
        };
        assert_eq!(loads.len(), expected_loads);
        if ending.ends_at_shushan() {
            let (site, room) = loads.last().unwrap();
            assert_eq!(
                site,
                match ending {
                    Ending::Zixuan => "Q08/1027+4614",
                    Ending::ZixuanMagic => "Q08/1027+1105",
                    Ending::Huaying => "Q08/1028+5110",
                    _ => unreachable!(),
                }
            );
            assert_eq!(room, if huaying { "Q08/HN01A" } else { "Q08/Q08" });
        }
        assert!(loads.iter().all(|(_, target)| !target.is_empty()));
        let mut seen = 0;
        for (index, (source, target, _)) in INDIRECT.iter().copied().enumerate() {
            let expected = match index + 1 {
                7 | 19 => !ending.snow_first(),
                16 | 18 => ending.snow_first(),
                _ => true,
            };
            let mut matches = loads.iter().filter(|(site, _)| site == source);
            let found = matches.next().map(|(_, scene)| scene.as_str());
            assert_eq!(
                found,
                expected.then_some(target),
                "registered room for {source}"
            );
            assert!(matches.next().is_none(), "repeated {source}");
            seen += usize::from(found.is_some());
        }
        assert_eq!(seen, 17);
        eprintln!(
            "verified {end} + END, title request, {} battles, {} barriers, {seen} indirect loads",
            self.fights.len(),
            self.barriers
        );
    }
}

fn play(ending: Ending, reload: bool, stride: f32) {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        // Keep the actual game identity even though the parent is temporary.
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = Journey::start(assets, ui, app, ending.defend());
        j.route.director.props.borrow_mut().simulate_beta_encounters = true;
        let menu = j.route.director.sce_vm().global_state().menu_state();
        assert!(!menu.skip_field_battles());
        menu.set_skip_field_battles(true);
        assert!(menu.skip_field_battles());
        drop(menu);
        j.stride = stride;
        eprintln!("stick update limit {stride} units, field speed 175 units per second");
        j.advance();
        let mut resumes = 0;
        for (line_no, line) in include_str!("journey.txt").lines().enumerate() {
            let mut tokens = line.split_whitespace().peekable();
            let Some(first) = tokens.peek().copied() else {
                continue;
            };
            if first == "#" {
                continue;
            }
            if let Some(included) = ending.includes(first, reload) {
                if !included {
                    continue;
                }
                tokens.next();
            }
            for token in tokens {
                assert!(!j.ended, "unexpected title return before {token}");
                if token == "save" {
                    if reload {
                        j.resume(assets, ui, app);
                        resumes += 1;
                    }
                    continue;
                }
                let before = j.trace.calls.borrow().len();
                let first_load = j.trace.loads.borrow().len();
                if let Err(err) = j.instruction(token) {
                    panic!(
                        "journey.txt line {}, {token} at {} -- {err}",
                        line_no + 1,
                        j.at()
                    );
                }
                let at = j.at();
                for (site, actual) in &j.trace.loads.borrow()[first_load..] {
                    if let Some((_, target, stop)) = INDIRECT.iter().find(|(src, _, _)| src == site)
                    {
                        assert_eq!(actual, target, "first map from {site}");
                        assert!(
                            at.to_ascii_uppercase().starts_with(stop),
                            "{site} resumed at {at}, expected {stop}"
                        );
                    }
                }
                eprintln!(
                    "step {token} -> {at} {:?}",
                    &j.trace.calls.borrow()[before..]
                );
            }
        }
        assert_eq!(resumes, if reload { 18 } else { 0 });
        j.verify_end(ending, reload);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_longkui_to_end5() {
    play(Ending::Reunion, false, 175. / 30.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_snow_to_end2() {
    play(Ending::Longkui, false, 175. / 60.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal with in-game saves"]
fn shipped_journey_resumes_to_end5() {
    // Also cover the native 18-unit step cap on a slower device.
    play(Ending::Reunion, true, 18.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_xuejian_to_end1() {
    play(Ending::Xuejian, false, 18.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_zixuan_to_end3() {
    play(Ending::Zixuan, false, 18.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_zixuan_magic_to_end3() {
    play(Ending::ZixuanMagic, false, 18.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_huaying_to_end4() {
    play(Ending::Huaying, false, 18.);
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui, long story traversal"]
fn shipped_journey_magic_to_end5() {
    play(Ending::ReunionMagic, false, 18.);
}

// Focused regression cases may start from a fixture. Never seed a
// checkpoint or edit the field state in the full journeys above.
fn checkpoint(
    assets: &Rc<AssetManager>,
    ui: &Rc<UiManager>,
    app: &str,
    (map, room, stage, cell): (&str, &str, i32, Cell),
    configure: impl FnOnce(&mut PersistentState),
) -> Journey {
    let mut seed = PersistentState::new(app.into());
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    configure(&mut seed);
    seed.set_scene_name(map.into(), room.into());
    seed.set_global(i16::MIN, stage);
    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    manager.push_scene(assets.load_scn(map, room));
    let comp = manager.scn_scene().unwrap();
    seed.set_position(field_cell(comp.inner::<ScnScene>(), cell.0, cell.1));
    seed.try_save(1).unwrap();
    manager.pop_scene();
    let trace = Trace::default();
    let route = Route::load_with_audio(app, assets, ui, "wg005", Default::default(), trace.clone());
    Journey::from_route(route, trace, false)
}

fn step(j: &mut Journey, seq: &str) {
    for token in seq.split_whitespace() {
        j.instruction(token)
            .unwrap_or_else(|err| panic!("{token} at {} -- {err}", j.at()));
    }
}

fn watch_actor_visibility(
    j: &Journey,
    map: &'static str,
    room: &'static str,
    id: i32,
) -> Rc<RefCell<Vec<bool>>> {
    let states = Rc::new(RefCell::new(Vec::new()));
    let observed = states.clone();
    let manager = j.route.manager.clone();
    let mut vm = j.route.director.sce_vm_mut();
    let filter = &mut vm.state_mut().context_mut().command_filter;
    let mut prior = filter.take().unwrap();
    *filter = Some(Box::new(move |op, command| {
        if let Some(c) = manager.scn_scene() {
            let scene = c.inner::<ScnScene>();
            if scene.name().eq_ignore_ascii_case(map) && scene.sub_name().eq_ignore_ascii_case(room)
            {
                let visible = scene.get_role_entity(id).unwrap().visible();
                let mut flags = observed.borrow_mut();
                if flags.last() != Some(&visible) {
                    flags.push(visible);
                }
            }
        }
        prior(op, command)
    }));
    states
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_first_action_can_still_introduce_a_hidden_actor() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let mut j = checkpoint(
            assets,
            ui,
            dir.to_str().unwrap(),
            ("Q05", "Q05", 60800, (40, 149)),
            |s| {
                for id in [1, 2] {
                    s.party_mut().set_in_team(id, true);
                }
            },
        );
        // Q05/511 +174 introduces #4 with an action, without a preceding
        // RoleActive(4, 1). +7206 dismisses him at the end of the scene.
        let states = watch_actor_visibility(&j, "Q05", "N06", 4);
        step(&mut j, "e511 !60802");
        assert_eq!(*states.borrow(), [false, true, false]);
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_penglai_dismissed_actor_stays_offstage_through_dialogue_and_reload() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = checkpoint(assets, ui, app, ("Q04", "Q04", 21300, (56, 147)), |seed| {
            for id in [1, 3] {
                seed.party_mut().set_in_team(id, true);
            }
        });
        // Record actual scene changes between VM commands. In particular,
        // +2523 must still reveal B21 before +2651 dismisses it. An end-only
        // check would miss both a suppressed entrance and a brief reappearance.
        let changes = watch_actor_visibility(&j, "Q04", "N03", 13);
        step(&mut j, "e431 !21400");
        assert_eq!(*changes.borrow(), [false, true, false]);
        let check = |j: &Journey| {
            let comp = j.route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert!(scene.sub_name().eq_ignore_ascii_case("N03"));
            assert!(scene.get_role_entity(11).unwrap().visible());
            for id in 12..=14 {
                let actor = scene.get_role_entity(id).unwrap();
                assert!(!actor.visible(), "unexpected actor {id}");
                let role = RoleController::get_role_controller(actor).unwrap();
                assert!(!role.inner::<RoleController>().is_active());
            }
            assert!(j.route.director.sce_vm().global_state().adv_input_enabled());
        };
        for next in ["t1002 !21401", "t1002 !21500", "e436 @Q04/Q04P"] {
            check(&j);
            // Recreate a Beta 77 save that still contains the dismissed model.
            let comp = j.route.manager.scn_scene().unwrap();
            let entity = comp.inner::<ScnScene>().get_role_entity(13).unwrap();
            let role = RoleController::get_role_controller(entity).unwrap();
            role.inner::<RoleController>().set_active(true);
            j.route
                .director
                .sce_vm()
                .global_state()
                .persistent_state()
                .try_save(1)
                .unwrap();
            drop(role);
            drop(comp);
            drop(j);
            let trace = Trace::default();
            let route =
                Route::load_with_audio(app, assets, ui, "wg005", Default::default(), trace.clone());
            j = Journey::from_route(route, trace, false);
            check(&j);
            step(&mut j, next);
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_penglai_entry_roles_follow_the_story_and_answer_both_inputs() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let visible = |j: &Journey| {
            let comp = j.route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            (12..=25).filter(|&id| scene.get_role_entity(id).unwrap().visible()).collect::<Vec<_>>()
        };
        for (stage, expected) in [
            (21400, vec![12, 23, 24, 25]),
            (21500, vec![12]),
            (110900, (12..=22).collect()),
            (21300, vec![23, 24, 25]),
        ] {
            let mut j = checkpoint(assets, ui, app, ("Q04", "Q04", stage, (56, 147)), |_| {});
            assert_eq!(visible(&j), expected, "stage {stage}");
            if stage != 21300 {
                continue;
            }

            // Reproduce a Beta 76 slot with all ten later residents visible.
            let comp = j.route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            for id in 13..=22 {
                let e = scene.get_role_entity(id).unwrap();
                RoleController::get_role_controller(e).unwrap().inner::<RoleController>().set_active(true);
            }
            assert_eq!(visible(&j).len(), 13);
            j.route.director.sce_vm().global_state().persistent_state().try_save(1).unwrap();
            drop(comp);
            drop(j);
            let trace = Trace::default();
            let r = Route::load_with_audio(app, assets, ui, "wg005", Default::default(), trace.clone());
            j = Journey::from_route(r, trace, false);
            assert_eq!(visible(&j), expected);
            let messages = Rc::new(std::cell::Cell::new(0));
            let seen = messages.clone();
            j.route.director.sce_vm_mut().state_mut().context_mut().command_filter =
                Some(Box::new(move |op, _| {
                    if op == 62 {
                        seen.set(seen.get() + 1);
                    }
                    true
                }));
            for id in [23, 24, 25] {
                j.walk(Goal::Use(ClickTarget::Role(id, 1215))).unwrap();
                for input in ["p".to_owned(), format!("xr{id}")] {
                    let before = messages.get();
                    let calls = j.trace.calls.borrow().len();
                    step(&mut j, &input);
                    assert_eq!(messages.get(), before + 1, "role {id}, {input}");
                    assert_eq!(&j.trace.calls.borrow()[calls..], &[("Q04".into(), 1215)]);
                    assert!(j.route.director.sce_vm().global_state().adv_input_enabled());
                }
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_penglai_censer_returns_home_after_each_underground_trip() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let mut j = checkpoint(
            assets, ui, dir.to_str().unwrap(), ("M06", "2", 21300, (179, 171)),
            |s| s.skip_field_battles = true,
        );
        let censer = |j: &Journey| {
            let comp = j.route.manager.scn_scene().unwrap();
            let scene = comp.inner::<ScnScene>();
            assert_eq!(scene.sub_name(), "2");
            let root = scene.get_root_object(9).unwrap();
            assert!(root.visible());
            let pos = root.transform().borrow().position();
            assert_eq!(scene.nav().get(0, 184, 170).unwrap().distance_to_border, 0);
            pos
        };
        let home = censer(&j);
        // Push from the same cell. Object-target navigation would silently
        // chase a drifting model and can mask the first bad return.
        for (trip, input) in ["p", "p", "xo9"].into_iter().enumerate() {
            step(&mut j, "c179,171");
            step(&mut j, input);
            step(&mut j, "@M06/3 !21300 e118 @M06/2 !21300");
            let at = censer(&j);
            assert!(Vec3::sub(&at, &home).norm() < 0.01, "trip {trip}: {at:?} != {home:?}");
            let calls = j.trace.calls.borrow();
            for pid in [500, 118] {
                assert_eq!(calls.iter().filter(|(map, n)| map == "M06" && *n == pid).count(), trip + 1);
            }
            assert!(!calls.iter().any(|(map, n)| map == "M06" && *n == 117));
            assert!(j.route.director.sce_vm().global_state().adv_input_enabled());
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_underworld_reverses_five_locks_and_traverses_all_22_doors() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = checkpoint(assets, ui, app, ("M21", "1", 121100, (17, 72)), |s| {
            prepare_story_party(s, assets, 50);
            // Model a pre-world-map slot. The old save has no destination
            // bitset. Recover the previous unlocks from the story chapter;
            // a new game's explicit zero would intentionally block flight.
            let mut old = serde_json::to_value(&*s).unwrap();
            assert_eq!(
                old.as_object_mut().unwrap().remove("world_destinations"),
                Some(0.into())
            );
            *s = serde_json::from_value(old).unwrap();
        });
        j.stride = 175. / 30.;
        let blocked = |j: &Journey, event| {
            let at = j.at();
            assert!(
                j.walk(Goal::Event(event))
                    .unwrap_err()
                    .starts_with("reachable=")
            );
            assert_eq!(j.at(), at);
        };
        step(
            &mut j,
            "c185,73 p e101 @M21/2 g1 c161,102 k11 g3 c184,72 p e107 @M21/6",
        );
        step(&mut j, "c179,73 p e121 @M21/8 e116 @M21/4");
        // Entering a closed lane from behind must leave its return portal usable.
        blocked(&j, 113);
        step(&mut j, "e115 @M21/8 e122 @M21/6 c179,83 p");
        blocked(&j, 121);
        blocked(&j, 120);
        step(&mut j, "c179,79 p e120 @M21/5 e104 @M21/1");
        blocked(&j, 101);
        step(&mut j, "e103 @M21/5 e114 @M21/4 e110 @M21/3");
        blocked(&j, 106);
        step(&mut j, "e109 @M21/4 e113 e119 e108 e102 @M21/1");
        step(
            &mut j,
            "c185,63 p c185,67 p e103 e114 c188,76 p e115 e116 @M21/4",
        );
        step(
            &mut j,
            "c188,66 p c188,70 p e117 @M21/7 g1 c99,141 k7 g3 c125,94",
        );
        assert!(j.route.director.can_save_here());
        j.resume(assets, ui, app);
        // Return through four visited rooms. The locks and cleared obstacles
        // must persist until we deliberately reverse the other two switches.
        step(
            &mut j,
            "e118 e113 e119 e108 @M21/2 c184,82 p c184,78 p e105 e106 e105 @M21/3",
        );
        step(
            &mut j,
            "c194,85 p e109 e110 c194,76 p c194,80 p e111 e112 e111 @M21/9 c144,140",
        );
        assert!(j.route.director.can_save_here());
        j.resume(assets, ui, app);
        step(&mut j, "e1002 !121200 e2056");
        assert!(j.route.director.sce_vm().world_map_open());
        step(&mut j, "f28 @Q08/q08p !121200");
        assert_eq!(j.fights, [([0, 0, 0, 723, 724, 0], true)]);
        let calls = j.trace.calls.borrow();
        for id in 101..=122 {
            assert!(
                calls.iter().any(|(map, p)| map == "M21" && *p == id),
                "M21/{id}"
            );
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_sword_grave_crosses_six_crate_tops_and_leaves_after_reload() {
    with_scene_assets(|assets, ui| {
        for hz in [30., 60.] {
            let slot = TestSlot::new();
            let dir = slot.0.join(PAL3_APP_NAME);
            let app = dir.to_str().unwrap();
            // All three plates check the weight of the four travelers.
            let mut j = checkpoint(assets, ui, app, ("M24", "3", 140600, (137, 8)), |seed| {
                for id in [1, 2, 3] {
                    assert!(seed.party_mut().set_in_team(id, true));
                }
            });
            j.stride = 175. / hz;
            let top = |j: &mut Journey, cell, height: f32| {
                j.walk(Goal::Step(cell))
                    .unwrap_or_else(|e| panic!("{cell:?} at {} -- {e}", j.at()));
                assert!(
                    (j.position().y - height).abs() < 0.01,
                    "{} {:?}",
                    j.at(),
                    j.position()
                );
            };
            step(&mut j, "c124,91 w180");
            // The isolated lower group is unreachable before the bridge.
            let before = j.at();
            assert!(
                j.walk(Goal::Step((143, 159)))
                    .unwrap_err()
                    .starts_with("reachable=")
            );
            assert_eq!(j.at(), before);
            // The immovable pair must support a real stick crossing.
            top(&mut j, (56, 6), 109.556);
            top(&mut j, (50, 6), 110.464);
            step(&mut j, "c32,33 w260 c81,108 w240 c18,67");
            assert!(j.route.director.can_save_here());
            j.resume(assets, ui, app);
            for cell in [(143, 159), (124, 174), (120, 174), (120, 169)] {
                top(&mut j, cell, 109.556);
            }
            step(&mut j, "e113 @M24/4 !140600");
            let calls = j.trace.calls.borrow();
            for event in [505, 113] {
                assert_eq!(
                    calls
                        .iter()
                        .filter(|(s, i)| s == "M24" && *i == event)
                        .count(),
                    1
                );
            }
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_stealth_checkpoint_reaches_goal_after_loading() {
    with_scene_assets(|assets, ui| {
        for (map, room, stage, cell, before, after) in [
            // An old save in the yard has no hide_fight_elapsed field.
            (
                "Q01",
                "ya",
                30901,
                (50, 47),
                "e101 w85 e139 w33 c46,21 c31,49 w80 e141",
                "e150 l8 e160 w120 o6 !30902",
            ),
            // Saving after the guards have turned must not send them
            // across the player's escape route towards waypoint zero.
            (
                "Q09",
                "ca",
                71000,
                (98, 168),
                // The guards also move during the retry fade (77 ticks).
                "w179 c142,88 c113,92",
                "w300 c95,74 c29,93 !71100",
            ),
        ] {
            let slot = TestSlot::new();
            let dir = slot.0.join(PAL3_APP_NAME);
            let app = dir.to_str().unwrap();
            let mut j = checkpoint(assets, ui, app, (map, room, stage, cell), |_| {});
            if map == "Q09" {
                step(&mut j, "e131");
                let entrance = j.at();
                // Crossing immediately runs straight into patrol 17..23.
                assert!(j.walk(Goal::Step((142, 88))).is_err());
                j.advance();
                assert_eq!(j.at(), entrance);
                let vm = j.route.director.sce_vm();
                let state = vm.global_state().persistent_state();
                assert!(state.hide_fight_elapsed.is_some_and(|elapsed| elapsed < 1.));
                assert!(j.trace.calls.borrow().iter().any(|(_, p)| *p == 1702));
            }
            step(&mut j, before);
            j.resume(assets, ui, app);
            step(&mut j, after);
            let calls = j.trace.calls.borrow();
            let count = |id| calls.iter().filter(|(_, p)| *p == id).count();
            assert_eq!((count(1701), count(1702)), (1, usize::from(map == "Q09")));
            assert!(
                j.route
                    .director
                    .sce_vm()
                    .global_state()
                    .persistent_state()
                    .hide_fight_elapsed
                    .is_none()
            );
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_well_opposite_switch_opens_the_wall_and_both_shafts_work() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let app = dir.to_str().unwrap();
        let mut j = checkpoint(assets, ui, app, ("M15", "1", 71800, (14, 11)), |s| {
            prepare_story_party(s, assets, 35);
        });
        j.stride = 175. / 30.;
        let wall = |j: &Journey, closed: bool| {
            let c = j.route.manager.scn_scene().unwrap();
            let s = c.inner::<ScnScene>();
            assert_eq!(s.get_root_object(15).unwrap().visible(), closed);
            assert_eq!(s.get_root_object(31).unwrap().visible(), !closed);
            assert_eq!(
                s.nav().get(0, 127, 90).unwrap().distance_to_border == 0,
                closed
            );
        };
        step(&mut j, "e101 @M15/2");
        wall(&j, true);
        let here = j.at();
        assert!(
            j.walk(Goal::Event(105))
                .unwrap_err()
                .starts_with("reachable=")
        );
        assert_eq!(j.at(), here);
        step(&mut j, "o11 c193,110 c193,101");
        assert_eq!(j.layer(), 1);
        j.resume(assets, ui, app);
        wall(&j, true);
        step(&mut j, "c222,152 c222,156 @M15/3 o3 c6,153 c6,156 @M15/2");
        assert_eq!(j.layer(), 1);
        wall(&j, false);
        step(&mut j, "c186,93 c186,92");
        assert_eq!(j.layer(), 0);
        step(&mut j, "o7 c52,110 c52,101");
        assert_eq!(j.layer(), 1);
        j.resume(assets, ui, app);
        wall(&j, false);
        step(&mut j, "c45,93 c45,92");
        assert_eq!(j.layer(), 0);
        step(&mut j, "e105 !72000 @M15/c");
        step(
            &mut j,
            "l3 c49,16 @M15/d c139,76 @M15/b1 c43,79 @M15/c1 l37 l7 c18,10 @M15/a",
        );
        let trace = j.trace.calls.borrow();
        for pid in [103, 502, 104, 105] {
            assert_eq!(
                trace
                    .iter()
                    .filter(|(m, p)| m == "M15" && *p == pid)
                    .count(),
                1
            );
        }
    });
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and desktop ImGui"]
fn shipped_dadukou_rest_stages_xuejian_and_returns_control() {
    with_scene_assets(|assets, ui| {
        let slot = TestSlot::new();
        let dir = slot.0.join(PAL3_APP_NAME);
        let j = checkpoint(
            assets,
            ui,
            dir.to_str().unwrap(),
            ("M03", "1", 20300, (11, 34)),
            |seed| {
                seed.party_mut().set_in_team(1, true);
                seed.skip_field_battles = true;
            },
        );
        j.walk(Goal::Event(1001)).unwrap();
        let r = &j.route;
        let scene = r.manager.scn_scene().unwrap();
        let xue = scene.inner::<ScnScene>().get_role_entity(1).unwrap();
        assert!(!xue.visible());

        // Observe the original commands without injecting a menu choice or
        // skipping the walk. At 60 Hz the old origin-to-bank path took 2260 frames.
        let dialogue = Rc::new(std::cell::Cell::new(false));
        let seen = dialogue.clone();
        {
            let mut vm = r.director.sce_vm_mut();
            vm.state_mut().context_mut().command_filter = Some(Box::new(move |op, _| {
                if op == 62 {
                    seen.set(true);
                }
                true
            }));
        }
        let mut opened = None;
        for frame in 0..(60 * 10) {
            r.tick(1. / 60.);
            if opened.is_none() && xue.visible() {
                assert!(!r.director.sce_vm().global_state().adv_input_enabled());
                assert!(Vec3::sub(&xue.transform().borrow().position(), &j.position()).norm() < 4.);
                opened = Some(frame);
            }
            if dialogue.get() {
                let frames = frame - opened.expect("TeamOpen must stage Xuejian before dialogue");
                assert!(
                    (60..=100).contains(&frames),
                    "bank walk took {frames} frames"
                );
                break;
            }
        }
        assert!(dialogue.get(), "no dialogue at {}", j.at());
        assert!(xue.visible());
        for frame in 0..(30 * 180) {
            if frame % 9 == 0 {
                r.input.borrow().tap(Key::GamePadEast);
            }
            r.tick(DT);
            r.input.borrow().end_frame();
            if !r.director.sce_vm().is_busy() {
                break;
            }
        }
        assert_eq!(j.stage(), 20500);
        let vm = r.director.sce_vm();
        assert!(!vm.is_busy());
        assert!(vm.global_state().adv_input_enabled());
        assert!(!xue.visible());
        assert!(vm.global_state().persistent_state().party().contains(1));
        drop(vm);

        // The next trigger opens the party again on the bank. Xuejian does
        // not get an explicit RoleActive until *after* the four-enemy battle.
        dialogue.set(false);
        j.walk(Goal::Event(1002)).unwrap();
        for _ in 0..(30 * 20) {
            r.tick(DT);
            if dialogue.get() {
                break;
            }
        }
        assert!(dialogue.get(), "no dock dialogue at {}", j.at());
        assert!(xue.visible() && xue.get_rendering_component().is_some());
        let position = xue.transform().borrow().position();
        assert!(Vec3::sub(&position, &j.position()).norm() < 120.);
        let world = r.manager.scene().unwrap();
        let camera = world.camera();
        use radiance::math::Mat44;
        let view = Mat44::multiplied(camera.projection_matrix(), &Mat44::inversed(&camera.transform().matrix()));
        let [x, y] = crate::scripting::sce::project_world_point(
            &view, Vec3::new(position.x, position.y + 36., position.z), [960., 544.],
        ).expect("Xuejian must be in front of the dock camera");
        eprintln!("M03/1002 first line: Xuejian at {position:?}, projected {x},{y}");
        assert!((0.0..960.).contains(&x) && (0.0..544.).contains(&y));
    });
}
