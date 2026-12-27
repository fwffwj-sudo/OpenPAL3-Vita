//! PAL3 SCE 106. The field stays on the scene stack until the player
//! acknowledges the result, just as it does for the appraisal preview.
mod screen;
mod wheel;
#[cfg(test)]
mod tests;

use crate::{
    GameType,
    openpal3::{
        asset_manager::AssetManager,
        combat::CombatRng,
        loaders::pol::try_create_pol_with,
        states::persistent_state::PersistentState,
    },
    scripting::sce::{SceCommand, SceState},
};
use crosscom::ComRc;
use imgui::{MouseButton, Ui};
use radiance::{
    comdef::{IEntityExt, IScene, ISceneExt, ISceneManager},
    input::Key,
    math::Vec3,
    scene::CoreScene,
};
use std::rc::Rc;
use wheel::Wheel;

const NAMES: [&str; 5] = ["景天", "雪见", "龙葵", "紫萱", "长卿"];
const ROOT: &str = "/basedata/basedata/SubGame/Encampment";

#[derive(Clone)]
pub struct SceCommandEncamp {
    site: i32,
    game: Option<Box<Camp>>,
}

impl std::fmt::Debug for SceCommandEncamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceCommandEncamp").field("site", &self.site).finish()
    }
}

impl SceCommandEncamp {
    pub fn new(site: i32) -> Self {
        Self { site, game: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Rules,
    Prompt,
    Spin,
    Result,
    Status,
}

#[derive(Clone)]
struct Camp {
    scene: ComRc<IScene>,
    phase: Phase,
    wheel: Wheel,
    party: u8,
    intro: String,
    rng: CombatRng,
    armed: bool,
    clicked: bool,
    age: f32,
}

fn party_mask(state: &PersistentState) -> u8 {
    state.party().members().fold(0, |mask, role| mask | (1 << role))
}

impl SceCommand for SceCommandEncamp {
    fn blocks_script(&self) -> bool {
        true
    }

    fn initialize(&mut self, scenes: ComRc<ISceneManager>, state: &mut SceState) {
        if state.asset_mgr().game() != GameType::PAL3 || !(0..=3).contains(&self.site) {
            return;
        }
        let party = party_mask(&state.global_state().persistent_state());
        if party == 0 || scenes.scene().is_none() {
            return;
        }
        let scene = campsite(state.asset_mgr(), self.site, party);
        state.global_state_mut().set_adv_input_enabled(false);
        scenes.push_scene(scene.clone());
        self.game = Some(Box::new(Camp::new(scene, party, rand::random(), state.asset_mgr())));
        log::info!("PAL3 encamp enter site={} party={party:#x}", self.site);
    }

    fn update(
        &mut self,
        scenes: ComRc<ISceneManager>,
        ui: &Ui,
        state: &mut SceState,
        dt: f32,
    ) -> bool {
        let Some(game) = self.game.as_mut() else { return true };
        if !scenes.scene().is_some_and(|s| std::ptr::eq(&*s, &*game.scene)) {
            // A load or title return already replaced this preview.
            return true;
        }
        let (accept, cancel) = game.input(ui, state);
        let assets = state.asset_mgr().clone();
        let mut saved = state.global_state_mut().persistent_state_mut();
        if game.tick(&assets, &mut saved, dt, accept, cancel) {
            drop(saved);
            log::info!("PAL3 encamp exit site={} phase={:?}", self.site, game.phase);
            scenes.pop_scene();
            self.game = None;
            return true;
        }
        game.draw(ui, &assets, &saved);
        false
    }
}

impl Camp {
    fn new(scene: ComRc<IScene>, party: u8, seed: u32, assets: &AssetManager) -> Self {
        Self {
            scene,
            phase: Phase::Rules,
            wheel: Wheel::default(),
            party,
            intro: screen::intro(assets),
            rng: CombatRng::new(seed),
            armed: false,
            clicked: false,
            age: 0.,
        }
    }

    fn input(&mut self, ui: &Ui, state: &SceState) -> (bool, bool) {
        let input = state.input();
        let ok = [Key::GamePadEast, Key::F, Key::Space];
        let back = [Key::GamePadSouth, Key::Escape];
        let pressed = |key| input.get_key_state(key).pressed();
        let click = ui.is_mouse_clicked(MouseButton::Left);
        let release = ui.is_mouse_released(MouseButton::Left);
        if !self.armed {
            self.armed = !click && !release && !ui.is_mouse_down(MouseButton::Left)
                && ok.into_iter().chain(back).all(|key| input.get_key_state(key).is_up() && !pressed(key));
            return (false, false);
        }
        let (inside, leave) = self.hit(ui);
        let mouse = if self.phase == Phase::Result {
            if click {
                self.clicked = inside;
            }
            release && std::mem::take(&mut self.clicked) && inside
        } else {
            click && inside
        };
        (ok.into_iter().any(pressed) || mouse, back.into_iter().any(pressed) || (leave && click))
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.age = 0.;
        self.armed = false;
        self.clicked = false;
    }

    fn tick(
        &mut self,
        assets: &AssetManager,
        saved: &mut PersistentState,
        dt: f32,
        accept: bool,
        cancel: bool,
    ) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0., 0.1) } else { 0. };
        self.age += dt;
        match self.phase {
            Phase::Rules | Phase::Prompt if cancel => return true,
            Phase::Rules if accept => self.enter(Phase::Prompt),
            Phase::Prompt if accept => {
                self.wheel.shuffle(self.party, &mut self.rng);
                self.enter(Phase::Spin);
            }
            Phase::Spin => {
                self.wheel.braking |= accept;
                let stopped = self.wheel.advance(dt);
                self.wheel.shuffle(self.party, &mut self.rng);
                if stopped {
                    // 0x52c6ea refreshes the heads once more before payout.
                    self.wheel.shuffle(self.party, &mut self.rng);
                    self.wheel.settle(saved, &assets.stats_data());
                    log::info!(
                        "PAL3 encamp stop angle={} reward={} match={:?}",
                        self.wheel.angle, self.wheel.percent(), self.wheel.matched()
                    );
                    self.enter(Phase::Result);
                }
            }
            Phase::Result if accept => self.enter(Phase::Status),
            Phase::Status if (accept || cancel) && self.status_ready(assets, saved) => return true,
            _ => {}
        }
        false
    }
}

