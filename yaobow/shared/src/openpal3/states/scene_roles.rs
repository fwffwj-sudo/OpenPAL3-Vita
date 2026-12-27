//! PAL3 file checkpoints. Unlike the per-map encounter list these roles
//! belong only to the current visit (0x538bcf, 0x53813b).
use crate::openpal3::{
    comdef::IRoleController, loaders::scn_loader::ScnRole, scene::RoleController,
};
use crosscom::ComRc;
use radiance::{
    comdef::{IEntity, IEntityExt},
    math::{Transform, Vec3},
};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SceneRoles {
    players: [Option<Role>; 5],
    actors: Vec<Option<Role>>,
    // Missing in checkpoints that predate signed NPC headings. Leave
    // unbound legacy checkpoints unmarked until we can compare live poses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    npc_facing_version: Option<u8>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Pose {
    id: u8,
    active: bool,
    position: Vec3,
    layer: usize,
    facing_degrees: f32,
    procedure: i32,
    // Position and heading do not identify the next waypoint on a
    // looping or reversing guard patrol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guard_patrol: Option<(usize, bool)>,
}

// Read the actual controller at save time, even mid-command or before the
// first field tick. Cloning the persistent state freezes its current values.
#[derive(Deserialize)]
#[serde(try_from = "Pose")]
enum Role {
    Stored(Pose),
    Live {
        id: u8,
        entity: ComRc<IEntity>,
        controller: ComRc<IRoleController>,
        guard: bool,
        stationary_npc: bool,
    },
}

impl TryFrom<Pose> for Role {
    type Error = &'static str;

    fn try_from(pose: Pose) -> Result<Self, Self::Error> {
        let Vec3 { x, y, z } = pose.position;
        if ![x, y, z, pose.facing_degrees]
            .into_iter()
            .all(f32::is_finite)
        {
            return Err("Invalid saved role pose");
        }
        Ok(Self::Stored(pose))
    }
}

impl Clone for Role {
    fn clone(&self) -> Self {
        Self::Stored(self.pose())
    }
}

impl Serialize for Role {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.pose().serialize(serializer)
    }
}

pub(super) fn facing(transform: &Transform) -> Option<f32> {
    let matrix = transform.matrix();
    let (x, z) = (-matrix[0][2], -matrix[2][2]);
    (x.is_finite() && z.is_finite() && (x != 0. || z != 0.))
        .then(|| x.atan2(z).to_degrees().rem_euclid(360.))
}

pub(super) fn face(transform: &mut Transform, degrees: f32) {
    transform
        .clear_rotation()
        .rotate_axis_angle_local(&Vec3::UP, (degrees - 180.).to_radians());
}

impl Role {
    fn pose(&self) -> Pose {
        match self {
            Self::Stored(pose) => *pose,
            Self::Live {
                id,
                entity,
                controller,
                guard,
                ..
            } => {
                let role = controller.inner::<RoleController>();
                let transform = entity.transform();
                let transform = transform.borrow();
                Pose {
                    id: *id,
                    active: role.is_active(),
                    position: transform.position(),
                    layer: role.nav_layer(),
                    facing_degrees: facing(&transform).unwrap_or(0.),
                    procedure: role.proc_id(),
                    guard_patrol: if *guard { role.patrol_progress() } else { None },
                }
            }
        }
    }

    fn id(&self) -> u8 {
        match self {
            Self::Stored(pose) => pose.id,
            Self::Live { id, .. } => *id,
        }
    }

    fn apply(&self, pose: Pose, max_layer: usize, legacy: bool) {
        let Self::Live {
            entity, controller, guard, stationary_npc, ..
        } = self
        else {
            return;
        };
        let role = controller.inner::<RoleController>();
        // Beta 76 and older reflected the X component of the initial
        // heading. Compare before applying any saved movement or script
        // changes. A conversation can rotate a role without moving it.
        let mirrored_spawn = legacy
            && *stationary_npc
            && role.proc_id() == pose.procedure
            && role.nav_layer() == pose.layer
            && {
                let transform = entity.transform();
                let spawn = transform.borrow();
                Vec3::sub(&spawn.position(), &pose.position).norm() < 0.001
                    && facing(&spawn).is_some_and(|angle| {
                        let delta = (pose.facing_degrees + angle + 180.).rem_euclid(360.) - 180.;
                        delta.abs() < 0.001
                    })
            };
        if role.is_active() != pose.active {
            role.set_active(pose.active);
        }
        role.set_nav_layer(pose.layer.min(max_layer));
        role.set_proc_id(pose.procedure);
        if *guard && let Some(progress) = pose.guard_patrol {
            role.restore_patrol_progress(progress);
        }
        let transform = entity.transform();
        let mut transform = transform.borrow_mut();
        transform.set_position(&pose.position);
        if !mirrored_spawn {
            face(&mut transform, pose.facing_degrees);
        }
    }
}

impl SceneRoles {
    pub(crate) fn bind(entities: Vec<ComRc<IEntity>>, source: &[ScnRole]) -> Self {
        let mut guards = [false; 256];
        let mut stationary = [false; 256];
        for role in source {
            let i = usize::from(role.index);
            guards[i] = role.is_warehouse_patrol();
            stationary[i] = role.index > 5 && !guards[i]
                && role.encounter_palette().is_none() && role.patrol_path.len() < 2;
        }
        let mut by_id = entities
            .into_iter()
            .filter_map(|entity| {
                let id = entity.name().strip_prefix("ROLE_")?.parse::<u8>().ok()?;
                let controller = RoleController::get_role_controller(entity.clone())?;
                Some((
                    id,
                    Role::Live {
                        id,
                        entity,
                        controller,
                        guard: guards[usize::from(id)],
                        stationary_npc: stationary[usize::from(id)],
                    },
                ))
            })
            .collect::<BTreeMap<_, _>>();
        // Follow SCN order, retaining a hole for every missing model. The
        // optional Huaying actor (5) is handled by the existing story state.
        Self {
            players: std::array::from_fn(|i| by_id.remove(&(i as u8))),
            npc_facing_version: Some(1),
            actors: source
                .iter()
                .map(|role| by_id.remove(&role.index))
                .collect(),
        }
    }

    pub(super) fn restore_from(&self, saved: &Self, layer_count: usize) {
        let restore = |live: &[Option<Role>], previous: &[Option<Role>]| {
            if live.len() != previous.len()
                || live
                    .iter()
                    .zip(previous)
                    .any(|(to, from)| matches!((to, from), (Some(a), Some(b)) if a.id() != b.id()))
            {
                log::warn!("PAL3 saved roles do not match the scene, keeping authored defaults");
                return;
            }
            for (to, from) in live.iter().zip(previous) {
                if let (Some(to), Some(from)) = (to, from) {
                    to.apply(from.pose(), layer_count.saturating_sub(1), saved.npc_facing_version.is_none());
                }
            }
        };
        restore(&self.players, &saved.players);
        restore(&self.actors, &saved.actors);
    }
}
