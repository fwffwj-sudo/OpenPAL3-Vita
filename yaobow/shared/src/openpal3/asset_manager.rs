use common::store_ext::StoreExt2;
use crosscom::ComRc;
use encoding::{DecoderTrap, types::Encoding};
use fileformats::pal3::effect::EffectCatalog;
use fileformats::pal3::effect_link::EffectLinks;
use fileformats::pal3::scene_names::SceneNames;
use ini::Ini;
use mini_fs::MiniFs;
use mini_fs::prelude::*;
use radiance::comdef::{IAnimatedMeshComponent, IEntity, IScene};
use radiance::components::mesh::AnimatedMeshComponent;
use radiance::math::Vec3;
use radiance::rendering::ComponentFactory;
use radiance::scene::{CoreScene, ISceneExt, SceneLight, SceneLighting};
use radiance::utils::SeekRead;
use std::io::BufReader;
use std::path::PathBuf;
use std::{cell::OnceCell, io, rc::Rc};

use crate::GameType;

use super::combat::{ending_gains::GainLabels, ending_rewards::RewardLabels};
use super::comdef::IScnSceneComponent;
use super::loaders::nav_loader::NavFile;
use super::loaders::nav_loader::try_nav_load_from_file;
use super::loaders::pol::create_entity_from_pol_model;
#[cfg(target_os = "vita")]
use super::loaders::pol::PreparedGround;
use super::loaders::sce_loader::SceFile;
use super::loaders::sce_loader::sce_load_from_file;
use super::loaders::scn_loader::try_scn_load_from_file;
use super::loaders::stats::StatsData;
use super::scene::ScnScene;
use radiance::components::mesh::animated_mesh::MorphClip;
use super::scene::create_entity_from_cvd_model;
use super::scene::create_mv3_entity;

pub(super) fn pal3_actor_frame_delta(elapsed: f32) -> f32 {
    // The PC graphics clock substitutes one 100 ms step for a frame of 500 ms or longer.
    if elapsed >= 0.5 { 0.1 } else { elapsed }
}

pub struct AssetManager {
    pub(crate) art: std::cell::RefCell<Option<Rc<super::ui_art::Art>>>,
    factory: Rc<dyn ComponentFactory>,
    game: GameType,
    scene_path: PathBuf,
    music_path: PathBuf,
    movie_path: PathBuf,
    movie_end_path: PathBuf,
    movie_effect_path: PathBuf,
    snd_path: PathBuf,
    basedata_path: PathBuf,
    vfs: Rc<MiniFs>,
    stats_data: OnceCell<Rc<StatsData>>,
    scene_names: OnceCell<Rc<SceneNames>>,
    combat_effect_links: OnceCell<Rc<EffectLinks>>,
    combat_effect_catalog: OnceCell<Rc<EffectCatalog>>,
    combat_cameras: OnceCell<[Option<fileformats::pal3::camera::CameraTrack>; 3]>,
    actor_clips: std::cell::RefCell<std::collections::HashMap<PathBuf, std::rc::Weak<MorphClip>>>,
    combat_labels: OnceCell<(GainLabels, RewardLabels)>,
    pub(super) battle_ground: std::cell::RefCell<super::loaders::pol::BattleGround>,
    #[cfg(target_os = "vita")]
    ground_cache: std::cell::RefCell<Option<CachedGround>>,
}

#[cfg(target_os = "vita")]
struct CachedGround {
    cpk: String,
    base: String,
    is_night: bool,
    ground: PreparedGround,
}

// A room can temporarily replace the street without discarding the one
// prepared parent map. Only known small interiors may cross a CPK boundary.
#[cfg(any(test, target_os = "vita"))]
fn retain_parent_ground(parent_cpk: &str, parent: &str, cpk: &str, base: &str) -> bool {
    let base = base.to_ascii_lowercase();
    if parent_cpk == "q03" && parent == "q03" {
        // Zhenjiang has unprefixed interiors, and the departure cabin is
        // in the ship archive. The town is reloaded for the exterior shot.
        if cpk.eq_ignore_ascii_case("q17") && base == "n03" {
            return true;
        }
        if cpk.eq_ignore_ascii_case("q03") && matches!(base.as_str(), "n03" | "n12") {
            return true;
        }
    }
    parent_cpk.eq_ignore_ascii_case(cpk)
        && base.strip_prefix(parent).is_some_and(|room| {
            room.starts_with('n') && room.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        })
}

