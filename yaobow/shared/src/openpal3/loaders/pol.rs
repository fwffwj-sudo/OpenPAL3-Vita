use common::store_ext::StoreExt2;
use crosscom::ComRc;
use fileformats::pol::{PolFile, PolMaterialInfo, PolTriangle, PolVertex, read_pol};
use mini_fs::{MiniFs, StoreExt};
use radiance::comdef::{IEntity, IStaticMeshComponent};
use radiance::components::mesh::{Geometry, StaticMeshComponent, TexCoord};
use radiance::math::Vec3;
use radiance::rendering::{
    BlendMode, ComponentFactory, LightMapMaterialDef, MaterialDef, Pal3ActorMaterialDef,
    Pal3GeomMaterialDef, SimpleMaterialDef,
};
use radiance::scene::CoreEntity;
use radiance::rendering::{ShaderProgram, TextureDef};
use std::{collections::HashMap, sync::Arc};
#[cfg(target_os = "vita")]
use std::{collections::HashSet, time::{Duration, Instant}};
use std::io::BufReader;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

pub fn create_entity_from_pol_model<P: AsRef<Path>>(
    component_factory: &Rc<dyn ComponentFactory>,
    vfs: &MiniFs,
    path: P,
    name: String,
    visible: bool,
) -> ComRc<IEntity> {
    try_create_entity_from_pol_model(component_factory, vfs, path, name, visible).unwrap()
}

pub(crate) fn try_create_entity_from_pol_model<P: AsRef<Path>>(
    component_factory: &Rc<dyn ComponentFactory>,
    vfs: &MiniFs,
    path: P,
    name: String,
    visible: bool,
) -> anyhow::Result<ComRc<IEntity>> {
    try_create_pol_with(component_factory, vfs, path, name, visible, |_| {})
}

pub(crate) fn try_create_pol_with(
    component_factory: &Rc<dyn ComponentFactory>,
    vfs: &MiniFs,
    path: impl AsRef<Path>,
    name: String,
    visible: bool,
    prepare: impl Fn(&mut Geometry),
) -> anyhow::Result<ComRc<IEntity>> {
    let entity = CoreEntity::create(name, visible);
    let (mut geometries, bounds) = load_pol_model(vfs, path)?;
    for geometry in &mut geometries {
        prepare(geometry);
    }
    let mesh_component =
        StaticMeshComponent::new(entity.clone(), geometries, component_factory.clone());
    if let Some(bounds) = bounds {
        mesh_component.set_model_bounds(bounds);
    }
    entity.add_component(
        IStaticMeshComponent::uuid(),
        crosscom::ComRc::from_object(mesh_component),
    );
    Ok(entity)
}

pub(crate) fn create_menu_preview(
    factory: &Rc<dyn ComponentFactory>,
    vfs: &MiniFs,
    model: &str,
    texture_override: Option<&str>,
) -> anyhow::Result<ComRc<IEntity>> {
    let pol = read_pol(&mut BufReader::new(vfs.open(model)?))?;
    let bounds = model_bounds(&pol);
    let mut geometries = Vec::new();
    for mesh in &pol.meshes {
        for info in &mesh.material_info {
            let texture = match texture_override {
                Some(path) => PathBuf::from(path),
                None => Path::new(model).parent().unwrap().join(
                    info.texture_names
                        .first()
                        .and_then(|n| n.as_str().ok())
                        .ok_or_else(|| {
                            anyhow::anyhow!("UI model has no primary texture: {model}")
                        })?,
                ),
            };
            let dds = texture.with_extension("dds");
            let texture = if vfs.open(&dds).is_ok() { dds } else { texture };
            let texture_data = vfs.read_to_end(&texture)?;
            let material =
                SimpleMaterialDef::create2(texture.to_str().unwrap(), Some(texture_data));
            let blend = if info.use_alpha == 0 {
                BlendMode::Opaque
            } else {
                BlendMode::AlphaTest
            };
            geometries.push(create_geometry(
                &mesh.vertices,
                &info.triangles,
                material.with_blend(blend),
                false,
            ));
        }
    }
    let entity = CoreEntity::create(model.to_owned(), true);
    let mesh = StaticMeshComponent::new(entity.clone(), geometries, factory.clone());
    if let Some(bounds) = bounds {
        mesh.set_model_bounds(bounds);
    }
    entity.add_component(
        IStaticMeshComponent::uuid(),
        ComRc::from_object(mesh),
    );
    Ok(entity)
}

