use super::*;
use crate::openpal3::ui_atlas::{AtlasManifest, Pal3UiAtlas};
use radiance::rendering::{
    ComponentFactory, MaterialDef, RenderObjectHandle, RenderTarget, RenderingComponent, Texture,
    TextureDef, VertexBuffer, VideoPlayer,
};
use radiance_scripting::services::sprite::SpriteService;

mod preview;
pub(crate) use preview::capture;

struct Images(std::cell::Cell<usize>);
struct CpuTexture(u32, u32);
impl Texture for CpuTexture {
    fn width(&self) -> u32 {
        self.0
    }
    fn height(&self) -> u32 {
        self.1
    }
}
impl ComponentFactory for Images {
    fn create_imgui_texture(
        &self,
        pixels: &[u8],
        _: u32,
        w: u32,
        h: u32,
        _: Option<TextureId>,
    ) -> (Box<dyn Texture>, TextureId) {
        assert_eq!(pixels.len(), w as usize * h as usize * 4);
        self.0.set(self.0.get() + 1);
        preview::remember(self.0.get(), w, h, pixels);
        (Box::new(CpuTexture(w, h)), TextureId::from(self.0.get()))
    }
    fn remove_imgui_texture(&self, _: Option<TextureId>) {}
    fn create_texture(&self, _: &TextureDef) -> Box<dyn Texture> {
        unreachable!()
    }
    fn create_render_object(
        &self,
        _: VertexBuffer,
        _: Vec<u32>,
        _: &MaterialDef,
        _: bool,
    ) -> RenderObjectHandle {
        unreachable!()
    }
    fn create_rendering_component(&self, _: Vec<RenderObjectHandle>) -> RenderingComponent {
        unreachable!()
    }
    fn create_video_player(&self) -> Box<VideoPlayer> {
        unreachable!()
    }
    fn create_render_target(&self, _: u32, _: u32) -> Box<dyn RenderTarget> {
        unreachable!()
    }
}

pub(crate) fn install(assets: &AssetManager) {
    let cache = Rc::new(RefCell::new(ImguiTextureCache::new(Rc::new(Images(
        100.into(),
    )))));
    let service = SpriteService::create(assets.vfs_rc(), cache.clone());
    let kind = AtlasManifest::Tli;
    let data = assets
        .vfs()
        .read_to_end(Pal3UiAtlas::manifest_path(kind))
        .unwrap();
    assets.install_ui_art(cache, Pal3UiAtlas::create(service, &data, kind));
}

pub(crate) fn shipped() -> Rc<AssetManager> {
    let assets = Rc::new(AssetManager::new(
        Rc::new(crate::openpal3::scene::mechanism_tests::UnusedFactory),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ));
    install(&assets);
    assets
}