#[test]
fn ground_cache_keeps_only_the_parent_during_short_room_visits() {
    for (cpk, room) in [("Q03", "n12"), ("Q03", "N03"), ("q17", "N03")] {
        assert!(retain_parent_ground("q03", "q03", cpk, room));
    }
    for (cpk, room) in [("M05", "1"), ("Q17", "q17"), ("Q03", "Q03"), ("Q17", "N04")] {
        assert!(!retain_parent_ground("q03", "q03", cpk, room));
    }
    assert!(retain_parent_ground("q01", "b", "Q01", "bn06"));
    assert!(!retain_parent_ground("q01", "b", "Q17", "N03"));
}

impl AssetManager {
    pub fn new(factory: Rc<dyn ComponentFactory>, vfs: Rc<MiniFs>) -> Self {
        Self::new_for_game(factory, vfs, GameType::PAL3)
    }

    /// PAL3 and PAL3A share this loader; the variant selects per-game
    /// scene layout (PAL3A keeps every `.scn`/`.nav` in `scn.cpk` under
    /// `/scene/scn/Scn/<cpk>/`, PAL3 next to each scene cpk).
    pub fn new_for_game(
        factory: Rc<dyn ComponentFactory>,
        vfs: Rc<MiniFs>,
        game: GameType,
    ) -> Self {
        Self {
            art: Default::default(),
            factory,
            game,
            basedata_path: PathBuf::from("/basedata/basedata"),
            scene_path: PathBuf::from("/scene"),
            music_path: PathBuf::from("/music/music/music"),
            movie_path: PathBuf::from("/movie/movie/movie"),
            movie_end_path: PathBuf::from("/movie/movie_end/movie"),
            movie_effect_path: PathBuf::from("/movie/movie/2deffect"),
            snd_path: PathBuf::from("/snd"),
            vfs,
            stats_data: OnceCell::new(),
            scene_names: OnceCell::new(),
            combat_effect_links: OnceCell::new(),
            combat_effect_catalog: OnceCell::new(),
            combat_cameras: OnceCell::new(),
            combat_labels: OnceCell::new(),
            battle_ground: Default::default(),
            actor_clips: Default::default(),
            #[cfg(target_os = "vita")]
            ground_cache: std::cell::RefCell::new(None),
        }
    }

    pub fn vfs(&self) -> &MiniFs {
        &self.vfs
    }

    pub fn game(&self) -> GameType {
        self.game
    }

    pub fn scene_names(&self) -> Rc<SceneNames> {
        self.scene_names
            .get_or_init(|| {
                let names = if self.game == GameType::PAL3 {
                    match self
                        .vfs
                        .read_to_end_from_gbk(self.basedata_path.join("datascript/SceneName.txt"))
                    {
                        Ok(text) => SceneNames::parse(&text),
                        Err(error) => {
                            log::warn!("Cannot read PAL3 scene names: {error}");
                            SceneNames::default()
                        }
                    }
                } else {
                    SceneNames::default()
                };
                Rc::new(names)
            })
            .clone()
    }

    pub(crate) fn shop_config(&self, script_path: &str) -> anyhow::Result<String> {
        let normalized = script_path.replace('\\', "/");
        let mut parts = normalized.split('/');
        anyhow::ensure!(
            parts.next().is_some_and(|part| part.eq_ignore_ascii_case("DealScript"))
                && parts.clone().all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains(':')),
            "Invalid PAL3 shop path {script_path}"
        );
        self.vfs.read_to_end_from_gbk(self.basedata_path.join(normalized))
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    pub fn stats_data(&self) -> Rc<StatsData> {
        assert!(self.game == GameType::PAL3);
        self.stats_data
            .get_or_init(|| {
                let database = self
                    .vfs
                    .read_to_end(self.basedata_path.join("cbdata/PAL3_Softstar.gdb"))
                    .expect("Cannot read PAL3 stat database");
                let combat = self
                    .vfs
                    .read_to_end_from_gbk(self.basedata_path.join("datascript/combat.ini"))
                    .expect("Cannot read PAL3 EXP table");
                Rc::new(StatsData::load(&database, &combat).expect("Invalid PAL3 stat data"))
            })
            .clone()
    }

    pub fn vfs_rc(&self) -> Rc<MiniFs> {
        self.vfs.clone()
    }