fn load_pol_model<P: AsRef<Path>>(
    vfs: &MiniFs,
    path: P,
) -> anyhow::Result<(Vec<Geometry>, Option<(Vec3, Vec3)>)> {
    let mut reader = BufReader::new(vfs.open(&path)?);
    let pol = read_pol(&mut reader)?;
    let bounds = model_bounds(&pol);
    let mut geometries = vec![];
    let mut lightmaps = HashMap::new();
    for mesh in &pol.meshes {
        for material in &mesh.material_info {
            // Single-texture POL surfaces carry no baked lightmap, so — like
            // the original engine — they are shaded by the scene's dynamic
            // `.lgt` lights (see `load_material`). Those need per-vertex
            // normals; multi-texture (lightmapped) surfaces keep the baked
            // path and omit normals so the lightmap pipeline's vertex layout
            // is unchanged.
            let lit = material.texture_count == 1;
            let geometry = create_geometry(
                &mesh.vertices,
                &material.triangles,
                load_material(&material, vfs, path.as_ref(), &mut lightmaps),
                lit,
            );

            geometries.push(geometry);
        }
    }

    Ok((geometries, bounds))
}

fn model_bounds(pol: &PolFile) -> Option<(Vec3, Vec3)> {
    // Original 0x10015ed9 loads these bounds; 0x429c5d caches GetTotalOBBox.
    pol.meshes
        .iter()
        .map(|mesh| {
            (
                Vec3::new(mesh.aabb_min.x, mesh.aabb_min.y, mesh.aabb_min.z),
                Vec3::new(mesh.aabb_max.x, mesh.aabb_max.y, mesh.aabb_max.z),
            )
        })
        .reduce(|(a, b), (c, d)| {
            (
                Vec3::new(a.x.min(c.x), a.y.min(c.y), a.z.min(c.z)),
                Vec3::new(b.x.max(d.x), b.y.max(d.y), b.z.max(d.z)),
            )
        })
}

#[cfg(any(target_os = "vita", test))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct GroundLighting {
    intensity: f32,
    ambient_floor: f32,
}

#[cfg(any(target_os = "vita", test))]
impl GroundLighting {
    pub(crate) fn for_scene(game: crate::GameType, cpk: &str, base: &str, is_night: bool) -> Self {
        if is_night {
            // Lift shadows on dedicated night variants without raising highlights.
            Self {
                intensity: POL_INTENSITY * 0.90,
                ambient_floor: 0.10,
            }
        } else if game == crate::GameType::PAL3 && cpk.eq_ignore_ascii_case("M03") && base == "1" {
            // Dadukou has a single baked night scene with the SCN night flag off.
            // Cancel VitaGL's 1.5 multiplier so even the brightest ground texels
            // cannot amplify the diffuse color. Keep the normal midtone curve.
            Self {
                intensity: 1.0 / 1.5,
                ambient_floor: 0.0,
            }
        } else {
            Self {
                intensity: POL_INTENSITY,
                ambient_floor: 0.0,
            }
        }
    }
}

#[test]
fn dadukou_ground_uses_stored_light_without_changing_other_scenes() {
    use crate::GameType::{PAL3, PAL3A};
    let ground = GroundLighting::for_scene(PAL3, "m03", "1", false);
    assert_eq!(1.5 * ground.intensity, 1.0);
    assert_eq!(ground.ambient_floor, 0.0);
    for (game, cpk, base) in [(PAL3, "M02", "1"), (PAL3, "M03", "2"), (PAL3A, "M03", "1")] {
        let day = GroundLighting::for_scene(game, cpk, base, false);
        assert_eq!((day.intensity, day.ambient_floor), (1.333, 0.0));
    }
    let night = GroundLighting::for_scene(PAL3, "T01", "1", true);
    assert_eq!((night.intensity, night.ambient_floor), (1.333 * 0.90, 0.10));
}

