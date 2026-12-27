//! SCE 127 owns the controls until the last stretch of water. The SCE
//! callback, not this controller, loads the destination and advances story.
use super::SceCommandLoadScene;
use crate::{
    GameType,
    openpal3::{
        directors::SceneManagerExtensions,
        loaders::pol::try_create_entity_from_pol_model,
        scene::{RoleController, ScnScene},
    },
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::Ui;
use radiance::{
    comdef::{IEntity, IEntityExt, ISceneExt, ISceneManager},
    input::{Axis, Key},
    math::{Mat44, Vec3},
};
use std::fmt;

const BOAT: &str = "/basedata/basedata/SubGame/Row/Q17/Q17/Q17.POL";

#[derive(Clone)]
pub struct SceCommandEntryRow {
    loader: SceCommandLoadScene,
    proc_id: i32,
    map: &'static str,
    section: usize,
    leg: Option<Box<Leg>>,
    score: Score,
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
            score: Score::default(),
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
            let Some(course) = Course::load(scene, river, self.section) else {
                log::error!(
                    "PAL3 rowing no connected water on {}/{}",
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
            root.camera_mut().set_fov43(50f32.to_radians());
            log::info!(
                "PAL3 rowing begin {}/{} model={}",
                self.map,
                self.section,
                hull.is_some()
            );
            self.leg = Some(Box::new(Leg::new(course, hull)));
            state.set_curtain(0.);
            return false;
        }

        let leg = self.leg.as_mut().unwrap();
        let input = Controls::read(state);
        let component = manager.scn_scene().unwrap();
        let scene = component.inner::<ScnScene>();
        let done = leg.advance(input, dt, &mut self.score);
        let position = leg.place(&manager, scene);
        self.score.chests += scene.collect_floating_chests(position);
        if !done {
            leg.draw(ui, river, self.section, count, &self.score);
            return false;
        }

        log::info!(
            "PAL3 rowing finish {}/{} chests={} bumps={}",
            self.map,
            self.section,
            self.score.chests,
            self.score.bumps
        );
        self.leg = None;
        state.set_curtain(1.);
        if self.section < count {
            self.section += 1;
            self.loader = SceCommandLoadScene::new(self.map.into(), self.section.to_string());
            return false;
        }
        state.call_proc(self.proc_id as u32);
        true
    }
}

#[derive(Clone, Copy, Default)]
struct Controls {
    helm: f32,
    confirm: bool,
    held: bool,
}

impl Controls {
    fn read(state: &SceState) -> Self {
        let input = state.input();
        let down = |key| input.get_key_state(key).is_down();
        let right = down(Key::GamePadDPadRight) || down(Key::Right);
        let left = down(Key::GamePadDPadLeft) || down(Key::Left);
        let stick = input.get_axis_state(Axis::LeftStickX).value();
        let helm = if right || left {
            (right as i32 - left as i32) as f32
        } else if stick.abs() > 0.18 {
            stick.clamp(-1., 1.)
        } else {
            0.
        };
        let keys = [Key::GamePadEast, Key::F, Key::Space];
        Self {
            helm,
            confirm: keys.iter().any(|&key| input.get_key_state(key).pressed()),
            held: keys.into_iter().any(down),
        }
    }
}

// One byte per cell at most. Work backwards from the finish so even a
// player holding the stick into a bank can be deflected through a bend
// without warping across an island or getting stranded in a blind inlet.
#[derive(Clone)]
struct Course {
    width: usize,
    water: Vec<bool>,
    start: i32,
    direction: i32,
    origin: usize,
}

impl Course {
    fn load(scene: &ScnScene, river: bool, section: usize) -> Option<Self> {
        let (width, height) = scene.nav().get_map_size(0);
        // The second river block runs towards -Z (M04/101). M05/101
        // and 102 put the boat in the eastern channel facing +Z.
        let (x, start, end) = match (river, section) {
            (true, 2) => (38, 555, 45),
            (true, _) => (width / 2, 50, height.checked_sub(45)?),
            (false, _) => (
                194,
                if section == 3 { 54 } else { 50 },
                height.checked_sub(45)?,
            ),
        };
        if start >= height || end >= height || start == end {
            return None;
        }
        Self::build(width, x, start as i32, end as i32, |x, z| {
            scene
                .nav()
                .get(0, x, z)
                .is_some_and(|p| p.distance_to_border >= 3)
        })
    }

    fn build(
        width: usize,
        seed: usize,
        start: i32,
        end: i32,
        open: impl Fn(i32, i32) -> bool,
    ) -> Option<Self> {
        let direction = (end - start).signum();
        let last = start.abs_diff(end) as usize;
        let mut water = vec![false; width.checked_mul(last + 1)?];
        for row in (0..=last).rev() {
            let z = start + row as i32 * direction;
            for x in 0..width {
                let k = row * width + x;
                water[k] = open(x as i32, z)
                    && (row == last
                        || water[k + width]
                        || (x > 0 && water[k + width - 1])
                        || (x + 1 < width && water[k + width + 1]));
            }
        }
        let origin = (0..width)
            .filter(|&x| water[x])
            .min_by_key(|&x| seed.abs_diff(x))?;
        Some(Self {
            width,
            water,
            start,
            direction,
            origin,
        })
    }

    fn last(&self) -> usize {
        self.water.len() / self.width - 1
    }

    fn next(&self, row: usize, x: usize, desired: f32) -> usize {
        let candidates = x.saturating_sub(1)..=(x + 1).min(self.width - 1);
        candidates
            .filter(|&col| self.water[row * self.width + col])
            .min_by(|a, b| {
                (*a as f32 - desired)
                    .abs()
                    .total_cmp(&(*b as f32 - desired).abs())
            })
            .expect("the previous cell has a connected successor")
    }
}

#[derive(Default, Clone)]
struct Score {
    chests: usize,
    bumps: usize,
}

#[derive(Clone)]
struct Leg {
    course: Course,
    hull: Option<ComRc<IEntity>>,
    armed: bool,
    moving: bool,
    row: usize,
    column: usize,
    drift: f32,
    helm: f32,
    progress: f32,
    slow: f32,
}

impl Leg {
    fn new(course: Course, hull: Option<ComRc<IEntity>>) -> Self {
        Self {
            column: course.origin,
            course,
            hull,
            armed: false,
            moving: false,
            row: 0,
            drift: 0.,
            helm: 0.,
            progress: 0.,
            slow: 0.,
        }
    }

    fn advance(&mut self, input: Controls, dt: f32, score: &mut Score) -> bool {
        if !self.moving || self.row == self.course.last() {
            if self.armed && input.confirm {
                if self.moving {
                    return true;
                }
                self.moving = true;
                self.armed = false;
            } else if !input.held && !input.confirm {
                self.armed = true;
            }
            return false;
        }
        let dt = dt.clamp(0., 0.1);
        self.helm += (input.helm - self.helm) * (dt * 8.).min(1.);
        self.slow = (self.slow - dt).max(0.);
        self.progress += dt * if self.slow > 0. { 9. } else { 17. };
        while self.progress >= 1. && self.row < self.course.last() {
            self.progress -= 1.;
            self.row += 1;
            let desired =
                self.column as f32 + self.drift - self.helm * self.course.direction as f32;
            self.column = self.course.next(self.row, self.column, desired);
            self.drift = desired - self.column as f32;
            if self.drift.abs() > 0.51 {
                self.drift = 0.;
                if self.slow <= 0. {
                    self.slow = 0.85;
                    score.bumps += 1;
                }
            }
        }
        false
    }

    fn place(&self, manager: &ComRc<ISceneManager>, scene: &ScnScene) -> Vec3 {
        let dir = self.course.direction as f32;
        let z = self.course.start as f32 + self.row as f32 * dir;
        let mut p = scene.nav_coord_to_scene_coord(0, self.column as f32, z);
        if self.row < self.course.last() {
            let desired = self.column as f32 + self.drift - self.helm * dir;
            let next = self.course.next(self.row + 1, self.column, desired);
            let q = scene.nav_coord_to_scene_coord(0, next as f32, z + dir);
            p = Vec3::add(&p, &Vec3::scalar_mul(self.progress, &Vec3::sub(&q, &p)));
        }
        if let Some(hull) = &self.hull {
            // Q17.POL is authored with its keel 56 units below the origin.
            let yaw = if dir > 0. { 0. } else { std::f32::consts::PI };
            hull.transform()
                .borrow_mut()
                .set_matrix(Mat44::new_identity())
                .rotate_axis_angle_local(&Vec3::UP, yaw - self.helm * 0.48)
                .set_position(&Vec3::new(p.x, p.y + 51., p.z));
        }
        let root = manager.scene().unwrap();
        root.camera_mut()
            .transform_mut()
            .set_position(&Vec3::new(p.x, p.y + 450., p.z - dir * 365.))
            .look_at(&Vec3::new(p.x, p.y, p.z + dir * 165.));
        p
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
        let label = format!(
            "{name}  {section}/{count}      宝箱 {}    碰撞 {}",
            score.chests, score.bumps
        );
        let wide = ui.calc_text_size(&label)[0].max(w * 0.32);
        list.add_rect([14., 12.], [38. + wide, 36. + line], ink)
            .filled(true)
            .build();
        list.add_text([26., 19.], ivory, label);
        let y = 25. + line;
        list.add_rect([26., y], [26. + wide, y + 4.], [0.25, 0.35, 0.39, 1.])
            .filled(true)
            .build();
        list.add_rect(
            [26., y],
            [
                26. + wide * self.row as f32 / self.course.last() as f32,
                y + 4.,
            ],
            jade,
        )
        .filled(true)
        .build();
        if self.hull.is_none() {
            let (x, y) = (0.5 * w, 0.73 * h);
            list.add_triangle([x, y - 14.], [x - 10., y + 11.], [x + 10., y + 11.], gold)
                .filled(true)
                .build();
        }
        let message = if !self.moving {
            "左右操舵，避开礁石，靠近宝箱拾取     按○启航"
        } else if self.row == self.course.last() {
            if section < count {
                "本段完成     按○继续航行"
            } else {
                "抵达码头     按○靠岸"
            }
        } else if self.slow > 0. {
            "碰撞减速"
        } else {
            return;
        };
        let width = ui.calc_text_size(message)[0];
        let (x, y) = ((w - width) * 0.5, h - 44. - line);
        list.add_rect([x - 16., y - 9.], [x + width + 16., y + line + 9.], ink)
            .filled(true)
            .build();
        list.add_text([x, y], gold, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bends_stay_connected_and_confirm_cannot_skip_a_leg() {
        for (start, end) in [(0, 60), (60, 0)] {
            for helm in [-1., 0., 1.] {
                let channel =
                    |x: i32, z: i32| (x - (30 - z).abs()).abs() <= 3 || (x == 26 && z < 12);
                let course = Course::build(40, 26, start, end, channel).unwrap();
                let mut leg = Leg::new(course, None);
                let mut score = Score::default();
                let held = Controls {
                    helm,
                    confirm: true,
                    held: true,
                };
                let free = Controls {
                    helm,
                    ..Default::default()
                };
                for _ in 0..50 {
                    assert!(!leg.advance(held, 0.1, &mut score));
                }
                assert!(!leg.moving);
                assert!(!leg.advance(free, 0.1, &mut score));
                assert!(!leg.advance(held, 0.1, &mut score));
                for _ in 0..500 {
                    assert!(!leg.advance(held, 1. / 30., &mut score));
                    assert!(channel(
                        leg.column as i32,
                        start + leg.row as i32 * leg.course.direction
                    ));
                }
                assert_eq!(leg.row, 60);
                assert!(score.bumps > 0);
                assert!(!leg.advance(free, 0.1, &mut score));
                assert!(leg.advance(held, 0.1, &mut score));
            }
        }
        assert!(Course::build(6, 2, 0, 9, |_, z| z != 5).is_none());
    }
}
