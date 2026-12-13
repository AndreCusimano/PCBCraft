use super::*;
use crate::mesh3d::model_paths::Loader;
use crate::model::footprint::ModelRef;
use crate::units::Nm;
use std::time::{Duration, SystemTime};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pcbcraft_libmodels_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A one-triangle STL; `n` changes its bytes (the x of the second vertex).
fn stl(n: u32) -> String {
    format!("solid a\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex {n} 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid a\n")
}

fn fp_with(path: &str) -> FootprintDef {
    FootprintDef {
        name: format!("FP {path}"),
        models: vec![ModelRef {
            path: path.into(),
            offset: [Nm::ZERO; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        }],
        ..Default::default()
    }
}

fn write_file(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn lib_at(dir: &Path) -> Library {
    Library::open(dir.to_path_buf(), true)
}

#[test]
fn collect_copies_rewrites_and_a_second_run_changes_nothing() {
    let dir = temp_dir("collect");
    let src = dir.join("ext");
    write_file(&src.join("Cube.stl"), &stl(2));
    let lib_dir = dir.join("PCBCraft");
    let mut lib = lib_at(&lib_dir);
    lib.footprints.push(fp_with(&src.join("Cube.stl").display().to_string()));
    let r = collect_library(&mut lib).unwrap();
    assert_eq!((r.copied, r.rewritten, r.reused), (1, 1, 0), "{r:?}");
    assert!(r.missing.is_empty());
    assert_eq!(lib.footprints[0].models[0].path, "${LIB}/3D Models/Cube.stl");
    assert_eq!(
        std::fs::read(lib_dir.join("3D Models").join("Cube.stl")).unwrap(),
        std::fs::read(src.join("Cube.stl")).unwrap()
    );
    // Saved with the library: a fresh open sees the new reference.
    assert_eq!(lib_at(&lib_dir).footprints[0].models[0].path, "${LIB}/3D Models/Cube.stl");
    // Idempotent: the second run copies and rewrites nothing.
    let again = collect_library(&mut lib).unwrap();
    assert_eq!((again.copied, again.rewritten, again.reused), (0, 0, 0), "{again:?}");
    assert_eq!(again.files, vec![lib_dir.join("3D Models").join("Cube.stl")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn name_collisions_get_a_suffix_and_identical_bytes_are_reused() {
    let dir = temp_dir("collide");
    let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
    write_file(&a.join("Part.stl"), &stl(2));
    write_file(&b.join("Part.stl"), &stl(3));
    write_file(&c.join("Part.stl"), &stl(2));
    let lib_dir = dir.join("PCBCraft");
    let mut lib = lib_at(&lib_dir);
    lib.footprints.push(fp_with(&a.join("Part.stl").display().to_string()));
    lib.footprints.push(fp_with(&b.join("Part.stl").display().to_string()));
    let r = collect_library(&mut lib).unwrap();
    assert_eq!((r.copied, r.rewritten), (2, 2), "{r:?}");
    assert_eq!(lib.footprints[0].models[0].path, "${LIB}/3D Models/Part.stl");
    assert_eq!(lib.footprints[1].models[0].path, "${LIB}/3D Models/Part-2.stl");
    let home = Home {
        root: &lib_dir,
        prefix: LIB_PREFIX,
    };
    let ctx = ModelContext {
        library_dir: Some(lib_dir.clone()),
        ..Default::default()
    };
    // A file with the bytes of the first copy is reused under its name: nothing is copied.
    let mut more = lib_at(&lib_dir);
    more.footprints.push(fp_with(&c.join("Part.stl").display().to_string()));
    let p = plan(&more.footprints, &home, &ctx);
    assert_eq!(
        p.copies,
        vec![Copy {
            from: c.join("Part.stl"),
            name: "Part.stl".into(),
            identical: true
        }]
    );
    // A file with the bytes of the second copy is reused under Part-2.stl.
    let mut other = lib_at(&lib_dir);
    other.footprints.push(fp_with(&b.join("Part.stl").display().to_string()));
    let p2 = plan(&other.footprints, &home, &ctx);
    assert_eq!(
        p2.copies,
        vec![Copy {
            from: b.join("Part.stl"),
            name: "Part-2.stl".into(),
            identical: true
        }]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_source_is_reported_and_its_path_is_kept() {
    let dir = temp_dir("missing");
    let lib_dir = dir.join("PCBCraft");
    let mut lib = lib_at(&lib_dir);
    let gone = dir.join("nowhere").join("Gone.stp").display().to_string();
    lib.footprints.push(fp_with(&gone));
    let r = collect_library(&mut lib).unwrap();
    assert_eq!((r.copied, r.rewritten), (0, 0));
    assert_eq!(r.missing.len(), 1, "{r:?}");
    assert!(r.missing[0].contains("Gone.stp"));
    assert_eq!(lib.footprints[0].models[0].path, gone);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_copy_brings_the_model_and_its_sidecar_and_keeps_the_meshes() {
    let dir = temp_dir("projcopy");
    let lib_dir = dir.join("PCBCraft");
    write_file(&lib_dir.join("3D Models").join("Cube.stl"), &stl(2));
    // The library model has its sidecar already.
    assert_eq!(prebuild(&[lib_dir.join("3D Models").join("Cube.stl")]), 1);
    assert!(sidecar::path_of(&lib_dir.join("3D Models").join("Cube.stl")).is_file());
    let project = dir.join("Project");
    std::fs::create_dir_all(&project).unwrap();
    let mut fps = vec![fp_with("${LIB}/3D Models/Cube.stl")];
    let r = localize_project(&mut fps, &project, Some(&lib_dir)).unwrap();
    assert_eq!((r.copied, r.rewritten), (1, 1), "{r:?}");
    assert_eq!(fps[0].models[0].path, "${KIPRJMOD}/Libs/3D Models/Cube.stl");
    let copy = project.join("Libs").join("3D Models").join("Cube.stl");
    assert!(copy.is_file());
    assert!(sidecar::path_of(&copy).is_file(), "the sidecar comes along");
    // The copy has a new modification time; its sidecar still matches (by hash): no tessellation.
    let f = std::fs::File::options().write(true).open(&copy).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(90)).unwrap();
    drop(f);
    let fresh = Loader::new(None);
    assert_eq!(fresh.blocking_in(&copy, true).unwrap()[0].triangle_count(), 1);
    assert_eq!(fresh.builds(), 0, "served from the copied sidecar");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sidecar_is_written_on_the_first_load_and_used_on_the_second() {
    let dir = temp_dir("sidecar");
    let model = dir.join("3D Models").join("S.stl");
    write_file(&model, &stl(2));
    let first = Loader::new(None);
    assert_eq!(first.blocking_in(&model, true).unwrap()[0].triangle_count(), 1);
    assert_eq!(first.builds(), 1, "the first load tessellates");
    assert!(sidecar::path_of(&model).is_file(), "the sidecar is written next to the model");
    let second = Loader::new(None);
    assert_eq!(second.blocking_in(&model, true).unwrap()[0].triangle_count(), 1);
    assert_eq!(second.builds(), 0, "the second load reads the sidecar");
    // Outside a library no sidecar is written (the OS cache is used instead).
    let outside = dir.join("outside.stl");
    write_file(&outside, &stl(2));
    let _ = Loader::new(None).blocking(&outside).unwrap();
    assert!(!sidecar::path_of(&outside).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stale_sidecar_is_rebuilt_when_the_model_changes() {
    let dir = temp_dir("stale");
    let model = dir.join("3D Models").join("T.stl");
    write_file(&model, &stl(2));
    assert_eq!(prebuild(std::slice::from_ref(&model)), 1);
    // New content, new time: the sidecar does not match and is rebuilt.
    write_file(&model, &stl(5));
    let f = std::fs::File::options().write(true).open(&model).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(120)).unwrap();
    drop(f);
    let l = Loader::new(None);
    let meshes = l.blocking_in(&model, true).unwrap();
    assert_eq!(meshes[0].positions[1][0], 5.0, "the new geometry");
    assert_eq!(l.builds(), 1, "rebuilt");
    let next = Loader::new(None);
    next.blocking_in(&model, true).unwrap();
    assert_eq!(next.builds(), 0, "the rebuilt sidecar is used");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_board_copy_of_a_library_footprint_keeps_its_models_resolvable() {
    use crate::mesh3d::build;
    use crate::model::{Footprint, Pcb};
    let dir = temp_dir("anchor");
    let lib_dir = dir.join("PCBCraft");
    write_file(&lib_dir.join("3D Models").join("Cube.stl"), &stl(2));
    // The library's copy names its model through ${LIB}; the board's copy is anchored on import.
    let mut copy = fp_with("${LIB}/3D Models/Cube.stl");
    assert_eq!(anchor_lib_refs(&mut copy, &lib_dir), 1);
    assert_eq!(copy.models[0].path, format!("{}/3D Models/Cube.stl", lib_dir.display()));
    assert_eq!(anchor_lib_refs(&mut copy, &lib_dir), 0, "a second anchor changes nothing");
    // The board's 3D draws the model with no library folder in its context.
    let mut pcb = Pcb::default();
    pcb.fp_defs.insert(copy.name.clone(), copy.clone());
    let fp = Footprint {
        pad_connect: vec![],
        pad_classes: vec![],
        uid: 1,
        footprint: copy.name.clone(),
        designator: "U1".into(),
        comment: String::new(),
        pos: [crate::units::Nm::ZERO; 2],
        rot_deg: 0.0,
        bottom: false,
        component: String::new(),
        locked: false,
        pad_nets: vec![],
        sch_uid: 0,
        designator_style: None,
        designator_offset: None,
        designator_rot: 0.0,
        show_designator: None,
        hide_comment: false,
    };
    let (meshes, _) = build::footprint_meshes_with(&pcb, &fp, &ModelContext::default());
    assert!(!meshes.is_empty(), "the anchored model draws on the board");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn relative_references_resolve_against_the_library_and_the_project() {
    let dir = temp_dir("resolve");
    let lib_dir = dir.join("PCBCraft");
    let project = dir.join("Project");
    write_file(&lib_dir.join("3D Models").join("Cube.stl"), &stl(2));
    write_file(&project.join("Libs").join("3D Models").join("Pcb.stl"), &stl(2));
    let ctx = ModelContext {
        library_dir: Some(lib_dir.clone()),
        project_dir: Some(project.clone()),
        ..Default::default()
    };
    assert_eq!(
        model_paths::resolve("${LIB}/3D Models/Cube.stl", &ctx).unwrap().file,
        lib_dir.join("3D Models").join("Cube.stl")
    );
    assert_eq!(
        model_paths::resolve("3D Models/Cube.stl", &ctx).unwrap().file,
        lib_dir.join("3D Models").join("Cube.stl")
    );
    assert_eq!(
        model_paths::resolve("${KIPRJMOD}/Libs/3D Models/Pcb.stl", &ctx).unwrap().file,
        project.join("Libs").join("3D Models").join("Pcb.stl")
    );
    // Without a library folder, ${LIB} is unknown.
    assert!(model_paths::resolve("${LIB}/3D Models/Cube.stl", &ModelContext::default()).is_err());
    // Only models inside a library or a project's Libs folder are sidecar models.
    assert!(model_paths::is_library_model(&lib_dir.join("3D Models").join("Cube.stl"), &ctx));
    assert!(model_paths::is_library_model(&project.join("Libs").join("3D Models").join("Pcb.stl"), &ctx));
    assert!(!model_paths::is_library_model(&dir.join("elsewhere.stl"), &ctx));
    let _ = std::fs::remove_dir_all(&dir);
}
