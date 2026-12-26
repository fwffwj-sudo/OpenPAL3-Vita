use anyhow::{Context, Result, bail};
use common::store_ext::StoreExt2;
use crosscom::ComRc;
use fileformats::pal3::scene_names::SceneNames;
use ini::Ini;
use radiance::{
    comdef::{IEntity, IEntityExt, IScene, ISceneExt},
    math::Vec3,
    scene::{Camera, CoreScene},
};

use crate::openpal3::{
    asset_manager::AssetManager,
    loaders::pol::try_create_entity_from_pol_model,
    scene::{RoleAnimationRepeatMode, RoleController},
};

use super::{
    camera::EntryCamera,
    commands::{ActionId, BattleCommands},
    melee_presentation::MeleePresentation,
    movement::{apply_heading, attack_contact_point},
    timeline::ACTOR_SLOTS,
};

#[path = "party_range.rs"]
pub(super) mod party_range;

/// Native 0x50a520 reads the active clip's collision OBBox Z extent, not
/// its sphere radius, height, or a yaw-transformed world AABB.
fn contact_radius(slot: usize, min: Vec3, max: Vec3) -> Result<f32> {
    if slot >= ACTOR_SLOTS
        || [min.x, min.y, min.z, max.x, max.y, max.z]
            .iter()
            .any(|value| !value.is_finite())
        || min.x > max.x
        || min.y > max.y
        || min.z > max.z
    {
        bail!("Invalid battle actor collision bounds");
    }
    let extent = max.z - min.z;
    let radius = (f64::from(extent) * 0.5 - if slot == 1 { 10. } else { 0. }) as f32;
    if !radius.is_finite() {
        bail!("Invalid battle actor contact radius");
    }
    Ok(radius)
}

pub(super) fn rest_yaw(slot: usize) -> f32 {
    if slot < 5 { 45. } else { -135. }
}

/// Native 0x509540 chooses fixed battle bodies, independently of adventure models.
pub(crate) fn party_battle_model(slot: usize) -> Option<&'static str> {
    ["101", "104", "106", "107", "102"].get(slot).copied()
}

mod lineup;

pub struct ArenaConfig {
    mappings: SceneNames,
    positions: [Vec3; ACTOR_SLOTS],
    radius: f32,
    roll: f32,
    party_center: Vec3,
}

pub struct ArenaSelection {
    pub name: String,
    /// Water, fire, wind, thunder, earth, indexed like combat stat elements.
    pub element: usize,
}

impl ArenaConfig {
    pub fn load(assets: &AssetManager) -> Result<Self> {
        if assets.game() != crate::GameType::PAL3 {
            bail!("Battle arena configuration is only verified for PAL3");
        }
        Self::parse(
            &assets
                .vfs()
                .read_to_end_from_gbk("/basedata/basedata/datascript/combatScn.txt")
                .map_err(|error| anyhow::anyhow!("{error}"))?,
            &assets
                .vfs()
                .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .map_err(|error| anyhow::anyhow!("{error}"))?,
        )
    }

    pub fn parse(mapping: &str, combat: &str) -> Result<Self> {
        let ini = Ini::load_from_str(combat)?;
        let point = |name: &str, prefix: &str| -> Result<Vec3> {
            let section = ini.section(Some(name)).with_context(|| format!("Missing [{name}]"))?;
            let coordinate = |axis| -> Result<f32> {
                let key = format!("{prefix}{axis}");
                let value: f32 = section
                    .get(&key)
                    .with_context(|| format!("Missing {key}"))?
                    .split(';')
                    .next()
                    .unwrap()
                    .trim()
                    .parse()
                    .with_context(|| format!("Invalid {key}"))?;
                if !value.is_finite() {
                    bail!("Nonfinite {key}");
                }
                Ok(value)
            };
            // Native 0x511835 initializes Y=0; POL/MV3 coordinates reflect X/Z.
            Ok(Vec3::new(-coordinate("x")?, 0., -coordinate("z")?))
        };
        let mut positions = [Vec3::new(0., 0., 0.); ACTOR_SLOTS];
        for (index, position) in positions.iter_mut().enumerate() {
            *position = point("RolePos", &format!("Role{index}-"))?;
        }
        let lineup_value = |key: &str| {
            ini.section(Some("FiveLineup"))?.get(key)?.split(';').next()?.trim()
                .parse::<f32>().ok().filter(|x| x.is_finite())
        };
        // Native 0x5118e8 swaps formation entries 3 and 4, not actor identities.
        positions.swap(2, 3);
        Ok(Self {
            mappings: SceneNames::parse(mapping),
            positions,
            radius: lineup_value("radius").filter(|r| *r > 0.).unwrap_or(207.),
            roll: lineup_value("roll").unwrap_or(-0.5),
            party_center: point("FiveLineup", "")?,
        })
    }