// The encampment POLs address the TGA and baked BMP rows from the
// bottom. Correct the vertex coordinates once, leaving cached images
// (and the independent actor and fire UVs) untouched.
fn camp_surface(g: &mut radiance::components::mesh::Geometry) {
    use radiance::{
        math::Vec2,
        rendering::{BlendMode, CullMode, VertexComponents},
    };
    let invert = |uv: &mut Vec2| uv.y = 1. - uv.y;
    for i in 0..g.vertices.count() {
        g.vertices.set_component(i, VertexComponents::TEXCOORD, invert);
        if g.vertices.tex_coord2(i).is_some() {
            g.vertices.set_component(i, VertexComponents::TEXCOORD2, invert);
        }
    }

    if g.material.blend() == BlendMode::AlphaTest {
        // The moon has a graded halo. The canopy uses cutouts viewed
        // from above and below, with depth writes between branches.
        let moon = g.material.textures().last().is_some_and(|texture| {
            std::path::Path::new(texture.name()).file_stem()
                .is_some_and(|name| name.eq_ignore_ascii_case("moon"))
        });
        g.material = if moon {
            g.material.clone().with_blend(BlendMode::AlphaBlend)
        } else {
            g.material.clone().with_cull(CullMode::None)
        };
    }
}

fn campsite(assets: &Rc<AssetManager>, site: i32, party: u8) -> ComRc<IScene> {
    let scene = CoreScene::create();
    scene.set_lighting(assets.load_lgt_from_folder(
        format!("{ROOT}/Encamp_scene").into(), "Encamp_scene", false,
    ));
    let flag = format!("WZ{:02}", 7 + site);
    for (path, name) in [
        ("Encamp_scene/Encamp_scene.pol".to_owned(), "CAMP".to_owned()),
        (format!("EncampFlag/{flag}/{flag}.pol"), flag),
    ] {
        match try_create_pol_with(
            &assets.component_factory(), assets.vfs(), format!("{ROOT}/{path}"), name, true,
            camp_surface,
        ) {
            Ok(entity) => scene.add_entity(entity),
            Err(err) => log::warn!("PAL3 encamp backdrop {path}: {err:#}"),
        }
    }
    // 0x52b3b0 uses fixed costumes and positions and hides absent members.
    for (id, (model, x, z, yaw)) in [
        ("101", 106., -204., 256f32),
        ("104", 4., -167., 170.),
        ("105", -89., -196., 116.),
        ("107", -86., -276., 80.),
        ("102", 89., -270., 288.),
    ].into_iter().enumerate() {
        if party & (1 << id) != 0
            && let Some(actor) = assets.load_role(model, "c09", format!("CAMP_{id}"), true)
        {
            // PC yaw uses +Z, while the seated MV3s face local -Z.
            actor.transform().borrow_mut()
                .rotate_axis_angle_local(&Vec3::UP, (yaw - 180.).to_radians())
                .set_position(&Vec3::new(x, 0., z));
            scene.add_entity(actor);
        }
    }
    if let Some(fire) = crate::openpal3::scene::build_campfire(&assets.component_factory(), assets.vfs()) {
        fire.transform().borrow_mut().set_position(&Vec3::new(-2.6, 7.8, -237.));
        scene.add_entity(fire);
    }
    // 0x47c6e0 replaces the provisional target. 0x47c7e0 then rotates
    // around (0,20,0), radius 700, yaw 603 and pitch -12 degrees.
    scene.camera_mut().set_fov43(45f32.to_radians());
    scene.camera_mut().transform_mut()
        .set_position(&Vec3::new(610.07513, 165.5382, -310.84888))
        .look_at(&Vec3::new(0., 20., 0.));
    scene
}
