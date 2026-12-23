use super::*;
use crate::openpal3::{
    combat::{
        lifecycle::StoryBattleLifecycle,
        setup::{BattleSetup, generate_ordinary_enemy_slots},
    },
    comdef::IScnSceneComponent,
    scene::mechanism_tests::UnusedFactory,
};

#[test]
#[ignore = "requires PAL3_ASSET_PATH for real encounter models, SCN and NAV"]
fn shipped_encounter_contact_uses_active_scene_order_then_draws_the_palette_once() {
    let assets = Rc::new(AssetManager::new(
        Rc::new(UnusedFactory),
        Rc::new(packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").unwrap(),
            None,
        )),
    ));
    let root = assets.load_scn("m01", "1");
    let component = root.get_component(IScnSceneComponent::uuid()).unwrap();
    component.on_loading();
    let component = component.query_interface::<IScnSceneComponent>().unwrap();
    let scene = component.inner::<ScnScene>();
    let roles: Vec<_> = scene
        .scn_file
        .roles
        .iter()
        .filter(|r| r.encounter_palette().is_some())
        .collect();
    assert!(roles.len() >= 2, "M01/1 field enemies {}", roles.len());
    let data = assets.stats_data();
    let leader = scene.get_role_entity(0).unwrap();
    let active = |entity: &ComRc<IEntity>, enabled: bool| {
        RoleController::get_role_controller(entity.clone())
            .unwrap()
            .inner::<RoleController>()
            .set_active(enabled);
    };
    active(&leader, true);
    // 0x407371..0x4073d1, controlled M01/1 samples from the original NAV.
    // A narrow negative offset truncates to cell zero; outside selects key 2.
    let minimum = scene.nav_min_coord(0);
    let config = crate::openpal3::combat::arena::ArenaConfig::load(&assets).unwrap();
    for (x, z, key, arena, element) in [
        (192.5, 36.5, 2, "z01", 4),
        (244.5, 2.5, 7, "z08", 2),
        (40.5, 64.5, 9, "z10", 2),
        (222.5, 229.5, 10, "z04a", 0),
        (-0.5, 0.5, 0, "z08", 2),
        (-1.0, 0.5, 2, "z01", 4),
        (261.0, 10.0, 2, "z01", 4),
    ] {
        let position = Vec3::new(minimum.x + x * 12., 0., minimum.z + z * 12.);
        leader.transform().borrow_mut().set_position(&position);
        let actual = scene.battle_terrain(0).unwrap();
        assert_eq!(actual, key);
        let selection = config
            .select(scene.name(), scene.sub_name(), actual)
            .unwrap();
        assert_eq!(
            (selection.name.as_str(), selection.element),
            (arena, element)
        );
    }
    let mut actors = Vec::new();
    for (i, r) in roles.iter().enumerate() {
        let e = scene.get_role_entity(i32::from(r.index)).unwrap();
        assert_eq!(e.visible(), r.flag_0x54 as u8 != 0);
        let ctrl = RoleController::get_role_controller(e.clone()).unwrap();
        let body = scene
            .encounter_body(&e, ctrl.inner::<RoleController>())
            .unwrap();
        let expected = contact::map_forward(r.facing);
        assert_eq!(body.forward, expected);
        assert!(body.radius > 0.);
        active(&e, i < 2);
        actors.push(e);
    }
    // Both actors overlap. The first record wins even though the
    // second one is closer. Keep their real model bounds and NAV layer.
    let pos = actors[0].transform().borrow().position();
    let leader_control = RoleController::get_role_controller(leader.clone()).unwrap();
    leader_control
        .inner::<RoleController>()
        .set_nav_layer(roles[0].nav_layer as usize);
    let mut spot = pos;
    spot.x += 1.;
    leader.transform().borrow_mut().set_position(&spot);
    actors[1].transform().borrow_mut().set_position(&spot);
    RoleController::get_role_controller(actors[1].clone())
        .unwrap()
        .inner::<RoleController>()
        .set_nav_layer(roles[0].nav_layer as usize);
    let mut crt = CombatRng::new(6);
    let mut items = EncounterItems::default();
    items.activate(6402);
    let (id, formation, candidate) = scene.step_encounters(&leader, items, &mut crt, 0.).unwrap();
    let (count, palette) = roles[0].encounter_palette().unwrap();
    let mut expected = 6;
    if Profile::from_role(data.combat_role(palette[0]).unwrap().pursuit).roam_speed > 0. {
        generate_ordinary_enemy_slots(3, [1, 0, 0], &mut expected).unwrap();
    }
    let lineup = generate_ordinary_enemy_slots(count, palette, &mut expected).unwrap();
    assert_eq!(
        (id, formation, candidate),
        (
            roles[0].index,
            lineup.map(|v| v.unwrap_or(0) as i32),
            Opening::Normal
        )
    );
    let draws = crt.draws();
    assert!(
        scene
            .step_encounters(&leader, items, &mut crt, 0.)
            .is_none()
    );
    assert_eq!(crt.draws() - draws, draws - u32::from(count));
    assert_eq!(scene.enemy_counts().len(), 2);
    scene.mark_escaped_encounter(id);
    assert!(!actors[0].visible());
    items.activate(6403);
    items.activate(6405);
    items.activate(6406);
    let (id, formation, candidate) = scene.step_encounters(&leader, items, &mut crt, 0.).unwrap();
    assert_eq!(id, roles[1].index);
    assert!(formation.iter().all(|&id| id != 0));
    assert_eq!(scene.enemy_counts()[0].1, roles[1].path_mode as u8);
    let mut entry = StoryBattleLifecycle::default();
    entry
        .request_encounter(id, formation, true, candidate)
        .unwrap();
    let save = PersistentState::new(String::new());
    let setup = BattleSetup::for_request(
        save.party(),
        save.stats(),
        &data,
        entry.current().unwrap(),
        CombatRng::new(1),
        0,
        items,
    )
    .unwrap();
    assert_eq!(setup.battle.actor(0).unwrap().experience_bonus_percent, 20.);
    assert!(setup.battle.rng().draws() >= 200);
    eprintln!(
        "M01/1 {} enemies, first {:?}, second {:?}, flags {:?}",
        roles.len(),
        lineup,
        formation,
        items
    );
    scene.clear_defeated_encounter(id);
    assert!(!actors[1].visible());
    assert!(
        scene
            .step_encounters(&leader, items, &mut crt, 0.)
            .is_none()
    );
}

