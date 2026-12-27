//! SCE 127 owns the controls until the last stretch of water. The SCE
//! callback, not this controller, loads the destination and advances story.
use super::{SceCommandLoadScene, SceCommandPlaySound};
use crate::{
    GameType,
    openpal3::{
        combat::CombatRng,
        directors::SceneManagerExtensions,
        loaders::nav_loader::{NavMap, NavMapPoint},
        loaders::pol::try_create_entity_from_pol_model,
        scene::{RoleController, ScnScene},
        states::pickup::PickupSource,
    },
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::{
    comdef::{IEntity, IEntityExt, ISceneExt, ISceneManager},
    input::{Axis, Key},
    math::{Mat44, Transform, Vec3},
    scene::Camera,
};
use std::fmt;

const BOAT: &str = "/basedata/basedata/SubGame/Row/Q17/Q17/Q17.POL";

// The PC camera follows the pivot at height 168 and distance 260
// (0x5353a0). The 4:3 FOV is calibrated to an 8.7% hull width on Vita.
const ROW_FOV43: f32 = 45.;

fn follow_boat(camera: &mut Camera, p: &Vec3) {
    camera
        .transform_mut()
        .set_position(&Vec3::new(p.x, p.y + 168., p.z - 260.))
        .look_at(p);
}

#[derive(Clone)]
pub struct SceCommandEntryRow {
    loader: SceCommandLoadScene,
    proc_id: i32,
    map: &'static str,
    section: usize,
    leg: Option<Box<Leg>>,
    score: Score,
    loot: LootNotices,
}

impl fmt::Debug for SceCommandEntryRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SceCommandEntryRow")
            .field("loader", &self.loader)
            .field("proc_id", &self.proc_id)
            .field("playing", &self.leg.is_some())
            .finish()
    }
}

impl SceCommandEntryRow {
    pub fn new(id: i32, proc_id: i32) -> Self {
        let map = match id {
            0 => "m04",
            1 => "m05",
            _ => panic!("unknown EntryRow id: {id}"),
        };
        Self {
            loader: SceCommandLoadScene::new(map.into(), "1".into()),
            proc_id,
            map,
            section: 1,
            leg: None,
            score: Score::new(rand::random()),
            loot: LootNotices::default(),
        }
    }
}

impl SceCommand for SceCommandEntryRow {
    fn blocks_script(&self) -> bool {
        true
    }

    fn loads_scene(&self) -> bool {
        // Ordinary scene ticks, input and rendering must run between loads.
        self.leg.is_none()
    }