#[cfg(target_os = "vita")]
pub(crate) struct DeferredGroundPol {
    path: PathBuf,
    pending: std::collections::VecDeque<(Rc<Vec<PolVertex>>, PolMaterialInfo)>,
    total: usize,
    objects: Vec<radiance::rendering::RenderObjectHandle>,
    lightmap_textures: HashMap<PathBuf, Arc<TextureDef>>,
    uploaded_textures: HashSet<String>,
    resident_bytes: usize,
    started: Instant,
    lighting: GroundLighting,
}

#[cfg(target_os = "vita")]
#[derive(Clone)]
pub(crate) struct PreparedGround(Rc<radiance::rendering::RenderingComponent>);

#[cfg(target_os = "vita")]
impl PreparedGround {
    pub fn create_entity(&self) -> ComRc<IEntity> {
        use radiance::comdef::IEntityExt;
        let entity = CoreEntity::create(format!("OBJECT_{}", u16::MAX), true);
        entity.set_rendering_component(Some(self.0.clone()));
        entity
    }
}

#[cfg(target_os = "vita")]
impl DeferredGroundPol {
    pub fn open(vfs: &MiniFs, path: PathBuf, lighting: GroundLighting) -> anyhow::Result<Self> {
        let started = Instant::now();
        let pol = read_pol(&mut std::io::Cursor::new(vfs.read_to_end(&path)?))?;
        let pending: std::collections::VecDeque<_> = pol
            .meshes
            .into_iter()
            .flat_map(|mesh| {
                let vertices = Rc::new(mesh.vertices);
                mesh.material_info.into_iter().map(move |info| (vertices.clone(), info))
            })
            .collect();
        let total = pending.len();
        log::info!("vita: loading ground {} ({total} materials, parsed in {:.2}s)", path.display(), started.elapsed().as_secs_f32());
        Ok(Self {
            path,
            pending,
            total,
            objects: Vec::with_capacity(total),
            lightmap_textures: HashMap::new(),
            uploaded_textures: HashSet::new(),
            resident_bytes: 0,
            started: Instant::now(),
            lighting,
        })
    }

    pub fn advance(&mut self, factory: &dyn ComponentFactory, vfs: &MiniFs) -> f32 {
        let start = std::time::Instant::now();
        let previous = self.total - self.pending.len();
        let budget = Duration::from_millis(if self.total >= 600 { 65 } else { 40 });
        while let Some((vertices, material)) = self.pending.pop_front() {
            let definition = if material.texture_count == 1 {
                load_material(&material, vfs, &self.path, &mut self.lightmap_textures)
            } else {
                let directory = self.path.parent().unwrap_or_else(|| Path::new(""));
                let textures = material
                    .texture_names
                    .iter()
                    .map(|name| {
                        let path = directory.join(name.as_str().unwrap());
                        self.lightmap_textures.entry(path.clone()).or_insert_with(|| {
                            LightMapMaterialDef::load_texture(path.to_str().unwrap(), || {
                                let dds = path.with_extension("dds");
                                if dds == path {
                                    vfs.open(&path).ok()
                                } else {
                                    vfs.open(&dds).or_else(|_| vfs.open(&path)).ok()
                                }
                            })
                        }).clone()
                    })
                    .collect();
                MaterialDef::builder(ShaderProgram::TexturedLightmap)
                    .debug_name("lightmap_material")
                    .textures(textures)
                    .build()
                    .with_blend(pol_blend(&material))
                    .with_lightmap_params(self.lighting.intensity, self.lighting.ambient_floor)
            };
            let geometry = create_geometry(
                &vertices,
                &material.triangles,
                definition,
                material.texture_count == 1,
            );
            if !geometry.indices.is_empty() {
                for texture in geometry.material.textures() {
                    if self.uploaded_textures.insert(texture.cache_key().to_owned()) {
                        self.resident_bytes += texture.with_image(|image| {
                            image.map_or(0, |image| image.width().max(8) as usize * image.height().max(8) as usize * 4)
                        });
                    }
                }
                self.resident_bytes += 2 * (geometry.vertices.data().len() + geometry.indices.len() * 4);
                self.objects.push(factory.create_render_object(
                    geometry.vertices,
                    geometry.indices,
                    &geometry.material,
                    false,
                ));
            }
            if start.elapsed() >= budget {
                break;
            }
        }
        let completed = self.total - self.pending.len();
        if completed / 256 != previous / 256 || previous == 0 || self.pending.is_empty() {
            log::info!(
                "vita: ground {}: {completed}/{} materials",
                self.path.display(),
                self.total,
            );
        }
        if self.pending.is_empty() {
            log::info!(
                "vita: prepared ground {} in {:.1}s ({} unique lightmap/diffuse textures)",
                self.path.display(),
                self.started.elapsed().as_secs_f32(),
                self.lightmap_textures.len(),
            );
            1.
        } else {
            completed as f32 / self.total as f32
        }
    }

