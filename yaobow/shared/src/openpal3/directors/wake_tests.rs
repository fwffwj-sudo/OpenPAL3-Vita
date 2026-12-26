//! Manual wake diagnostics. A fault here has already escaped archive recovery.
//! Without PAL3_WAKE_PROBE the test only exercises the healthy fixtures.
use super::*;
use mini_fs::{Entries, MiniFs, Store};
use std::{cell::Cell, io, path::Path};

struct FaultFs {
    inner: Rc<MiniFs>,
    path: &'static str,
    skip: usize,
    limit: usize,
    hits: Rc<Cell<usize>>,
}

impl Store for FaultFs {
    type File = mini_fs::File;

    fn open_path(&self, path: &Path) -> io::Result<Self::File> {
        let name = path
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if self.limit > 0 && name.trim_start_matches('/').starts_with(self.path) {
            let n = self.hits.get() + 1;
            self.hits.set(n);
            if n > self.skip && n - self.skip <= self.limit {
                eprintln!("wake fault #{n} {name}");
                return Err(io::ErrorKind::NotConnected.into());
            }
        }
        self.inner.open_path(&Path::new("/").join(path))
    }

    fn entries_path(&self, path: &Path) -> io::Result<Entries<'_>> {
        self.inner.entries_path(&Path::new("/").join(path))
    }
}

fn load_field(assets: &Rc<AssetManager>) -> Vec<String> {
    use radiance::comdef::ISceneExt;

    let manager: ComRc<ISceneManager> = ComRc::from_object(DefaultSceneManager::new());
    manager.push_scene(assets.try_load_scn("Q01", "y", true).unwrap());
    let component = manager.scn_scene().unwrap();
    let scene = component.inner::<ScnScene>();
    for _ in 0..500 {
        if scene.advance_loading() >= 1.0 {
            let player = scene.get_role_entity(0).is_some();
            let ground = scene.get_root_object(i32::from(u16::MAX)).is_some();
            let roles = scene.role_entities().len();
            eprintln!("wake field complete player={player} ground={ground} roles={roles}");
            let mut names: Vec<_> = manager
                .scene()
                .unwrap()
                .root_entities()
                .into_iter()
                .map(|entity| entity.name())
                .collect();
            names.sort();
            manager.unload_all_scenes();
            return names;
        }
    }
    panic!("Q01/y did not finish loading");
}

fn director(assets: &Rc<AssetManager>, ui: &Rc<UiManager>, new_game: bool) -> bool {
    let slot = TestSlot::new();
    let audio = Rc::new(MatchingAudio {
        wav: Default::default(),
        plays: Default::default(),
    });
    let input = Rc::new(RefCell::new(IdleInput));
    let manager = ComRc::from_object(DefaultSceneManager::new());
    if new_game {
        let _director = AdventureDirector::new(
            slot.app(),
            assets.clone(),
            audio,
            input,
            ui.clone(),
            manager,
            None,
            ComRc::from_object(Dialog),
            ComRc::from_object(Hud::default()),
        );
        return true;
    }

    let mut seed = PersistentState::new(slot.app().into());
    seed.set_scene_name("Q01".into(), "yn10a".into());
    seed.stats_mut().fill_all_resources(&assets.stats_data());
    seed.add_money(281);
    seed.try_save(1).unwrap();
    let loaded = AdventureDirector::load(
        slot.app(),
        assets.clone(),
        audio,
        input,
        ui.clone(),
        manager,
        None,
        1,
        ComRc::from_object(Dialog),
        ComRc::from_object(Hud::default()),
    )
    .is_some();
    let disk = PersistentState::try_load(slot.app(), 1).unwrap();
    assert_eq!(disk.sub_scene_name().as_deref(), Some("yn10a"));
    assert_eq!(disk.money(), 281);
    eprintln!("wake slot director={loaded} persisted=yn10a/281");
    loaded
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and a desktop ImGui context"]
fn shipped_wake_resource_probe() {
    let probe = std::env::var("PAL3_WAKE_PROBE").unwrap_or_else(|_| "control".into());
    let case = probe.as_str();
    let (path, skip, limit) = match case {
        "control" => ("", 0, 0),
        "slot-scn" => ("scene/q01/yn10a.scn", 0, 1),
        "slot-sce" => ("scene/q01/q01.sce", 0, 1),
        "slot-music" => ("basedata/basedata/datascript/music.txt", 0, 1),
        "exp" => ("basedata/basedata/datascript/combat.ini", 0, 1),
        "init" => ("basedata/basedata/init.sce", 0, 1),
        "stats" => ("basedata/basedata/cbdata/pal3_softstar.gdb", 0, 1),
        "cvd-first" => ("basedata/basedata/object/wq01.cvd", 0, 1),
        "cvd-second" => ("basedata/basedata/object/wq01.cvd", 1, 1),
        "scene-cvd" => ("scene/q01/y/_yn09.cvd", 0, 1),
        "scene-pol" => ("scene/q01/y/_yn15b.pol", 0, 1),
        "pol-second" => ("scene/q01/y/_yn15b.pol", 1, 1),
        "player-once" => ("basedata/basedata/role/101/c01.mv3", 0, 1),
        "player-burst" => ("basedata/basedata/role/101/", 0, 6),
        "npc" => ("basedata/basedata/role/270/", 0, 6),
        "ground" => ("scene/q01/y/y.pol", 0, 1),
        _ => panic!("unknown PAL3_WAKE_PROBE {case}"),
    };
    with_scene_assets(|base, ui| {
        let hits = Rc::new(Cell::new(0));
        let fs = MiniFs::new(false).mount(
            "/",
            FaultFs {
                inner: base.vfs_rc(),
                path,
                skip,
                limit,
                hits: hits.clone(),
            },
        );
        let assets = Rc::new(AssetManager::new(Rc::new(UnusedFactory), Rc::new(fs)));
        match case {
            "control" => {
                assert!(director(&assets, ui, true));
                assert!(director(&assets, ui, false));
                let names = load_field(&assets);
                assert!(names.iter().any(|name| name == "ROLE_0"));
                assert!(names.iter().any(|name| name == "OBJECT_65535"));
            }
            "slot-sce" | "slot-scn" | "slot-music" => {
                // Refusing to load while offline is a valid outcome.
                director(&assets, ui, false);
            }
            "init" | "stats" | "exp" => {
                director(&assets, ui, true);
            }
            _ => {
                // Use the same installation as the oracle. Loading progress
                // can reach 100% even if an object silently disappeared.
                let expected = load_field(base);
                let actual = load_field(&assets);
                let missing: Vec<_> = expected
                    .iter()
                    .filter(|name| !actual.contains(name))
                    .collect();
                assert!(
                    actual == expected,
                    "Q01/y root entities changed, missing {missing:?}"
                );
            }
        }
        assert!(
            hits.get() >= skip + limit,
            "{case} did not exercise the requested fault"
        );
    });
}