    fn update(
        &mut self,
        manager: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        dt: f32,
    ) -> bool {
        let river = self.map == "m04";
        let count = if river { 2 } else { 3 };
        if self.leg.is_none() {
            if !self.loader.update(manager.clone(), ui, state, dt) {
                return false;
            }
            if state.asset_mgr().game() != GameType::PAL3 {
                state.call_proc(self.proc_id as u32);
                return true;
            }
            state.global_state_mut().set_adv_input_enabled(false);
            let component = manager.scn_scene().unwrap();
            let scene = component.inner::<ScnScene>();
            let first = self.section == 1 && !self.score.retried;
            let Some(mut leg) = scene.rowing_map().and_then(|map| Leg::new(map, first)) else {
                log::error!(
                    "PAL3 rowing missing start on {}/{}",
                    self.map,
                    self.section
                );
                state.call_proc(self.proc_id as u32);
                return true;
            };
            let assets = state.asset_mgr();
            let root = manager.scene().unwrap();
            let hull = match try_create_entity_from_pol_model(
                &assets.component_factory(),
                assets.vfs(),
                BOAT,
                "ROW_BOAT".into(),
                true,
            ) {
                Ok(entity) => {
                    root.add_entity(entity.clone());
                    Some(entity)
                }
                Err(err) => {
                    log::warn!("PAL3 rowing using helm marker: {err:#}");
                    None
                }
            };
            if let Some(player) = manager.get_resolved_role(state, -1)
                && let Some(owner) = RoleController::get_role_controller(player)
            {
                owner.inner::<RoleController>().set_active(false);
            }
            root.camera_mut().set_fov43(ROW_FOV43.to_radians());
            log::info!(
                "PAL3 rowing begin {}/{} model={}",
                self.map,
                self.section,
                hull.is_some()
            );
            leg.hull = hull;
            leg.place(&manager);
            self.leg = Some(Box::new(leg));
            state.set_curtain(0.);
            return false;
        }

        let leg = self.leg.as_mut().unwrap();
        let input = Controls::read(state);
        let component = manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let before = self.score.chests;
        let outcome = scene.rowing_map().map_or(Outcome::Invalid, |map| {
            leg.advance(map, input, dt, &mut self.score, |p| {
                scene.collect_floating_chests(p)
            })
        });
        if self.score.chests != before {
            // The field HUD is suspended throughout op127. Drain the actual
            // grants here, before a section change can freeze the director.
            let rewards = scene.take_pickup_rewards();
            let data = state.asset_mgr().stats_data();
            let (rows, sounds) = PickupSource::FloatingChest.apply(
                &mut state.global_state_mut().persistent_state_mut(),
                &data,
                rewards,
            );
            log::info!("PAL3 rowing loot {}/{} {rows:?}", self.map, self.section);
            self.loot.push(rows);
            for _ in 0..sounds {
                SceCommandPlaySound::new("wa006".into(), 1).initialize(manager.clone(), state);
            }
        }
        leg.place(&manager);
        if outcome == Outcome::Playing {
            leg.draw(ui, river, self.section, count, &self.score);
            self.loot.draw(ui, dt);
            return false;
        }

        log::info!(
            "PAL3 rowing {outcome:?} {}/{} hp={} chests={} bumps={}",
            self.map,
            self.section,
            self.score.hp,
            self.score.chests,
            self.score.bumps
        );
        self.leg = None;
        state.set_curtain(1.);
        match outcome {
            Outcome::Retry(assisted) => {
                self.score.retry(assisted);
                self.section = 1;
            }
            Outcome::Next if self.section < count => self.section += 1,
            _ => {
                if outcome != Outcome::Land {
                    log::error!("PAL3 rowing invalid route, resuming proc {}", self.proc_id);
                }
                state.call_proc(self.proc_id as u32);
                return true;
            }
        }
        self.loader = SceCommandLoadScene::new(self.map.into(), self.section.to_string());
        false
    }
}

// Keep the receipt with the voyage, across legs and retries. Only visible
// lines age, so collecting several rewards together cannot hide one.
#[derive(Clone, Default)]
struct LootNotices(Vec<(String, f32)>);

impl LootNotices {
    const ROWS: usize = 3;

    fn push(&mut self, lines: Vec<String>) {
        self.0.extend(lines.into_iter().map(|line| (line, 3.)));
    }

    fn advance(&mut self, dt: f32) {
        for (_, left) in self.0.iter_mut().take(Self::ROWS) {
            *left -= dt.max(0.);
        }
        self.0.retain(|(_, left)| *left > 0.);
    }

    fn draw(&mut self, ui: &Ui, dt: f32) {
        if self.0.is_empty() {
            return;
        }
        let list = ui.get_foreground_draw_list();
        let line = ui.text_line_height();
        let mut y = 34. + line;
        for (text, left) in self.0.iter().take(Self::ROWS) {
            let alpha = (left * 3.).min(1.);
            let width = ui.calc_text_size(text)[0];
            list.add_rect(
                [14., y],
                [40. + width, y + line + 14.],
                [0.025, 0.085, 0.115, 0.9 * alpha],
            )
            .filled(true)
            .build();
            list.add_rect([14., y], [17., y + line + 14.], [0.34, 0.91, 0.79, alpha])
                .filled(true)
                .build();
            list.add_text([27., y + 7.], [1., 0.86, 0.5, alpha], text);
            y += line + 18.;
        }
        self.advance(dt);
    }
}

#[derive(Clone, Copy, Default)]
struct Controls {
    helm: f32,
    confirm: bool,
    held: bool,
    assist: bool,
}

impl Controls {
    fn read(state: &SceState) -> Self {
        let input = state.input();
        let down = |key| input.get_key_state(key).is_down();
        let right = down(Key::GamePadDPadRight) || down(Key::Right);
        let left = down(Key::GamePadDPadLeft) || down(Key::Left);
        let stick = input.get_axis_state(Axis::LeftStickX).value();
        let helm = if left {
            -1.
        } else if right {
            1.
        } else if stick.abs() > 0.18 {
            stick.clamp(-1., 1.)
        } else {
            0.
        };
        let keys = [Key::GamePadEast, Key::F, Key::Space];
        Self {
            helm,
            confirm: keys.iter().any(|&key| input.get_key_state(key).pressed()),
            held: keys.into_iter().any(down) || down(Key::GamePadWest) || down(Key::R),
            assist: input.get_key_state(Key::GamePadWest).pressed()
                || input.get_key_state(Key::R).pressed(),
        }
    }
}