    pub fn select(&self, cpk: &str, block: &str, terrain: u8) -> Result<ArenaSelection> {
        let scene = format!("{cpk}_{block}");
        let name = self
            .mappings
            .lookup(&scene, &terrain.to_string())
            .with_context(|| format!("No battle arena mapping for {scene}/{terrain}"))?
            .trim()
            .to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            bail!("Invalid battle arena name");
        }
        let element: usize = self
            .mappings
            .lookup("fivemagic", &name)
            .with_context(|| format!("Missing arena element for {name}"))?
            .trim()
            .parse()?;
        if !(1..=5).contains(&element) {
            bail!("Invalid arena element for {name}");
        }
        Ok(ArenaSelection {
            name,
            element: element - 1,
        })
    }

    // 0x510197 rotates the party ring after the Role2/Role3 exchange.
    // The sixth party coordinate is independent of the six enemy positions.
    fn party_positions(&self, element: usize) -> [Vec3; 6] {
        let order = [
            [0, 1, 2, 3, 4], [4, 0, 3, 1, 2], [3, 2, 0, 4, 1],
            [2, 4, 1, 0, 3], [1, 3, 4, 2, 0],
        ][element];
        std::array::from_fn(|i| if i == 5 { self.party_center } else { self.positions[order[i]] })
    }

    pub fn rest_positions(
        &self,
        formation: &[Option<u8>; ACTOR_SLOTS],
    ) -> Result<[Option<Vec3>; ACTOR_SLOTS]> {
        self.placed_positions(formation, &self.party_positions(0))
    }

    fn placed_positions(
        &self,
        formation: &[Option<u8>; ACTOR_SLOTS],
        party: &[Vec3; 6],
    ) -> Result<[Option<Vec3>; ACTOR_SLOTS]> {
        let mut positions = [None; ACTOR_SLOTS];
        for (slot, entry) in formation.iter().enumerate() {
            let Some(entry) = entry else { continue };
            if !(1..=6).contains(entry) {
                bail!("Unsupported formation position {entry} for actor {slot}");
            }
            let index = usize::from(*entry) - 1;
            positions[slot] = Some(if slot < 5 { party[index] } else { self.positions[5 + index] });
        }
        Ok(positions)
    }
}

pub struct BattleArena {
    pub scene: ComRc<IScene>,
    pub selection: ArenaSelection,
    pub rest_positions: [Option<Vec3>; ACTOR_SLOTS],
    party_positions: [Vec3; 6],
    lineup: lineup::Lineup,
    combined_positions: [Vec3; 6],
    enemy_positions: [Vec3; ACTOR_SLOTS - 5],
    actors: [Option<ComRc<IEntity>>; ACTOR_SLOTS],
}