    pub fn finish(self, factory: &dyn ComponentFactory) -> (PreparedGround, bool) {
        // Cache one large parent map while visiting its rooms. This bound also
        // includes the CPU copies of the vertex and index buffers.
        let cacheable = self.total >= 600 && self.resident_bytes <= 48 * 1024 * 1024;
        log::info!("vita: ground residency estimate {:.1} MiB, cacheable={cacheable}", self.resident_bytes as f32 / 1048576.);
        (PreparedGround(Rc::new(factory.create_rendering_component(self.objects))), cacheable)
    }
}

// One static backdrop per field visit. The renderer owns immutable mesh data.
// Actors, scene transforms, camera, effects and command state are never reused.
#[derive(Default)]
pub(crate) struct BattleGround {
    cached: Option<(String, Rc<radiance::rendering::RenderingComponent>)>,
}

impl BattleGround {
    pub(crate) fn load(
        &mut self,
        factory: &dyn ComponentFactory,
        vfs: &MiniFs,
        path: &str,
    ) -> anyhow::Result<ComRc<IEntity>> {
        use radiance::comdef::IEntityExt;
        let entity = CoreEntity::create("battle-ground".into(), true);
        if let Some((key, rendering)) = &self.cached
            && key == path
        {
            entity.set_rendering_component(Some(rendering.clone()));
            log::info!("PAL3 battle ground reused {path}");
            return Ok(entity);
        }
        self.cached = None;
        let start = std::time::Instant::now();
        let (geometry, _) = load_pol_model(vfs, path)?;
        let mut objects = Vec::with_capacity(geometry.len());
        let mut bytes = 0usize;
        let mut textures = std::collections::HashSet::new();
        for mesh in geometry {
            if mesh.indices.is_empty() {
                continue;
            }
            for texture in mesh.material.textures() {
                if textures.insert(texture.cache_key().to_owned()) {
                    bytes += texture.with_image(|img| {
                        img.map_or(0, |i| {
                            i.width().max(8) as usize * i.height().max(8) as usize * 4
                        })
                    });
                }
            }
            bytes += 2 * (mesh.vertices.data().len() + mesh.indices.len() * 4);
            // Move the buffers rather than keeping a second CPU copy alive
            // on a static mesh component for the duration of combat.
            objects.push(factory.create_render_object(
                mesh.vertices,
                mesh.indices,
                &mesh.material,
                false,
            ));
        }
        let rendering = Rc::new(factory.create_rendering_component(objects));
        // Binhua's z20 uses about 10.4 MiB by the field renderer's estimate.
        // Keep only this visit's latest backdrop and evict it before the next load.
        if bytes <= 12 * 1024 * 1024 {
            self.cached = Some((path.to_owned(), rendering.clone()));
        }
        log::info!(
            "PAL3 battle ground {path} ms={} estimated_bytes={bytes} cached={}",
            start.elapsed().as_millis(),
            self.cached.is_some()
        );
        entity.set_rendering_component(Some(rendering));
        Ok(entity)
    }
}