// 0x533250 consumes a scaled time value. This capture omits the data
// segment containing its multiplier. Use a fixed 60 Hz integration step
// at approximately Beta 72's cruise pace until that scalar is measured.
const TICK: f32 = 1. / 60.;
const STEP: f32 = 1.5;
const SPEED: f32 = 2.26;
const FORWARD: f32 = SPEED * STEP;
const START_Z: f32 = 528.;
const WATERLINE: f32 = 58.;
const MAX_HP: i32 = 1000;
// Half the shipped Q17.POL local X/Z spans. Also used if rendering fails.
const HALF_WIDTH: f32 = 16.215847;
const HALF_LENGTH: f32 = 36.80922;

#[derive(Clone)]
struct Score {
    chests: usize,
    bumps: usize,
    hp: i32,
    cooldown: u16,
    rng: CombatRng,
    retried: bool,
    assisted: bool,
}

impl Score {
    fn new(seed: u32) -> Self {
        Self {
            chests: 0,
            bumps: 0,
            hp: MAX_HP,
            cooldown: 0,
            rng: CombatRng::new(seed),
            retried: false,
            assisted: false,
        }
    }

    fn retry(&mut self, assisted: bool) {
        // Claimed boxes and the random stream survive a route restart.
        self.retried = true;
        self.assisted = assisted;
        self.bumps = 0;
        self.hp = MAX_HP;
        self.cooldown = 0;
    }

    fn contact(&mut self) {
        // 0x536160 samples on every contact. 0x5363e0 independently
        // gates actual damage until 0x5368a0 sees > 2000 ms elapsed.
        let damage = 83 + (self.rng.next_u15() % 34) as i32;
        if self.cooldown == 0 {
            self.bumps += 1;
            self.hp = (self.hp - damage).max(i32::from(self.assisted));
            self.cooldown = 121;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Ready,
    Sailing,
    Sunk,
    Stuck,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    Playing,
    Next,
    Land,
    Retry(bool),
    Invalid,
}

#[derive(Clone)]
struct Leg {
    hull: Option<ComRc<IEntity>>,
    phase: Phase,
    armed: bool,
    position: Vec3,
    course_length: f32,
    dx: f32,
    dz: f32,
    vertical: f32,
    last_sailing_x: f32,
    blocked: u16,
    ticks: u16,
    remainder: f32,
}

// Read the two raw NAV bytes independently. Walking navigation folds in
// object and platform passability and discards the rowing marker.
fn point(map: &NavMap, x: f32, z: f32) -> Option<NavMapPoint> {
    sample(map, f64::from(x), z)
}

fn sample(map: &NavMap, x: f64, z: f32) -> Option<NavMapPoint> {
    let cell = |value: f64, origin: f32| ((value - f64::from(origin)) / 12.) as i32;
    let row = map.map.get(cell(f64::from(z), map.min_coord.z) as usize)?;
    row.get(cell(x, map.min_coord.x) as usize).copied()
}

fn blocked_side(map: &NavMap, x: f32, z: f32) -> Option<f32> {
    // 0x535fd0 -> 0x532e10. First failed corner determines slide direction.
    for (side, end) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
        let corner = point(map, x + side * HALF_WIDTH, z + end * HALF_LENGTH);
        if corner.is_none_or(|cell| cell.distance_to_border as u8 <= 1) {
            return Some(side);
        }
    }
    None
}

impl Leg {
    fn new(map: &NavMap, first: bool) -> Option<Self> {
        // 0x532a80 constructs the first boat. 0x532b40 resets all later
        // sections and restarts, including the second stretch of M04.
        let x = if first { 156. } else { 80. };
        let y = point(map, x, START_Z)?.height + WATERLINE;
        // Approximate the progress meter with the first marker row. Only
        // the actual center cell below can trigger a transition.
        let end = map.map.iter().position(|row| {
            row.iter().any(|p| matches!((p.distance_to_border >> 8) as u8, 3 | 5))
        }).unwrap_or(map.map.len());
        let course_length = (map.min_coord.z + end as f32 * 12. - START_Z).max(1.);
        Some(Self {
            hull: None,
            phase: if first { Phase::Ready } else { Phase::Sailing },
            armed: false,
            position: Vec3::new(x, y, START_Z),
            course_length,
            dx: 0.,
            dz: SPEED,
            vertical: 0.,
            last_sailing_x: x,
            blocked: 0,
            ticks: 0,
            remainder: 0.,
        })
    }

