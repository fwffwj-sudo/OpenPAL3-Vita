use super::*;
use crate::openpal3::loaders::sce_loader::sce_load_from_file;
use mini_fs::StoreExt;

impl SceVm {
    // Execute just the decoded teaching commands through the real VM waits.
    // Keep story branches and dialogue out of the controlled checkpoint.
    pub(crate) fn queue_shipped_lessons(&mut self) {
        let assets = self.state.asset_mgr().clone();
        let vfs = assets.vfs();
        let mut paths = vec![
            "/basedata/basedata/init.sce".to_owned(),
            "/basedata/basedata/TestLyp.sce".to_owned(),
            "/basedata/basedata/ui/BigMap/BigMap.sce".to_owned(),
            "/basedata/basedata/SubGame/HockShop/Data/InvestHS.sce".to_owned(),
            "/scene/Q17/Q17/Q17.sce".to_owned(),
        ];
        for entry in vfs.entries("/scene").unwrap().flatten() {
            let dir = format!("/scene/{}", entry.name.to_string_lossy());
            let Ok(files) = vfs.entries(&dir) else { continue };
            for file in files.flatten() {
                let name = file.name.to_string_lossy();
                if name.to_ascii_lowercase().ends_with(".sce") {
                    paths.push(format!("{dir}/{name}"));
                }
            }
        }
        assert_eq!(paths.len(), 48);
        paths.sort();
        let mut hits = Vec::new();
        let mut commands = Vec::new();
        for path in paths {
            assert!(vfs.open(&path).is_ok(), "{path}");
            let script = Rc::new(sce_load_from_file(vfs, &path));
            for (&pid, proc) in &script.procs {
                let mut ctx = SceProcContext::new_from_id(script.clone(), pid);
                while !ctx.proc_completed() {
                    let pc = ctx.program_counter;
                    let op = u16::from_le_bytes(proc.inst[pc..pc+2].try_into().unwrap());
                    let command = ctx.next_for_execution().unwrap();
                    if matches!(op, 51 | 111) {
                        let word = |at| i32::from_le_bytes(proc.inst[at..at+4].try_into().unwrap());
                        let role = if op == 51 { word(pc+8) } else { -1 };
                        assert_eq!(ctx.program_counter - pc, if op == 51 { 12 } else { 8 });
                        let name = path.rsplit('/').next().unwrap().to_ascii_uppercase();
                        hits.push((name, pid, pc, role, word(pc+4)));
                        commands.push(command);
                    }
                }
            }
        }
        hits.sort();
        let expected = [
            ("M10", 1005, 2181, 0, 4101),
            ("M22", 1008, 7809, 0, 4106),
            ("Q01", 1806, 2126, 0, 4103),
            ("Q01", 1808, 2863, -1, 6204),
            ("Q03", 441, 3183, -1, 6223),
            ("Q05", 1302, 2280, -1, 6230),
            ("Q06", 1204, 310, 1, 4201),
            ("Q06", 1208, 1784, -1, 6202),
            ("Q06", 1250, 1449, 0, 4104),
            ("Q08", 117, 2879, -1, 6224),
            ("Q10", 1301, 960, -1, 6208),
            ("Q11", 1302, 4300, 2, 4305),
            ("Q12", 107, 2593, -1, 6210),
            ("Q13", 103, 3048, 3, 4402),
            ("Q14", 1301, 1496, -1, 6206),
        ].map(|(name, pid, pc, role, id)| (format!("{name}.SCE"), pid, pc, role, id));
        assert_eq!(hits, expected);
        self.state.context.task_mut().waits.extend(commands);
    }
}