    /// Retain the three tiny tracks, not the whole 430 KB table. A missing
    /// defeat track must not prevent entry or the normal victory sequence.
    pub(super) fn battle_cameras(&self) -> io::Result<&[Option<fileformats::pal3::camera::CameraTrack>; 3]> {
        if let Some(tracks) = self.combat_cameras.get() {
            return Ok(tracks);
        }
        let bytes = self.vfs.read_to_end(self.basedata_path.join("cbdata/flexcam.dat"))?;
        let catalog = fileformats::pal3::camera::CameraCatalog::read(&bytes)?;
        Ok(self.combat_cameras.get_or_init(|| [0, 3, 10].map(|id| {
            let group = catalog.group(id).ok()?;
            match group.as_slice() {
                [track] => Some(*track),
                _ => None,
            }
        })))
    }

    pub(super) fn battle_labels(&self) -> anyhow::Result<&(GainLabels, RewardLabels)> {
        if let Some(labels) = self.combat_labels.get() {
            return Ok(labels);
        }
        anyhow::ensure!(self.game == GameType::PAL3, "Unsupported ending labels");
        let lang = self.vfs.read_to_end_from_gbk(self.basedata_path.join("datascript/lang.txt"))
            .map_err(|e| anyhow::anyhow!("Cannot read battle labels: {e}"))?;
        let labels = (
            GainLabels::parse(&lang)?,
            RewardLabels::parse(&lang)?,
        );
        Ok(self.combat_labels.get_or_init(|| labels))
    }

    pub fn combat_effect_links(&self) -> Rc<EffectLinks> {
        assert!(self.game == GameType::PAL3);
        self.combat_effect_links
            .get_or_init(|| {
                let bytes = self
                    .vfs
                    .read_to_end(self.basedata_path.join("cbdata/efflinker.dat"))
                    .expect("Cannot read PAL3 combat effect links");
                Rc::new(EffectLinks::read(&bytes).expect("Invalid PAL3 combat effect links"))
            })
            .clone()
    }

    pub fn combat_effect_catalog(&self) -> Rc<EffectCatalog> {
        self.try_combat_effect_catalog().expect("Invalid PAL3 combat effect catalog")
    }

    pub(crate) fn try_combat_effect_catalog(&self) -> io::Result<Rc<EffectCatalog>> {
        assert!(self.game == GameType::PAL3);
        if let Some(data) = self.combat_effect_catalog.get() {
            return Ok(data.clone());
        }
        let start = std::time::Instant::now();
        let file = self.vfs.open(self.basedata_path.join("cbdata/flexeff.data"))?;
        let open = start.elapsed();
        let data = Rc::new(EffectCatalog::read_from(file)?);
        log::info!(
            "PAL3 flexeff ready: open={}ms decode={}ms",
            open.as_millis(),
            start.elapsed().saturating_sub(open).as_millis()
        );
        Ok(self.combat_effect_catalog.get_or_init(|| data).clone())
    }

    pub fn component_factory(&self) -> Rc<dyn ComponentFactory> {
        self.factory.clone()
    }

    pub fn scene_exists(&self, cpk_name: &str, scn_name: &str) -> bool {
        let block = self.resolve_scene_block(cpk_name, scn_name);
        self.vfs.open(self.scn_path(cpk_name, block)).is_ok()
    }