pub(crate) fn load_battle_weapon(
    vfs: &MiniFs,
    model: &str,
    texture: &str,
) -> anyhow::Result<Vec<Geometry>> {
    let pol = read_pol(&mut BufReader::new(vfs.open(model)?))?;
    let (texture, reader) = open_texture(vfs, Path::new(texture))?;
    let material = Pal3ActorMaterialDef::create(texture.to_str().unwrap(), |_| Some(reader));
    let mut geometries = Vec::new();
    for mesh in &pol.meshes {
        for info in &mesh.material_info {
            anyhow::ensure!(
                info.texture_count == 1,
                "Unsupported battle weapon material"
            );
            let blend = if info.use_alpha == 0 {
                BlendMode::Opaque
            } else {
                BlendMode::AlphaTest
            };
            geometries.push(create_geometry(
                &mesh.vertices,
                &info.triangles,
                material.clone().with_blend(blend),
                true,
            ));
        }
    }
    anyhow::ensure!(!geometries.is_empty(), "Empty battle weapon model");
    Ok(geometries)
}

// A VFS open on a compressed CPK already reads and decompresses the file.
// Keep the reader used for DDS selection instead of probing then reopening.
fn open_texture(vfs: &MiniFs, path: &Path) -> std::io::Result<(PathBuf, mini_fs::File)> {
    let dds = path.with_extension("dds");
    match vfs.open(&dds) {
        Ok(file) => Ok((dds, file)),
        Err(_) if dds != path => Ok((path.to_owned(), vfs.open(path)?)),
        Err(e) => Err(e),
    }
}

fn load_material(
    material: &PolMaterialInfo,
    vfs: &MiniFs,
    path: &Path,
    lightmaps: &mut HashMap<PathBuf, Arc<TextureDef>>,
) -> MaterialDef {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    let blend = pol_blend(material);
    if material.texture_names.len() == 1 {
        let original = dir.join(material.texture_names[0].as_str().unwrap());
        let (key, reader) = open_texture(vfs, &original)
            .map(|(key, file)| (key, Some(file)))
            .unwrap_or((original, None));
        return Pal3GeomMaterialDef::create(key.to_str().unwrap(), |_| reader).with_blend(blend);
    }

    // Material order, channel order, UVs and alpha policy are unchanged.
    // The table lives only while building this model.
    let textures = material.texture_names.iter().map(|name| {
        let path = dir.join(name.as_str().unwrap());
        lightmaps.entry(path.clone()).or_insert_with(|| {
            let (key, reader) = open_texture(vfs, &path)
                .map(|(key, file)| (key, Some(file)))
                .unwrap_or((path, None));
            LightMapMaterialDef::load_texture(key.to_str().unwrap(), || reader)
        }).clone()
    }).collect();
    pol_lightmap_material(
        MaterialDef::builder(ShaderProgram::TexturedLightmap)
            .debug_name("lightmap_material")
            .textures(textures)
            .build(),
        blend,
    )
}

fn pol_blend(material: &PolMaterialInfo) -> BlendMode {
    if material.use_alpha == 0 {
        BlendMode::Opaque
    } else {
        BlendMode::AlphaTest
    }
}

const POL_INTENSITY: f32 = 1.333;

fn pol_lightmap_material(material: MaterialDef, blend: BlendMode) -> MaterialDef {
    // PAL3 uses a baked-light gain of about 2.0 and no ambient floor.
    material
        .with_blend(blend)
        .with_lightmap_params(POL_INTENSITY, 0.)
}