    fn advance(
        &mut self,
        map: &NavMap,
        input: Controls,
        dt: f32,
        score: &mut Score,
        mut collect: impl FnMut(Vec3) -> usize,
    ) -> Outcome {
        if self.phase != Phase::Sailing {
            if self.armed && (input.confirm || input.assist) {
                if self.phase != Phase::Ready {
                    return Outcome::Retry(input.assist);
                }
                if input.confirm {
                    self.phase = Phase::Sailing;
                }
            }
            self.armed = !input.held && !input.confirm && !input.assist;
            return Outcome::Playing;
        }
        // Bound catch-up after a pause. Probe every step, including steps
        // between two rendered frames, so a chest cell cannot be skipped.
        self.remainder += dt.clamp(0., 0.1);
        while self.remainder >= TICK {
            self.remainder -= TICK;
            self.ticks += 1;
            score.cooldown = score.cooldown.saturating_sub(1);
            let helm = if score.assisted { 0. } else { input.helm };
            self.step(map, helm, score);
            let Some(cell) = point(map, self.position.x, self.position.z) else {
                return Outcome::Invalid;
            };
            score.chests += collect(self.position);
            match (cell.distance_to_border >> 8) as u8 {
                5 => return Outcome::Land,
                3 => return Outcome::Next,
                _ => {}
            }
            if score.hp == 0 || self.blocked >= 120 || self.ticks >= 60 * 180 {
                // Observed neutral routes clear every obstruction in <= 63
                // steps. Offer a fresh run instead of pinning the player.
                if score.assisted {
                    return Outcome::Invalid;
                }
                self.phase = if score.hp == 0 {
                    Phase::Sunk
                } else {
                    Phase::Stuck
                };
                self.armed = false;
                break;
            }
        }
        Outcome::Playing
    }

    fn step(&mut self, map: &NavMap, helm: f32, score: &mut Score) {
        let p = &mut self.position;
        // 0x5330f0 probes the previous displacement. A collision moves
        // sideways only and leaves both stored displacement components intact.
        let (x, z) = (p.x + self.dx, p.z + self.dz);
        if let Some(side) = blocked_side(map, x, z) {
            p.x -= side * (1.58 * STEP);
            self.blocked += 1;
            score.contact();
            return;
        }
        self.blocked = 0;
        // 0x53345a samples from the last successful advance, before any
        // slide. The upper tolerance is stored as f32, the lower stays
        // on the x87 stack. Rounding both causes accumulated height drift.
        let probe_x = f64::from(self.last_sailing_x) + f64::from(self.dx);
        if let Some(cell) = sample(map, probe_x, z) {
            let target = f64::from(cell.height) + f64::from(WATERLINE);
            let low = f64::from(p.y) - f64::from(3.2f32);
            let high = f64::from(p.y + 3.2);
            let desired = (target - target.clamp(low, high)) as f32;
            let acceleration = f64::from(STEP) * f64::from(0.026f32);
            let v = f64::from(self.vertical);
            self.vertical = f64::from(desired).clamp(v - acceleration, v + acceleration) as f32;
            p.y += (self.vertical * STEP).clamp(-FORWARD, FORWARD);
        }
        // Releasing the rudder removes acceleration, not lateral momentum.
        // Both gear bytes start at 1, so 0x532d60 keeps the initial 2.26.
        let acceleration = f64::from(helm * 0.058) * f64::from(STEP) * f64::from(1.96f32);
        self.dx = ((f64::from(self.dx) - acceleration) as f32).clamp(-FORWARD, FORWARD);
        self.dz = FORWARD;
        p.x += self.dx;
        self.last_sailing_x = p.x;
        p.z += self.dz;
    }

    fn place_hull(&self, transform: &mut Transform) {
        // 0x535f10 adds 180 degrees to yaw. Q17.POL faces local -Z.
        let yaw = self.dx.atan2(self.dz) + std::f32::consts::PI;
        transform
            .set_matrix(Mat44::new_identity())
            .rotate_axis_angle_local(&Vec3::UP, yaw)
            .set_position(&self.position);
    }

    fn place(&self, manager: &ComRc<ISceneManager>) {
        if let Some(hull) = &self.hull {
            self.place_hull(&mut hull.transform().borrow_mut());
        }
        follow_boat(&mut manager.scene().unwrap().camera_mut(), &self.position);
    }

