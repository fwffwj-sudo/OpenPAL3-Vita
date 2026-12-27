use super::*;
use crate::openpal3::ui_atlas::{AtlasManifest, Pal3UiAtlas};
use radiance_scripting::services::sprite::SpriteService;

mod preview;
mod raster;
pub(crate) use raster::{raster, raster_vita};
pub(crate) use preview::{capture, capture_on};
use preview::Images;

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
    let atlas = Pal3UiAtlas::create_from_vfs(service, &data, kind, assets.vfs());
    assets.install_ui_art(cache, atlas);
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