fn create_geometry(
    all_vertices: &[PolVertex],
    triangles: &[PolTriangle],
    material: MaterialDef,
    lit: bool,
) -> Geometry {
    let mut index_map = std::collections::HashMap::new();
    let mut reversed_index = vec![];
    let mut get_new_index = |index: u16| -> u32 {
        if index_map.contains_key(&index) {
            index_map[&index]
        } else {
            let new_index = reversed_index.len() as u32;
            reversed_index.push(index as usize);
            index_map.insert(index, new_index);
            new_index
        }
    };

    let mut indices: Vec<u32> = vec![];
    for t in triangles {
        indices.push(get_new_index(t.indices[0]));
        indices.push(get_new_index(t.indices[1]));
        indices.push(get_new_index(t.indices[2]));
    }

    let mut vertices = vec![];

    let mut texcoord1 = vec![];
    let mut texcoord2 = vec![];

    for i in 0..reversed_index.len() {
        let vert = &all_vertices[reversed_index[i]];
        let v = Vec3::new(vert.position.x, vert.position.y, vert.position.z);
        vertices.push(v);
        texcoord1.push(TexCoord::new(vert.tex_coord.u, vert.tex_coord.v));

        if let Some(texcoord) = &vert.tex_coord2 {
            texcoord2.push(TexCoord::new(texcoord.u, texcoord.v));
        }
    }

    let texcoords = if texcoord2.is_empty() {
        vec![texcoord1]
    } else {
        // PAL3 `.pol` 2-texture materials are stored as
        // `texture_names = [lightmap, diffuse]` (verified by the
        // `^L_*.bmp` lightmap-name prefix in scene archives), with
        // `vert.tex_coord` carrying the **lightmap** UV and
        // `vert.tex_coord2` carrying the **diffuse** UV. The
        // `lightmap_texture.frag` shader (since commit f2c083a
        // "Support bsp lightmap") expects the opposite convention —
        // primary UV (`fragTexCoord`) → diffuse, secondary UV
        // (`fragTexCoord2`) → lightmap atlas. We swap the channels
        // here so PAL3 conforms to the shared shader without forcing
        // a PAL3-specific shader variant. Single-texture materials
        // (no `tex_coord2`) are unaffected.
        vec![texcoord2, texcoord1]
    };

    // Dynamically-lit surfaces need per-vertex normals. Prefer the `.pol`'s
    // stored normals; fall back to smooth geometric normals when the mesh
    // omits them. Lightmapped surfaces stay normal-less (baked lighting).
    let normals = if lit {
        Some(build_normals(
            all_vertices,
            &reversed_index,
            &vertices,
            &indices,
        ))
    } else {
        None
    };

    Geometry::new(&vertices, normals.as_deref(), &texcoords, indices, material)
}

/// Build per-vertex normals (in the deduplicated `vertices` order) for a lit
/// POL surface. Uses the `.pol`'s stored vertex normals when present; otherwise
/// accumulates smooth geometric normals from the face winding.
fn build_normals(
    all_vertices: &[PolVertex],
    reversed_index: &[usize],
    vertices: &[Vec3],
    indices: &[u32],
) -> Vec<Vec3> {
    let has_stored = all_vertices
        .get(reversed_index.first().copied().unwrap_or(0))
        .map_or(false, |v| v.normal.is_some());

    if has_stored {
        return reversed_index
            .iter()
            .map(|&src| {
                all_vertices[src]
                    .normal
                    .as_ref()
                    .map(|n| normalize(Vec3::new(n.x, n.y, n.z)))
                    .unwrap_or_else(|| Vec3::new(0.0, 1.0, 0.0))
            })
            .collect();
    }

    let mut normals = vec![Vec3::new(0.0, 0.0, 0.0); vertices.len()];
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let e1 = sub(vertices[b], vertices[a]);
        let e2 = sub(vertices[c], vertices[a]);
        let fn_ = cross(e1, e2);
        for &idx in &[a, b, c] {
            normals[idx] = add(normals[idx], fn_);
        }
    }
    for n in normals.iter_mut() {
        *n = normalize(*n);
        if n.x == 0.0 && n.y == 0.0 && n.z == 0.0 {
            *n = Vec3::new(0.0, 1.0, 0.0);
        }
    }
    normals
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn normalize(v: Vec3) -> Vec3 {
    let len = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    if len > 1e-6 {
        Vec3::new(v.x / len, v.y / len, v.z / len)
    } else {
        Vec3::new(0.0, 0.0, 0.0)
    }
}