    fn draw(&self, ui: &Ui, river: bool, section: usize, count: usize, score: &Score) {
        let [w, h] = ui.io().display_size;
        let list = ui.get_foreground_draw_list();
        let ink = [0.025, 0.085, 0.115, 0.88];
        let ivory = [1., 0.96, 0.82, 1.];
        let gold = [1., 0.79, 0.35, 1.];
        let jade = [0.34, 0.91, 0.79, 1.];
        let line = ui.text_line_height();
        let name = if river {
            if section == 1 {
                "长江上游"
            } else {
                "长江下游"
            }
        } else {
            "海上"
        };
        let progress = ((self.position.z - START_Z) / self.course_length).clamp(0., 1.);
        let label = format!(
            "{name}  {section}/{count}   {:.0}%    宝箱 {}    撞损 {}",
            (progress * 100.).floor(),
            score.chests, score.bumps
        );
        let wide = ui.calc_text_size(&label)[0];
        list.add_rect([14., 12.], [38. + wide, 26. + line], ink)
            .filled(true)
            .build();
        list.add_text([26., 19.], ivory, label);
        // The hull pivot projects to screen centre even while steering.
        let (cx, cy) = (0.5 * w, 0.5 * h);
        let value = format!("{}/{MAX_HP}", score.hp);
        let tx = (cx - 0.5 * ui.calc_text_size(&value)[0]).round();
        let ty = (cy - 0.5 * line - 1.).round();
        list.add_text([tx + 1., ty + 1.], ink, &value);
        list.add_text([tx, ty], [0.28, 1., 1., 1.], value);
        let half = (0.045 * w).round();
        let bar = (cy + 0.024 * h).round();
        list.add_rect([cx - half, bar - 5.], [cx + half, bar + 5.], ink)
            .filled(true)
            .build();
        let fill = (half - 4.) * 2. * score.hp as f32 / MAX_HP as f32;
        let start = cx - half + 4.;
        if fill > 0. {
            let color = if score.hp < 250 {
                [1., 0.31, 0.23, 1.]
            } else {
                [1., 0.63, 0.42, 1.]
            };
            list.add_rect([start, bar - 3.], [start + fill, bar + 3.], color)
                .filled(true)
                .build();
            list.add_line([start, bar - 3.], [start + fill, bar - 3.], ivory).build();
        }
        for side in [-1., 1.] {
            let x = cx + side * (half - 2.);
            list.add_line([x, bar - 3.], [x, bar + 3.], jade).thickness(2.).build();
        }
        if self.hull.is_none() {
            let (x, y) = (cx, 0.67 * h);
            list.add_triangle([x, y - 14.], [x - 10., y + 11.], [x + 10., y + 11.], gold)
                .filled(true)
                .build();
        }
        let message = match self.phase {
            Phase::Ready => "左右操舵，反向回舵，船心对准宝箱",
            Phase::Sunk => "船已损毁",
            Phase::Stuck => "船只搁浅",
            Phase::Sailing if score.assisted => "辅助航行中",
            Phase::Sailing if self.blocked > 0 => "碰撞，反向回舵",
            Phase::Sailing => return,
        };
        // The Vita font atlas omits the circle and square glyphs.
        let buttons: &[&str] = match self.phase {
            Phase::Ready => &["启航"],
            Phase::Sunk | Phase::Stuck => &["从头再来", "辅助重航"],
            Phase::Sailing => &[],
        };
        let label = ui.calc_text_size(message)[0];
        let width = buttons.iter().fold(label, |w, text| {
            w + 2.4 * line + ui.calc_text_size(text)[0]
        });
        let (x, y) = ((w - width) * 0.5, h - 44. - line);
        list.add_rect([x - 16., y - 9.], [x + width + 16., y + line + 9.], ink)
            .filled(true)
            .build();
        list.add_text([x, y], gold, message);
        let mut end = x + label;
        for (index, text) in buttons.iter().enumerate() {
            let (cx, cy, radius) = (end + 1.65 * line, y + 0.5 * line, line * 0.32);
            if index == 0 {
                list.add_circle([cx, cy], radius, gold).thickness(2.).build();
            } else {
                list.add_rect([cx - radius, cy - radius], [cx + radius, cy + radius], gold)
                    .thickness(2.).build();
            }
            let left = end + 2.4 * line;
            list.add_text([left, y], gold, text);
            end = left + ui.calc_text_size(text)[0];
        }
    }
}

#[cfg(test)]
#[path = "rowing_tests.rs"]
mod tests;
