//! Labeling > Lock and pictures of the live map at a size of their own (#5115): they draw with the
//! lock the map has and take none.

use super::*;

/// [`world`] with labels on Cities and Lock on, no lock taken yet.
fn locked() -> Session {
    let mut s = world();
    s.run("labels.enable", &json!({"layer": "Cities", "on": true})).unwrap();
    s.run("labels.lock", &json!({"on": true})).unwrap();
    assert!(s.map().label_lock.is_none());
    s
}

#[test]
fn a_sized_picture_takes_no_lock() {
    for (width, height) in [(Some(200.0), Some(150.0)), (Some(200.0), None), (None, Some(150.0))] {
        let mut s = locked();
        crate::cmd::share::map_png(&mut s, width, height, None).unwrap();
        assert!(s.map().label_lock.is_none(), "{width:?} x {height:?} took the lock");
        assert!(s.map().label_lock_line_anchors.is_empty());
    }
}

#[test]
fn a_sized_picture_keeps_the_lock_held() {
    let mut s = locked();
    let id = s.map().layer_by_name("Cities").unwrap().id;
    let key = (id, 0, 0, 0);
    s.map_mut().label_lock = Some(vec![(key, rustgis_map::LockedPlace::default())]);
    s.map_mut().label_lock_line_anchors.insert(key, rustgis_geom::Coord::new(1.0, 2.0));
    let (lock, anchors) = (s.map().label_lock.clone(), s.map().label_lock_line_anchors.clone());
    crate::cmd::share::map_png(&mut s, Some(200.0), Some(150.0), None).unwrap();
    assert_eq!((&s.map().label_lock, &s.map().label_lock_line_anchors), (&lock, &anchors));
}

#[test]
fn a_sized_picture_that_fails_takes_no_lock() {
    let mut s = locked();
    // Cancelled, so refused once drawn.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let drawn = {
        let _cancelled = rustgis_data::progress::also_stop_when(stop);
        crate::cmd::share::map_png(&mut s, Some(200.0), Some(150.0), None)
    };
    assert!(drawn.is_err(), "the cancelled picture was made");
    assert!(s.map().label_lock.is_none(), "a picture that failed took the lock");
}

/// The view's own picture still takes it: it is what the user sees.
#[test]
fn a_picture_of_the_view_takes_the_lock() {
    let mut s = locked();
    crate::cmd::share::map_png(&mut s, None, None, None).unwrap();
    assert!(s.map().label_lock.is_some());
}

/// Nor does a time animation, drawn on the live map a frame at a time.
#[test]
fn a_time_animation_takes_no_lock() {
    let mut s = locked();
    s.run("time.set", &json!({"dates": ["2001-01-01", "2001-02-01"], "date": "2001-01-01"})).unwrap();
    let dir = std::env::temp_dir().join(format!("rustgis-lock-animation-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let zip = dir.join("time.zip");
    s.run("time.export", &json!({"path": zip, "width": 200, "height": 150})).unwrap();
    assert!(zip.exists());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(s.map().label_lock.is_none(), "the animation took the lock");
    assert!(s.map().label_lock_line_anchors.is_empty());
}

fn export(s: &mut Session, path: &std::path::Path) {
    s.run("share.exportMap", &json!({"path": path})).unwrap();
    assert!(path.exists());
}

/// With no live view, the first export's lock is the one later exports draw with.
#[test]
fn exports_without_a_live_view_keep_the_first_ones_labels() {
    for name in ["map.png", "map.tif"] {
        let mut s = locked();
        let dir = scratch(line!());
        export(&mut s, &dir.join(name));
        let first = (s.map().label_lock.clone(), s.map().label_lock_line_anchors.clone());
        assert!(first.0.as_ref().is_some_and(|l| !l.is_empty()), "{name}: no lock kept");
        s.run("map.zoomOut", &json!({})).unwrap();
        export(&mut s, &dir.join(format!("again-{name}")));
        assert_eq!((s.map().label_lock.clone(), s.map().label_lock_line_anchors.clone()), first, "{name}");
    }
}

#[test]
fn an_export_with_a_live_view_leaves_its_lock_alone() {
    let mut s = locked();
    s.live_view = true;
    let dir = scratch(line!());
    export(&mut s, &dir.join("map.png"));
    assert!(s.map().label_lock.is_none() && s.map().label_lock_line_anchors.is_empty());
}

/// An export written on a worker keeps its lock only if nothing changed while it was drawn.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_export_the_map_changed_under_keeps_no_lock() {
    use crate::cmd::exports::{export_land, export_start};
    let dir = scratch(line!());
    for changed in [false, true] {
        let mut s = locked();
        let path = dir.join(format!("map-{changed}.png"));
        let run = export_start(&mut s, "share.exportMap", &json!({"path": path})).unwrap();
        let (started, control) = (run.started(), std::sync::Arc::new(rustgis_analysis::control::Control::new()));
        let done = run.run(&control);
        if changed {
            s.run("map.zoomOut", &json!({})).unwrap();
        }
        export_land(&mut s, started, done).unwrap();
        assert_eq!(s.map().label_lock.is_some(), !changed, "changed: {changed}");
    }
}

/// A failed first headless locked export still reports its error and keeps no lock.
#[test]
fn a_failed_headless_locked_export_keeps_no_lock() {
    let dir = scratch(line!());
    let blocker = dir.join("not-a-folder");
    std::fs::write(&blocker, b"x").unwrap();
    for name in ["map.png", "map.tif"] {
        let mut s = locked();
        let path = blocker.join(name);
        let res = s.run("share.exportMap", &json!({"path": path}));
        assert!(res.is_err(), "{name}: write under a file succeeded");
        assert!(s.map().label_lock.is_none(), "{name}: a failed export kept a lock");
        assert!(s.map().label_lock_line_anchors.is_empty(), "{name}: a failed export kept anchors");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder of its own for one test's files.
fn scratch(test: u32) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rustgis-lock-export-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