    pub(crate) fn resolve_scene_block<'a>(&self, cpk: &str, block: &'a str) -> &'a str {
        // Q01 procedure 312 requests da. Retail Q01.cpk ships the same
        // southeast layout as d and has no separate da block.
        if self.game == GameType::PAL3 && cpk.eq_ignore_ascii_case("Q01")
            && block.eq_ignore_ascii_case("da")
            && self.vfs.open(self.scn_path(cpk, block)).is_err()
        {
            "d"
        } else {
            block
        }
    }

    pub fn load_scn(self: &Rc<Self>, cpk_name: &str, scn_name: &str) -> ComRc<IScene> {
        self.try_load_scn(cpk_name, scn_name, false).expect("load scene")
    }

    #[cfg(test)]
    pub(crate) fn load_scn_deferred(
        self: &Rc<Self>,
        cpk_name: &str,
        scn_name: &str,
    ) -> ComRc<IScene> {
        self.try_load_scn(cpk_name, scn_name, true).expect("load deferred scene")
    }

    pub(crate) fn try_load_scn(
        self: &Rc<Self>,
        cpk_name: &str,
        scn_name: &str,
        deferred: bool,
    ) -> anyhow::Result<ComRc<IScene>> {
        use anyhow::Context;
        let scn_name = self.resolve_scene_block(cpk_name, scn_name);
        self.battle_ground.take();
        let scene_path = self.scn_path(cpk_name, scn_name);
        let scn_file = try_scn_load_from_file(&self.vfs, &scene_path, self.game)
            .with_context(|| format!("opening {}", scene_path.display()))?;
        let nav_file = self.try_load_nav(&scn_file.cpk_name, &scn_file.scn_base_name)?;

        let scene = CoreScene::create();
        scene.set_lighting(self.load_lgt(cpk_name, &scn_file.scn_base_name, scn_file.is_night));
        let component = ScnScene::new(scene.clone(), self, cpk_name, scn_name, scn_file, nav_file);
        if deferred {
            component.defer_loading();
        }
        scene.add_component(IScnSceneComponent::uuid(), ComRc::from_object(component));
        Ok(scene)
    }

    /// Load the scene's dynamic light table into a [`SceneLighting`] consumed
    /// by the dynamically-lit actor shader. Night scenes ship a separate, warmer
    /// (candlelit) light set under the `1/` subfolder — the same day/night split
    /// the `.pol`/`.cvd` loaders use — so for night scenes that variant is
    /// preferred, falling back to the base `.lgt`. Missing or unreadable files
    /// fall back to an ambient-only environment so actors stay visible.
    fn load_lgt(&self, cpk_name: &str, scn_base_name: &str, is_night: bool) -> SceneLighting {
        let base_folder = self.scene_path.join(cpk_name).join(scn_base_name);
        self.load_lgt_from_folder(base_folder, scn_base_name, is_night)
    }

    pub(crate) fn load_lgt_from_folder(
        &self,
        base_folder: PathBuf,
        scn_base_name: &str,
        is_night: bool,
    ) -> SceneLighting {
        // A modest ambient floor so surfaces facing away from every light are
        // not pure black; dimmer at night. Kept neutral (not blue-tinted) so
        // actors aren't pushed cool against warm interiors.
        let ambient = if is_night {
            [0.10, 0.10, 0.10]
        } else {
            [0.10, 0.10, 0.10]
        };

        let mut candidate_paths = vec![];
        if is_night {
            // Night variant lives alongside the night `.pol`/`.cvd` in `1/`.
            candidate_paths.push(
                base_folder
                    .join("1")
                    .join(scn_base_name)
                    .with_extension("lgt"),
            );
        }
        candidate_paths.push(base_folder.join(scn_base_name).with_extension("lgt"));

        let (path, lights) = candidate_paths
            .iter()
            .find_map(|path| {
                let mut reader = self.vfs.open(path).ok()?;
                let mut buf = Vec::new();
                if io::Read::read_to_end(&mut reader, &mut buf).is_err() {
                    return None;
                }
                match fileformats::pal3::lgt::read_lgt(&mut io::Cursor::new(buf)) {
                    Ok(lgt) => Some((
                        path.clone(),
                        lgt.lights
                            .iter()
                            .map(|l| {
                                let p = l.position();
                                let mut light = SceneLight::with_range(
                                    Vec3::new(p[0], p[1], p[2]),
                                    l.color,
                                    l.range,
                                );
                                let p = l.shader_position();
                                light.shading = Some(radiance::scene::SceneLightShading {
                                    position: Vec3::new(p[0], p[1], p[2]),
                                    diffuse: l.diffuse_color(),
                                    ambient: l.ambient_color(),
                                    attenuation: l.attenuation(),
                                });
                                light
                            })
                            .collect::<Vec<_>>(),
                    )),
                    Err(e) => {
                        log::warn!("Failed to parse {}: {}", path.display(), e);
                        None
                    }
                }
            })
            .unwrap_or_else(|| (base_folder.clone(), vec![]));

        let lighting = SceneLighting::new(ambient, lights);
        log::info!(
            "PAL3 .lgt loaded from {}: {} lights, ambient {:?}",
            path.display(),
            lighting.lights.len(),
            lighting.ambient
        );
        lighting
    }
    pub fn load_sce(&self, cpk_name: &str) -> SceFile {
        // PAL3 keeps each scene's `.sce` in its scene cpk
        // (`/scene/<cpk>/<cpk>.sce`); PAL3A collects them in `sce.cpk`
        // as `/scene/sce/Sce/<cpk>.sce`.
        let sce_path = match self.game {
            GameType::PAL3A => self
                .scene_path
                .join("sce")
                .join("Sce")
                .join(cpk_name)
                .with_extension("sce"),
            _ => self
                .scene_path
                .join(cpk_name)
                .join(cpk_name)
                .with_extension("sce"),
        };
        sce_load_from_file(&self.vfs, sce_path)
    }

    pub fn load_init_sce(&self) -> SceFile {
        let init_sce = self.basedata_path.join("init.sce");
        sce_load_from_file(&self.vfs, init_sce)
    }

    /// PAL3 stores each scene's `.scn` next to its cpk
    /// (`/scene/<cpk>/<scn>.scn`); PAL3A collects every `.scn` in
    /// `scn.cpk` as `/scene/scn/Scn/<cpk>/<cpk>_<scn>.scn`.
    fn scn_path(&self, cpk_name: &str, scn_name: &str) -> PathBuf {
        match self.game {
            GameType::PAL3A => self
                .scene_path
                .join("scn")
                .join("Scn")
                .join(cpk_name)
                .join(format!("{}_{}", cpk_name, scn_name))
                .with_extension("scn"),
            _ => self
                .scene_path
                .join(cpk_name)
                .join(scn_name)
                .with_extension("scn"),
        }
    }

    pub fn load_nav(&self, cpk_name: &str, scn_name: &str) -> NavFile {
        self.try_load_nav(cpk_name, scn_name).expect("load NAV")
    }

    fn try_load_nav(&self, cpk_name: &str, scn_name: &str) -> anyhow::Result<NavFile> {
        use anyhow::Context;
        let nav_path = match self.game {
            GameType::PAL3A => self
                .scene_path
                .join("scn")
                .join("Scn")
                .join(cpk_name)
                .join(scn_name)
                .join(scn_name)
                .with_extension("nav"),
            _ => self
                .scene_path
                .join(cpk_name)
                .join(scn_name)
                .join(scn_name)
                .with_extension("nav"),
        };
        try_nav_load_from_file(&self.vfs, &nav_path)
            .with_context(|| format!("opening {}", nav_path.display()))
    }

    pub fn load_role(
        self: &Rc<Self>,
        role_name: &str,
        default_action: &str,
        name: String,
        visible: bool,
    ) -> Option<ComRc<IEntity>> {
        create_mv3_entity(self.clone(), role_name, default_action, name.clone(), visible)
            .inspect_err(|error| log::warn!("Cannot load {name} model {role_name}: {error:?}"))
            .ok()
    }

    /// Build the fixed circle blob shadow child entity (`shadow.tga`) attached
    /// under each role. Returns `None` if the texture is unavailable.
    pub fn build_role_shadow(&self) -> Option<ComRc<IEntity>> {
        super::scene::build_role_shadow(&self.factory, &self.vfs, &self.basedata_path)
    }

    pub fn load_role_anim_config(&self, role_name: &str) -> Ini {
        let path = self
            .basedata_path
            .join("ROLE")
            .join(role_name)
            .join(role_name)
            .with_extension("ini");

        let mv3_ini = encoding::all::GBK
            .decode(&self.vfs.read_to_end(&path).unwrap(), DecoderTrap::Ignore)
            .unwrap();
        Ini::load_from_str(&mv3_ini).unwrap()
    }

    pub fn load_role_anim_first<'a>(
        &self,
        entity: ComRc<IEntity>,
        role_name: &str,
        action_names: &[&'a str],
    ) -> Option<(&'a str, ComRc<IAnimatedMeshComponent>)> {
        for action_name in action_names {
            if action_name.trim().is_empty() {
                continue;
            }
            let anim = self.load_role_anim(entity.clone(), role_name, action_name);
            if anim.is_some() {
                return Some((action_name, anim.unwrap()));
            }
        }

        None
    }

    fn actor_clip(&self, path: &std::path::Path) -> anyhow::Result<Rc<MorphClip>> {
        if let Some(clip) = self.actor_clips.borrow().get(path).and_then(std::rc::Weak::upgrade) {
            return Ok(clip);
        }
        let clip = super::scene::load_mv3_clip(&self.factory, &self.vfs, path)?;
        let mut clips = self.actor_clips.borrow_mut();
        clips.retain(|_, clip| clip.strong_count() > 0);
        clips.insert(path.to_owned(), Rc::downgrade(&clip));
        Ok(clip)
    }

    pub fn load_role_anim(
        &self,
        entity: ComRc<IEntity>,
        role_name: &str,
        action_name: &str,
    ) -> Option<ComRc<IAnimatedMeshComponent>> {
        self.role_animation(entity, role_name, action_name, true)
    }

    pub(super) fn role_animation(
        &self,
        entity: ComRc<IEntity>,
        role_name: &str,
        action_name: &str,
        bind_now: bool,
    ) -> Option<ComRc<IAnimatedMeshComponent>> {
        let path = self.mv3_path(role_name, action_name);
        let animation = self.actor_clip(&path)
            .map(|clip| {
                let mesh = AnimatedMeshComponent::new(entity.clone(), self.factory.clone());
                if bind_now {
                    mesh.set_shared_clip(clip);
                } else {
                    mesh.prepare_shared_clip(clip);
                }
                ComRc::from_object(mesh)
            })
            .or_else(|_| {
                let folder = path.parent().ok_or_else(|| anyhow::anyhow!("Missing actor folder"))?;
                super::scene::create_animation_from_msh(
                    entity, &self.factory, &self.vfs, folder, action_name,
                )
            })
            .ok()?;
        if self.game == GameType::PAL3 {
            animation.inner::<AnimatedMeshComponent>().set_frame_delta(pal3_actor_frame_delta);
        }
        Some(animation)
    }

    pub fn mv3_path(&self, role_name: &str, action_name: &str) -> PathBuf {
        self.basedata_path
            .join("ROLE")
            .join(role_name)
            .join(action_name)
            .with_extension("mv3")
    }

    pub fn load_scn_pol(
        &self,
        cpk_name: &str,
        scn_name: &str,
        pol_name: &str,
        is_night: bool,
        index: u16,
    ) -> Option<ComRc<IEntity>> {
        for path in self.scene_pol_paths(cpk_name, scn_name, pol_name, is_night) {
            if self.vfs.open(&path).is_ok() {
                return Some(create_entity_from_pol_model(
                    &self.factory,
                    &self.vfs,
                    path,
                    format!("OBJECT_{}", index),
                    true,
                ));
            }
        }

        None
    }

    fn scene_pol_paths(
        &self,
        cpk_name: &str,
        scn_name: &str,
        pol_name: &str,
        is_night: bool,
    ) -> Vec<PathBuf> {
        let folder = self.scene_path.join(cpk_name).join(scn_name);
        let mut paths = Vec::with_capacity(if is_night { 2 } else { 1 });
        if is_night {
            paths.push(folder.join("1").join(pol_name).with_extension("pol"));
        }
        paths.push(folder.join(pol_name).with_extension("pol"));
        paths
    }

    #[cfg(target_os = "vita")]
    pub(crate) fn cached_ground(&self, cpk: &str, base: &str, is_night: bool) -> Option<PreparedGround> {
        let mut cache = self.ground_cache.borrow_mut();
        let cached = cache.as_ref()?;
        if cached.cpk.eq_ignore_ascii_case(cpk)
            && cached.base.eq_ignore_ascii_case(base) && cached.is_night == is_night
        {
            log::info!("vita: reusing prepared ground {cpk}/{base}");
            return Some(cached.ground.clone());
        }
        if retain_parent_ground(&cached.cpk, &cached.base, cpk, base) {
            log::info!("vita: retaining {}/{} ground during {cpk}/{base}", cached.cpk, cached.base);
            return None;
        }
        cache.take();
        None
    }

    #[cfg(target_os = "vita")]
    pub(crate) fn cache_ground(&self, cpk: &str, base: &str, is_night: bool, ground: PreparedGround) {
        self.ground_cache.replace(Some(CachedGround {
            cpk: cpk.to_ascii_lowercase(),
            base: base.to_ascii_lowercase(),
            is_night,
            ground,
        }));
    }

    #[cfg(target_os = "vita")]
    pub(crate) fn open_deferred_ground(
        &self,
        cpk_name: &str,
        scn_name: &str,
        is_night: bool,
    ) -> Option<super::loaders::pol::DeferredGroundPol> {
        use super::loaders::pol::{DeferredGroundPol, GroundLighting};
        let lighting = GroundLighting::for_scene(self.game, cpk_name, scn_name, is_night);
        for path in self.scene_pol_paths(cpk_name, scn_name, scn_name, is_night) {
            match DeferredGroundPol::open(&self.vfs, path.clone(), lighting) {
                Ok(loader) => return Some(loader),
                Err(error) => {
                    if !error
                        .downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
                    {
                        log::error!("vita: cannot open ground {}: {error:#}", path.display());
                    }
                }
            }
        }
        log::warn!("vita: no ground model for {cpk_name}/{scn_name}");
        None
    }

    pub fn load_scn_cvd(
        &self,
        cpk_name: &str,
        scn_name: &str,
        cvd_name: &str,
        is_night: bool,
        index: u16,
    ) -> Option<ComRc<IEntity>> {
        let folder = self.scene_path.join(cpk_name).join(scn_name);
        let mut paths = vec![];
        if is_night {
            paths.push(folder.join("1").join(cvd_name).with_extension("cvd"));
        }

        paths.push(folder.join(cvd_name).with_extension("cvd"));

        for path in &paths {
            if self.vfs.open(path).is_ok() {
                return Some(create_entity_from_cvd_model(
                    self.factory.clone(),
                    &self.vfs,
                    path,
                    format!("OBJECT_{}", index),
                    true,
                ));
            }
        }

        None
    }

    pub fn load_object_item_pol(
        &self,
        obj_name: &str,
        index: u16,
        visible: bool,
    ) -> Option<ComRc<IEntity>> {
        let path = self.get_object_item_path(obj_name);
        if self.vfs.open(&path).is_ok() {
            Some(create_entity_from_pol_model(
                &self.factory,
                &self.vfs,
                &path,
                format!("OBJECT_{}", index),
                visible,
            ))
        } else {
            None
        }
    }

    pub fn load_object_item_cvd(
        &self,
        obj_name: &str,
        index: u16,
        visible: bool,
    ) -> Option<ComRc<IEntity>> {
        let path = self.get_object_item_path(obj_name);
        if self.vfs.open(&path).is_ok() {
            Some(create_entity_from_cvd_model(
                self.factory.clone(),
                &self.vfs,
                &path,
                format!("OBJECT_{}", index),
                visible,
            ))
        } else {
            None
        }
    }

    /// Path to the PAL3 scene-effect (`EffectScn`) asset root.
    fn effect_scn_root(&self) -> PathBuf {
        self.basedata_path.join("EffectScn")
    }

    pub(crate) fn load_snow_barrier(&self, index: u16) -> Option<ComRc<IEntity>> {
        crate::openpal3::scene::build_snow_barrier(
            &self.factory, &self.vfs, &self.effect_scn_root(), index,
        )
    }

    /// Build a PAL3 scene effect (candle / lamp / torch / fire) for the
    /// given effect id (`ScnNode::dw184[3]`). Returns the holder entity
    /// (flame attached) or the bare flame, or `None` for unknown ids.
    pub fn load_scene_effect(&self, effect_id: u32, index: u16) -> Option<ComRc<IEntity>> {
        crate::openpal3::scene::build_effect(
            &self.factory,
            &self.vfs,
            &self.effect_scn_root(),
            effect_id,
            index,
        )
    }

    pub fn load_music_data(&self, music_name: &str) -> io::Result<Vec<u8>> {
        let path = self.music_path.join(music_name).with_extension("mp3");
        self.vfs.read_to_end(&path).inspect_err(|error| {
            log::warn!("Cannot read PAL3 music {}: {error}", path.display());
        })
    }

    pub fn try_load_movie_data(&self, movie_name: &str) -> io::Result<Box<dyn SeekRead>> {
        let movie = self.movie_path.join(movie_name).with_extension("bik");
        let end_movie = self.movie_end_path.join(movie_name).with_extension("bik");
        let effect_movie = self
            .movie_effect_path
            .join(movie_name)
            .with_extension("bik");
        let file = self
            .vfs
            .open(movie)
            .or_else(|_| self.vfs.open(end_movie))
            .or_else(|_| self.vfs.open(effect_movie))?;

        Ok(Box::new(BufReader::new(file)))
    }

    pub fn load_snd_data(&self, snd_name: &str) -> io::Result<Vec<u8>> {
        let path = self.snd_path.join(snd_name).with_extension("wav");
        self.vfs.read_to_end(path)
    }

    fn get_object_item_path(&self, obj_name: &str) -> PathBuf {
        if obj_name.contains('.') {
            self.basedata_path.join("object").join(&obj_name)
        } else {
            self.basedata_path
                .join("item")
                .join(&obj_name)
                .join(&obj_name)
                .with_extension("pol")
        }
    }
}