#[test]
fn native_field_route_layer_handoff_requires_a_nearby_paired_trigger() {
    let floor = |base| NavMap {
        layer_triggers: Some(
            (0..8)
                .map(|idx| {
                    let (a, b) = if idx == 2 { (base, base + 2) } else { (0, 0) };
                    NavLayerTrigger {
                        nav_coord_min: (a, a),
                        nav_coord_max: (b, b),
                    }
                })
                .collect(),
        ),
        min_coord: Vec3::new(0., 0., 0.),
        max_coord: Vec3::new(192., 0., 192.),
        width: 16,
        height: 16,
        map: vec![
            vec![
                NavMapPoint {
                    height: 8.,
                    distance_to_border: 6
                };
                16
            ];
            16
        ],
    };
    let (a, b) = (floor(5), floor(9));
    let step = |x, z| {
        chase_layer(
            &a,
            &b,
            ContactBody {
                position: [x, 0., z],
                forward: [1., 0., 0.],
                radius: 10.,
                ground: 0.,
            },
            None,
        )
    };
    assert!(step(18., 30.).is_none());
    assert!(matches!(
        step(30., 30.),
        Some(LayerStep::Approach(pursuit::Passage::Seek(
            2,
            [78., 0., 78.]
        )))
    ));
    let Some(LayerStep::Enter(next)) = step(78., 78.) else {
        panic!("expected crossing")
    };
    assert_eq!([next.x, next.y, next.z], [126., 8., 126.]);
}