impl BattleArena {
    /// Pull the ordinary gameplay camera back along its original viewing axis.
    /// Measure the actual occupied formation, including headroom for tall actors.
    pub(super) fn frame_formation(&self, initial: bool) {
        let mut camera = self.scene.camera_mut();
        // z05 has a cabin immediately behind the authored end pose. Keep
        // that eye even on summons and expand horizontally on wide displays.
        if self.selection.name.eq_ignore_ascii_case("z05") {
            let aspect = camera.aspect();
            if initial && aspect > 1. {
                let ratio = 0.75 * aspect;
                camera.set_fov43(2. * (ratio * 25f32.to_radians().tan()).atan() / ratio);
            }
            return;
        }
        let matrix = camera.transform().matrix();
        let view = radiance::math::Mat44::inversed(&matrix);
        let view = view.floats();
        let projection = camera.projection_matrix().floats();
        let mut retreat = if initial { 125.0f32 } else { 0. };
        for point in self.rest_positions.iter().flatten() {
            for height in [0., 105.] {
                let p = [point.x, point.y + height, point.z, 1.];
                let eye = view.map(|row| row.into_iter().zip(p).map(|(a, b)| a * b).sum::<f32>());
                let depth = (eye[0].abs() + 32.) * projection[0][0].abs() / 0.78;
                let depth = depth.max((eye[1].abs() + 20.) * projection[1][1].abs() / 0.69);
                retreat = retreat.max(depth + eye[2]);
            }
        }
        let back = Vec3::new(matrix[0][2], matrix[1][2], matrix[2][2]);
        let eye = camera.transform().position();
        camera.transform_mut().set_position(&Vec3::add(&eye, &Vec3::scalar_mul(retreat, &back)));
    }
    pub fn load_ordinary_entry(
        assets: &AssetManager,
        config: &ArenaConfig,
        selection: ArenaSelection,
        formation: &[Option<u8>; ACTOR_SLOTS],
        aspect: f32,
    ) -> Result<(Self, EntryCamera)> {
        let entry = EntryCamera::load(assets)?;
        let camera = entry.initial_camera(aspect)?;
        Ok((
            Self::load(assets, config, selection, formation, camera)?,
            entry,
        ))
    }

    /// The host supplies its camera; selecting the native entry camera is a
    /// separate lifecycle decision, not a guessed default of this loader.
    pub fn load(
        assets: &AssetManager,
        config: &ArenaConfig,
        selection: ArenaSelection,
        formation: &[Option<u8>; ACTOR_SLOTS],
        camera: Camera,
    ) -> Result<Self> {
        if assets.game() != crate::GameType::PAL3 {
            bail!("Battle arenas are only verified for PAL3");
        }
        if selection.name.is_empty()
            || !selection
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
            || selection.element >= 5
        {
            bail!("Invalid battle arena selection");
        }
        let party_positions = config.party_positions(selection.element);
        let rest_positions = config.placed_positions(formation, &party_positions)?;
        let path = format!("/basedata/basedata/cbScene/{0}/{0}.pol", selection.name,);
        let ground = try_create_entity_from_pol_model(
            &assets.component_factory(),
            assets.vfs(),
            &path,
            "battle-ground".into(),
            true,
        )
        .with_context(|| format!("Loading battle arena {}", selection.name))?;
        // The POL loader keeps raw vertices. Match the reflected X/Z of
        // the combat camera and RolePos table on the ship's asymmetric deck.
        if selection.name.eq_ignore_ascii_case("z05") {
            ground.transform().borrow_mut().rotate_axis_angle(
                &Vec3::new(0., 1., 0.), std::f32::consts::PI,
            );
        }
        let scene = CoreScene::create();
        *scene.camera_mut() = camera;
        scene.set_active(false);
        scene.add_entity(ground);
        Ok(Self {
            scene,
            selection,
            rest_positions,
            party_positions,
            lineup: lineup::Lineup::new(config, &party_positions),
            combined_positions: config.party_positions(0),
            enemy_positions: std::array::from_fn(|i| config.positions[5 + i]),
            actors: std::array::from_fn(|_| None),
        })
    }

    /// 0x508930 reads +19c4 even for empty enemy slots. The neutral
    /// point is FiveLineup on the party side, slot ten on the enemy side.
    pub(super) fn spell_anchors(&self) -> super::effect_playback::SpellVisualAnchors {
        let native = |point| {
            let p = super::movement::reflected(point);
            [p.x, p.y, p.z]
        };
        super::effect_playback::SpellVisualAnchors {
            party_lineup: native(self.party_positions[5]),
            enemy_reference: native(self.enemy_positions[5]),
            actor_rest: std::array::from_fn(|slot| {
                self.rest_positions[slot]
                    .or_else(|| (slot >= 5).then(|| self.enemy_positions[slot - 5]))
                    .map(native)
            }),
        }
    }

    // 0x4ff3d0 uses +5c + formation * 12, the unrotated RolePos table.
    // Rest coordinates stay unchanged and are restored by 0x4ff740.
    pub(super) fn stage_combination(
        &self,
        battle: &super::battle::BattleState,
        target: Option<usize>,
    ) -> Result<()> {
        for slot in 0..5 {
            // 0x4ff416 tests +241 and +242. The enemy reference below
            // uses +241, !+598 and the independent model flag +110.
            if !battle.actor(slot).is_some_and(|a| a.vitals.enabled) {
                continue;
            }
            let Some(entity) = self.actor(slot) else {
                continue;
            };
            let position = battle
                .formation_slot(slot)
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| self.combined_positions.get(usize::from(i)))
                .context("No staging position for combination member")?;
            let transform = entity.transform();
            let mut pose = transform.borrow_mut();
            pose.set_position(position);
            apply_heading(&mut pose, rest_yaw(slot));
        }
        if let Some(target) = target.filter(|&slot| slot != 10) {
            if let Some(entity) = self.actor(10)
                && battle.actor(10).is_some_and(|a| !a.vitals.removed)
                && battle.feedback.model_enabled(10)
            {
                entity
                    .transform()
                    .borrow_mut()
                    .set_position(&self.enemy_positions[5]);
                entity.set_visible(false);
            }
            if let Some(entity) = self.actor(target) {
                entity
                    .transform()
                    .borrow_mut()
                    .set_position(&self.enemy_positions[5]);
            }
        }
        Ok(())
    }

    pub(super) fn restore_combination(&self, battle: &super::battle::BattleState) {
        for slot in 0..ACTOR_SLOTS {
            let Some(actor) = battle.actor(slot).filter(|a| !a.vitals.removed) else {
                continue;
            };
            if let Some((entity, position)) = self.actor(slot).zip(self.rest_positions[slot]) {
                let transform = entity.transform();
                let mut pose = transform.borrow_mut();
                pose.set_position(&position);
                apply_heading(&mut pose, rest_yaw(slot));
                if slot == 10 && actor.vitals.enabled {
                    entity.set_visible(true)
                }
            }
        }
    }

    pub(super) fn sync_party_formation(&mut self, formation: [Option<u8>; 5]) {
        for (slot, entry) in formation.into_iter().enumerate() {
            let Some(entry) = entry else { continue };
            let position = self.party_positions[usize::from(entry) - 1];
            self.rest_positions[slot] = Some(position);
            if let Some(entity) = &self.actors[slot] {
                entity.transform().borrow_mut().set_position(&position);
            }
        }
    }

    /// Install an ordinary-entry role in its real resting loop and native pose.
    pub fn add_actor(&mut self, slot: usize, entity: ComRc<IEntity>) -> Result<()> {
        let position = self
            .rest_positions
            .get(slot)
            .copied()
            .flatten()
            .with_context(|| format!("No formation position for actor {slot}"))?;
        if self.actors[slot].is_some() {
            bail!("Actor {slot} already installed");
        }
        let controller = RoleController::get_role_controller(entity.clone())
            .context("Missing battle role controller")?;
        let role = controller.inner::<RoleController>();
        let clip = if slot < 5 { "z04" } else { "z1" };
        if !role.prepare_anim(clip) {
            bail!("Missing battle rest animation {clip}");
        }
        let (min, max) = role
            .animation_bounds(clip)
            .context("Missing battle rest collision bounds")?;
        contact_radius(slot, min, max)?;
        // Ordinary native 0x5096d0 captures this yaw before any reversed-entry
        // facing adjustment. Special entry modes are not implemented here.
        role.set_auto_play_idle(false);
        role.set_active(true);
        role.play_anim(clip, RoleAnimationRepeatMode::Loop);
        let transform = entity.transform();
        let mut transform = transform.borrow_mut();
        transform.clear_rotation().set_position(&position);
        apply_heading(&mut transform, rest_yaw(slot));
        drop(transform);
        self.scene.add_entity(entity.clone());
        self.actors[slot] = Some(entity);
        Ok(())
    }

    pub(super) fn install_summon(&mut self, slot: usize, entity: ComRc<IEntity>) -> Result<()> {
        if self.actors[slot].is_some() {
            return self.replace_actor(slot, entity);
        }
        self.rest_positions[slot] = Some(self.enemy_positions[slot - 5]);
        self.add_actor(slot, entity)?;
        self.frame_formation(false);
        Ok(())
    }

    pub(super) fn replace_actor(&mut self, slot: usize, entity: ComRc<IEntity>) -> Result<()> {
        let old = self.actors[slot].take().context("Missing actor to replace")?;
        let name = old.name();
        if let Err(error) = self.add_actor(slot, entity) {
            self.actors[slot] = Some(old);
            return Err(error);
        }
        old.set_visible(false);
        self.scene.remove_entities_by_name(&name);
        Ok(())
    }

    pub fn actor(&self, slot: usize) -> Option<ComRc<IEntity>> {
        self.actors.get(slot)?.clone()
    }

    pub fn actor_contact_radius(&self, slot: usize) -> Result<f32> {
        let entity = self.actor(slot).context("Missing battle actor")?;
        let controller = RoleController::get_role_controller(entity)
            .context("Missing battle role controller")?;
        // 0x5096d0 records the rest mesh's width at actor installation.
        // An active hit, approach or spell must not change contact distance.
        let role = controller.inner::<RoleController>();
        let (min, max) = role
            .animation_bounds(if slot < 5 { "z04" } else { "z1" })
            .or_else(|| role.collision_bounds())
            .context("Missing battle actor collision bounds")?;
        contact_radius(slot, min, max)
    }

    /// Native 0x50a700 compares the current XYZ distance with 13, inclusively.
    pub fn actor_at_rest(&self, slot: usize) -> Result<bool> {
        let position = self
            .actor(slot)
            .context("Missing battle actor")?
            .transform()
            .borrow()
            .position();
        let rest = self
            .rest_positions
            .get(slot)
            .copied()
            .flatten()
            .context("Missing battle rest position")?;
        party_range::at_rest(
            [position.x, position.y, position.z],
            [rest.x, rest.y, rest.z],
        )
    }

    pub fn start_melee(
        &self,
        commands: &mut BattleCommands,
        id: ActionId,
    ) -> Result<MeleePresentation> {
        self.start_melee_with_tasks(commands, id, super::actor_tasks::ActorTaskQueue::default())
    }

    pub(super) fn start_melee_with_tasks(
        &self,
        commands: &mut BattleCommands,
        id: ActionId,
        tasks: super::actor_tasks::ActorTaskQueue<super::melee_presentation::Phase>,
    ) -> Result<MeleePresentation> {
        let (source, target) = commands
            .melee_presentation_slots(id)
            .map_err(|error| anyhow::anyhow!("Invalid melee command: {error:?}"))?;
        let result = (|| {
            let entity = self.actor(source).context("Missing melee source")?;
            let actor = commands
                .battle()
                .actor(source)
                .context("Missing melee actor")?;
            let contact = if MeleePresentation::aims_from_rest(source, actor) {
                self.actor(target)
                    .context("Missing ranged target")?
                    .transform()
                    .borrow()
                    .position()
            } else if tasks.is_idle() {
                self.attack_contact(
                    commands.battle(),
                    source,
                    target,
                    commands.melee_contact_mask(id),
                )?
            } else {
                entity.transform().borrow().position()
            };
            MeleePresentation::start_with_tasks(
                commands,
                id,
                entity,
                contact,
                self.rest_positions[source].context("Missing source rest position")?,
                rest_yaw(source),
                tasks,
            )
        })();
        if result.is_err() {
            let _ = commands.cancel(id);
        }
        result
    }

    pub(super) fn attack_contact(
        &self,
        battle: &super::battle::BattleState,
        source: usize,
        target: usize,
        mask: Option<u16>,
    ) -> Result<Vec3> {
        let Some(mask) = mask else {
            return self.melee_contact(battle, source, target);
        };
        let (first, other) = battle
            .attack_contact_slots(mask)
            .context("Empty attack group")?;
        let position = |slot: usize| {
            // 0x4fbff5 still installs a rest position in empty enemy slots.
            self.rest_positions[slot]
                .or_else(|| (slot >= 5).then(|| self.enemy_positions[slot - 5]))
                .context("Missing attack rest position")
        };
        let start = self
            .actor(source)
            .context("Missing melee source")?
            .transform()
            .borrow()
            .position();
        let actor = battle.actor(source).context("Missing melee actor")?;
        let radii = if other.is_some() {
            (0., 0.)
        } else {
            let target_radius = if first == 10 && self.actor(first).is_none() {
                // Slots 5 and 7 bracket an unoccupied middle. No model
                // bounds are available for that virtual anchor.
                0.
            } else {
                self.actor_contact_radius(first)?
            };
            (self.actor_contact_radius(source)?, target_radius)
        };
        super::movement::group_contact_point(
            start,
            position(first)?,
            other.map(position).transpose()?,
            radii.0,
            radii.1,
            source == 4 && actor.weapon_subtype == 1,
        )
    }

    pub(super) fn melee_contact(
        &self,
        battle: &super::battle::BattleState,
        source: usize,
        target: usize,
    ) -> Result<Vec3> {
        attack_contact_point(
            self.actor(source)
                .context("Missing melee source")?
                .transform()
                .borrow()
                .position(),
            self.rest_positions[target].context("Missing target rest position")?,
            self.actor_contact_radius(source)?,
            self.actor_contact_radius(target)?,
            matches!(
                battle.actor(source).context("Missing melee actor")?.role_id,
                Some(7364 | 7381)
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires PAL3_PARTY_BODY_ORACLE from the local original executable"]
    fn party_battle_bodies_match_native_construction() {
        let path = std::env::var("PAL3_PARTY_BODY_ORACLE").unwrap();
        let oracle: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for case in oracle["cases"].as_array().unwrap() {
            let slot = case["slot"].as_i64().unwrap();
            let expected = case["loads"][0]["model"].as_str();
            assert_eq!(party_battle_model(slot as usize), expected, "{case}");
        }
    }

    fn combat() -> String {
        let mut text = "[FiveLineup]\nx=77\nz=-82\n[RolePos]\n".to_owned();
        for index in 0..ACTOR_SLOTS {
            text += &format!(
                "Role{index}-x={}\nRole{index}-z=-{} ; ignored\n",
                index + 1,
                index + 1
            );
        }
        text
    }

    #[test]
    fn arena_selection_uses_terrain_then_default_and_validates_references() {
        let config = ArenaConfig::parse(
            "BEGIN,fivemagic\nz22 $3&\nz01 $5&\nEND\n\
             BEGIN,Q01_X\ndefault $z22&\n2 $z01&\nEND\n",
            &combat(),
        )
        .unwrap();
        let selected = config.select("q01", "x", 2).unwrap();
        assert_eq!((selected.name.as_str(), selected.element), ("z01", 4));
        let selected = config.select("Q01", "X", 99).unwrap();
        assert_eq!((selected.name.as_str(), selected.element), ("z22", 2));
        assert!(config.select("unknown", "x", 2).is_err());
        for value in ["../z22", "missing"] {
            let invalid =
                ArenaConfig::parse(&format!("BEGIN,q01_x\ndefault ${value}&\nEND"), &combat())
                    .unwrap();
            assert!(invalid.select("q01", "x", 0).is_err());
        }
    }

    #[test]
    fn formation_positions_follow_native_permutation_and_saved_slots_not_actor_index() {
        let config = ArenaConfig::parse("", &combat()).unwrap();
        let mut formation = [None; ACTOR_SLOTS];
        formation[0] = Some(3);
        formation[4] = Some(4);
        formation[5] = Some(1);
        formation[10] = Some(6);
        let positions = config.rest_positions(&formation).unwrap();
        for (slot, value) in [(0, 4.), (4, 3.), (5, 6.), (10, 11.)] {
            let position = positions[slot].unwrap();
            assert_eq!((position.x, position.y, position.z), (-value, 0., value));
        }
        assert!(positions[1].is_none());
        formation[0] = Some(6);
        let center = config.rest_positions(&formation).unwrap()[0].unwrap();
        assert_eq!((center.x, center.z), (-77., 82.));
        for (element, expected) in [
            [1, 2, 4, 3, 5, 77], [5, 1, 3, 2, 4, 77], [3, 4, 1, 5, 2, 77],
            [4, 5, 2, 1, 3, 77], [2, 3, 5, 4, 1, 77],
        ].into_iter().enumerate() {
            assert_eq!(config.party_positions(element).map(|p| -p.x as i32), expected);
        }
        for invalid in [0, 7, 255] {
            formation[0] = Some(invalid);
            assert!(config.rest_positions(&formation).is_err());
        }
        assert!(ArenaConfig::parse("", &combat().replace("Role0-x=1", "Role0-x=NaN")).is_err());
        assert!(ArenaConfig::parse("", "[RolePos]").is_err());
    }

    #[test]
    fn contact_radius_uses_local_z_extent_and_preserves_small_slot_one_radii() {
        let min = Vec3::new(-100., -40., -4.);
        let max = Vec3::new(200., 2000., 6.);
        assert_eq!(contact_radius(0, min, max).unwrap(), 5.);
        assert_eq!(contact_radius(1, min, max).unwrap(), -5.);
        assert_eq!(contact_radius(10, min, max).unwrap(), 5.);
        assert!(contact_radius(11, min, max).is_err());
        assert!(contact_radius(0, max, min).is_err());
        assert!(contact_radius(0, Vec3::new(f32::NAN, 0., 0.), max).is_err());
    }

    #[test]
    #[ignore = "requires PAL3_SPAWN_GEOMETRY_ORACLE from the original executable/DLL"]
    fn contact_radius_and_rest_yaw_match_native_execution() {
        let oracle: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_SPAWN_GEOMETRY_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in oracle["radii"].as_array().unwrap() {
            let bounds: Vec<f32> = case["bounds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_f64().unwrap() as f32)
                .collect();
            let slot = case["slot"].as_u64().unwrap() as usize;
            assert_eq!(
                contact_radius(
                    slot,
                    Vec3::new(bounds[0], bounds[1], bounds[2]),
                    Vec3::new(bounds[3], bounds[4], bounds[5]),
                )
                .unwrap(),
                case["radius"].as_f64().unwrap() as f32,
            );
        }
        for case in oracle["spawns"].as_array().unwrap() {
            let slot = case["slot"].as_u64().unwrap() as usize;
            let yaw = rest_yaw(slot);
            assert_eq!(yaw, case["rest_yaw"].as_f64().unwrap() as f32);
            let reversed = case["reversed"].as_bool().unwrap();
            assert_eq!(
                yaw + if reversed { 180. } else { 0. },
                case["yaw"].as_f64().unwrap() as f32
            );
            assert_eq!(case["position"], case["rest"]);
        }
    }
}
