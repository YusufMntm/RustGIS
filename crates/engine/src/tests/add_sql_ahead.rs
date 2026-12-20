//! Tests for `layer.addSql` read-ahead preparation, cancellation, and task/script orchestration (#4846).
#![cfg(not(target_arch = "wasm32"))]

use rustgis_analysis::control::Control;
use serde_json::json;

use crate::cmd::reads::{read_ahead, read_land};
use crate::{Project, Session};

const SAMPLE_SQL: &str = "SELECT ST_Point(1, 2) AS geom, 1 AS id";
const OTHER_SQL: &str = "SELECT ST_Point(9, 8) AS geom, 2 AS id";

/// `layer.addSql` declares a read-ahead worker for direct queries, leaves `"ran"` (SQL pane)
/// inline, and stops cleanly on Cancel before launching DuckDB (#4846).
#[test]
fn add_sql_read_ahead_prepares_and_stops_on_cancel() {
    let mut s = Session::new(Project::default());
    let params = json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false});
    let ahead = read_ahead(&mut s, "layer.addSql", &params).unwrap();
    assert!(ahead.reads(), "layer.addSql without ran must prepare background work");

    let control = Control::cancelled_once_started();
    let err = ahead.run(&control).err().expect("cancelled layer.addSql must fail");
    assert!(err.contains("cancelled"), "{err}");
    assert!(control.looked() > 0, "layer.addSql must check Cancel");
    assert!(s.map().layers.is_empty(), "cancelled layer.addSql must not mutate map");

    // SQL pane results (`ran`) already ran off the frame: `read_ahead` must keep them inline.
    let ran_params = json!({"sql": SAMPLE_SQL, "name": "SqlPts", "ran": 1});
    let ran_ahead = read_ahead(&mut s, "layer.addSql", &ran_params).unwrap();
    assert!(!ran_ahead.reads(), "layer.addSql with ran must stay on the SQL pane path");
}

/// Tasks (`task.run`) and scripts (`script.run`) containing `layer.addSql` prepare off the
/// window thread, stop cleanly on Cancel, and land the same layer as running `layer.addSql`
/// directly in step order inside a single Undo group (#4846).
#[test]
fn add_sql_in_task_and_script_prepares_and_lands_in_step_order() {
    // 1. Task with `layer.addSql` followed by `layer.rename` (and preceded by a non-file step).
    let mut s = Session::new(Project::default());
    s.run(
        "task.new",
        &json!({
            "name": "SqlTask",
            "steps": [
                {"title": "Seed", "command": "layer.template", "params": {"template": "points", "name": "Seed"}},
                {"title": "Query", "command": "layer.addSql", "params": {"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false}},
                {"title": "Rename", "command": "layer.rename", "params": {"layer": "SqlPts", "name": "RenamedSql"}}
            ]
        }),
    )
    .unwrap();
    let task_params = json!({"task": "SqlTask"});
    let ahead = read_ahead(&mut s, "task.run", &task_params).unwrap();
    assert!(ahead.reads(), "task.run containing layer.addSql must prepare background work");
    let control = Control::cancelled_once_started();
    let err = ahead.run(&control).err().expect("cancelled task.run must fail");
    assert!(err.contains("cancelled"), "{err}");
    assert!(control.looked() > 0, "task.run must check Cancel");
    assert!(s.map().layers.is_empty(), "cancelled task must not change layers");

    // Single-step task run of the `layer.addSql` step also prepares background work.
    let single = read_ahead(&mut s, "task.run", &json!({"task": "SqlTask", "step": 1})).unwrap();
    assert!(single.reads(), "single-step task.run of layer.addSql must prepare background work");
    // Single-step task run of a non-SQL step needs no worker.
    let seed_only = read_ahead(&mut s, "task.run", &json!({"task": "SqlTask", "step": 0})).unwrap();
    assert!(!seed_only.reads(), "single-step task.run without layer.addSql needs no worker");

    // 2. Script starting with `layer.addSql` followed by `layer.rename`.
    let script_first = format!(
        "layer.addSql {}\nlayer.rename {{\"layer\":\"SqlPts\",\"name\":\"RenamedSql\"}}",
        json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false})
    );
    let ahead = read_ahead(&mut s, "script.run", &json!({"script": script_first})).unwrap();
    assert!(ahead.reads(), "script starting with layer.addSql must prepare background work");
    let control = Control::cancelled_once_started();
    let err = ahead.run(&control).err().expect("cancelled script.run must fail");
    assert!(err.contains("cancelled"), "{err}");
    assert!(control.looked() > 0, "script.run must check Cancel");

    // 3. Script where a non-copy step (`layer.template`) precedes `layer.addSql`.
    let script_after = format!(
        "layer.template {{\"template\":\"points\",\"name\":\"Seed\"}}\nlayer.addSql {}\nlayer.rename {{\"layer\":\"SqlPts\",\"name\":\"RenamedSql\"}}",
        json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false})
    );
    let ahead = read_ahead(&mut s, "script.run", &json!({"script": script_after})).unwrap();
    assert!(ahead.reads(), "script with layer.addSql after a non-copy step must prepare background work");
    let control = Control::cancelled_once_started();
    let err = ahead.run(&control).err().expect("cancelled trailing-SQL script must fail");
    assert!(err.contains("cancelled"), "{err}");
    assert!(control.looked() > 0, "trailing-SQL script must check Cancel");

    // Full DuckDB execution parity check when DuckDB is installed.
    if !rustgis_data::source::duckdb::test_runs().unwrap() {
        return;
    }

    let mut direct = Session::new(Project::default());
    direct.run("layer.addSql", &json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false})).unwrap();
    direct.run("layer.rename", &json!({"layer": "SqlPts", "name": "RenamedSql"})).unwrap();
    let expected = direct.map().layer_by_name("RenamedSql").unwrap().dataset.clone();

    // Direct `layer.addSql` via read_ahead + read_land.
    let mut via_direct_ahead = Session::new(Project::default());
    let read = read_ahead(&mut via_direct_ahead, "layer.addSql", &json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false}))
        .unwrap()
        .run(&Control::stoppable())
        .unwrap();
    read_land(&mut via_direct_ahead, read).unwrap();
    via_direct_ahead.run("layer.rename", &json!({"layer": "SqlPts", "name": "RenamedSql"})).unwrap();
    assert_eq!(via_direct_ahead.map().layer_by_name("RenamedSql").unwrap().dataset.features, expected.features);

    // Task via read_ahead + read_land: lands in step order in one Undo step.
    let depth_before = s.undo_depth();
    let read = read_ahead(&mut s, "task.run", &task_params).unwrap().run(&Control::stoppable()).unwrap();
    read_land(&mut s, read).unwrap();
    assert_eq!(s.undo_depth(), depth_before + 1, "task.run must be one Undo step");
    assert!(s.map().layer_by_name("Seed").is_some());
    assert!(s.map().layer_by_name("SqlPts").is_none());
    assert_eq!(s.map().layer_by_name("RenamedSql").unwrap().dataset.features, expected.features);
    assert!(s.undo());
    assert!(s.map().layers.is_empty(), "undo must roll back the whole task");

    // Script (leading `layer.addSql`) via read_ahead + read_land.
    let mut s_script = Session::new(Project::default());
    let read = read_ahead(&mut s_script, "script.run", &json!({"script": script_first})).unwrap().run(&Control::stoppable()).unwrap();
    read_land(&mut s_script, read).unwrap();
    assert_eq!(s_script.undo_depth(), 1, "script.run must be one Undo step");
    assert_eq!(s_script.map().layer_by_name("RenamedSql").unwrap().dataset.features, expected.features);

    // Script (trailing `layer.addSql` after `layer.template`) via read_ahead + read_land.
    let mut s_after = Session::new(Project::default());
    let read = read_ahead(&mut s_after, "script.run", &json!({"script": script_after})).unwrap().run(&Control::stoppable()).unwrap();
    read_land(&mut s_after, read).unwrap();
    assert_eq!(s_after.undo_depth(), 1, "script.run must be one Undo step");
    assert!(s_after.map().layer_by_name("Seed").is_some());
    assert_eq!(s_after.map().layer_by_name("RenamedSql").unwrap().dataset.features, expected.features);

    // Mismatch test: if the task's SQL changes between prepare and land, the prepared result
    // must NOT be used; the command runs the new SQL instead.
    let mut mismatch = Session::new(Project::default());
    mismatch
        .run(
            "task.new",
            &json!({
                "name": "Mutated",
                "steps": [{"title": "Query", "command": "layer.addSql", "params": {"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false}}]
            }),
        )
        .unwrap();
    let prepared = read_ahead(&mut mismatch, "task.run", &json!({"task": "Mutated"})).unwrap().run(&Control::stoppable()).unwrap();
    mismatch.project.tasks[0].steps[0].params["sql"] = json!(OTHER_SQL);
    read_land(&mut mismatch, prepared).unwrap();
    let landed = mismatch.map().layer_by_name("SqlPts").unwrap();
    assert_eq!(
        landed.dataset.features.geometry(0),
        Some(&rustgis_data::Geometry::Point(rustgis_geom::Coord::new(9.0, 8.0))),
        "mismatched SQL must run normally instead of consuming stale prepared output"
    );
}

/// Offline test (runs even without the `duckdb` binary installed) verifying that a prepared
/// `layer.addSql` result is consumed ONLY when both SQL and database (and CRS) match, and that a
/// mismatch falls back to the normal `add_sql` path (#4846).
#[test]
fn add_sql_prepared_result_is_used_only_for_matching_sql_and_database() {
    use rustgis_data::source::{Family, duckdb, parquet};
    use rustgis_data::{Coord, Dataset, Field, FieldType, Geometry, GeometryType, Value as Attr};

    let dir = std::env::temp_dir().join(format!("rustgis-add-sql-ahead-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pq = dir.join("prepared.parquet");
    let mut ds = Dataset::new("SqlPts", GeometryType::Point, vec![Field::new("id", FieldType::Integer)]);
    ds.push(Some(Geometry::Point(Coord::new(1.0, 2.0))), vec![Attr::Int(42)]);
    std::fs::write(&pq, parquet::write(&ds).unwrap()).unwrap();

    let output = duckdb::Output {
        parts: vec![duckdb::Part { path: pq.clone(), family: Family::Points, count: 1, zm_dropped: 0 }],
        skipped: 0,
        other_family: 0,
    };

    // 1. Exact SQL + database match consumes the prepared result without running DuckDB.
    let mut s = Session::new(Project::default());
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, None, None, output.clone());
    let key = prepared.key();
    let res = crate::cmd::reads::taking(&mut s, &key, prepared, |s| {
        s.run("layer.addSql", &json!({"sql": SAMPLE_SQL, "name": "Matched", "stream": false}))
    })
    .unwrap();
    assert_eq!(res["features"], 1);
    let layer = s.map().layer_by_name("Matched").expect("layer added from prepared output");
    assert_eq!(layer.dataset.features.geometry(0), Some(&Geometry::Point(Coord::new(1.0, 2.0))));

    // 2. SQL mismatch must NOT consume the prepared result (falls back to normal DuckDB execution).
    let mut s_sql = Session::new(Project::default());
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, None, None, output.clone());
    let key = prepared.key();
    let res = crate::cmd::reads::taking(&mut s_sql, &key, prepared, |s| {
        s.run("layer.addSql", &json!({"sql": OTHER_SQL, "name": "Other", "stream": false}))
    });
    if duckdb::available() {
        let _ = res.unwrap();
        let layer = s_sql.map().layer_by_name("Other").unwrap();
        assert_eq!(layer.dataset.features.geometry(0), Some(&Geometry::Point(Coord::new(9.0, 8.0))));
    } else {
        assert!(res.is_err(), "SQL mismatch must not reuse prepared output when DuckDB is absent");
        assert!(s_sql.map().layers.is_empty());
    }

    // 3. Database mismatch must NOT consume the prepared result.
    let db_a = std::path::absolute(dir.join("a.duckdb")).unwrap().display().to_string();
    let db_b = std::path::absolute(dir.join("b.duckdb")).unwrap().display().to_string();
    let mut s_db = Session::new(Project::default());
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, Some(&db_a), None, output.clone());
    let key = prepared.key();
    let res = crate::cmd::reads::taking(&mut s_db, &key, prepared, |s| {
        s.run("layer.addSql", &json!({"sql": SAMPLE_SQL, "database": db_b, "name": "WrongDb", "stream": false}))
    });
    assert!(res.is_err(), "database mismatch must not reuse prepared output: {res:?}");
    assert!(s_db.map().layers.is_empty());

    // 4. Matching file database consumes the prepared result (even when relative path resolves to
    // the same absolute path).
    let mut s_db_ok = Session::new(Project::default());
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, Some(&db_a), None, output.clone());
    let key = prepared.key();
    let res = crate::cmd::reads::taking(&mut s_db_ok, &key, prepared, |s| {
        s.run("layer.addSql", &json!({"sql": SAMPLE_SQL, "database": db_a, "name": "RightDb", "stream": false}))
    })
    .unwrap();
    assert_eq!(res["features"], 1);
    assert!(s_db_ok.map().layer_by_name("RightDb").is_some());

    // 5. Script replay with prepared trailing SQL lands in step order in one Undo step offline.
    let mut s_script = Session::new(Project::default());
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, None, None, output.clone());
    let mut steps = std::collections::VecDeque::new();
    steps.push_back((2usize, prepared));
    let ran = crate::cmd::gp::RanAheads::from_sql_steps(steps);
    let script = format!(
        "layer.template {{\"template\":\"points\",\"name\":\"Seed\"}}\nlayer.addSql {}\nlayer.rename {{\"layer\":\"SqlPts\",\"name\":\"RenamedSql\"}}",
        json!({"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false})
    );
    crate::cmd::reads::taking(&mut s_script, "script.run", ran, |s| s.run("script.run", &json!({"script": script}))).unwrap();
    assert_eq!(s_script.undo_depth(), 1, "script must record one Undo step");
    assert!(s_script.map().layer_by_name("Seed").is_some());
    assert!(s_script.map().layer_by_name("SqlPts").is_none());
    let renamed = s_script.map().layer_by_name("RenamedSql").expect("step 3 renamed step 2's SQL layer");
    assert_eq!(renamed.dataset.features.geometry(0), Some(&Geometry::Point(Coord::new(1.0, 2.0))));
    assert!(s_script.undo());
    assert!(s_script.map().layers.is_empty());

    // 6. Task replay with prepared SQL lands in step order in one Undo step offline, and ignores
    // a stale prepared result if the task's SQL changed before landing.
    let mut s_task = Session::new(Project::default());
    s_task
        .run(
            "task.new",
            &json!({
                "name": "OfflineSqlTask",
                "steps": [
                    {"title": "Seed", "command": "layer.template", "params": {"template": "points", "name": "Seed"}},
                    {"title": "Query", "command": "layer.addSql", "params": {"sql": SAMPLE_SQL, "name": "SqlPts", "stream": false}},
                    {"title": "Rename", "command": "layer.rename", "params": {"layer": "SqlPts", "name": "RenamedSql"}}
                ]
            }),
        )
        .unwrap();
    let depth_before = s_task.undo_depth();
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, None, None, output.clone());
    let mut task_steps = std::collections::VecDeque::new();
    task_steps.push_back((1usize, prepared));
    crate::cmd::reads::taking(&mut s_task, "task.run", crate::cmd::items::PreparedTaskSql(task_steps), |s| {
        s.run("task.run", &json!({"task": "OfflineSqlTask"}))
    })
    .unwrap();
    assert_eq!(s_task.undo_depth(), depth_before + 1, "task must record one Undo step");
    assert!(s_task.map().layer_by_name("Seed").is_some());
    assert!(s_task.map().layer_by_name("SqlPts").is_none());
    let renamed = s_task.map().layer_by_name("RenamedSql").expect("step 3 renamed step 2's SQL layer");
    assert_eq!(renamed.dataset.features.geometry(0), Some(&Geometry::Point(Coord::new(1.0, 2.0))));
    assert!(s_task.undo());
    assert!(s_task.map().layers.is_empty());

    // Task mismatch: prepared SQL for SAMPLE_SQL is NOT reused when step 1 asks for OTHER_SQL.
    s_task.project.tasks[0].steps[1].params["sql"] = json!(OTHER_SQL);
    let prepared = crate::cmd::layer::PreparedSql::from_output_for_test(SAMPLE_SQL, None, None, output);
    let mut task_steps = std::collections::VecDeque::new();
    task_steps.push_back((1usize, prepared));
    let res = crate::cmd::reads::taking(&mut s_task, "task.run", crate::cmd::items::PreparedTaskSql(task_steps), |s| {
        s.run("task.run", &json!({"task": "OfflineSqlTask"}))
    });
    if duckdb::available() {
        res.unwrap();
        let renamed = s_task.map().layer_by_name("RenamedSql").unwrap();
        assert_eq!(renamed.dataset.features.geometry(0), Some(&Geometry::Point(Coord::new(9.0, 8.0))));
    } else {
        assert!(res.is_err(), "mismatched task SQL must not reuse stale prepared output");
        assert!(s_task.map().layers.is_empty(), "failed task must roll back Seed step too");
    }

    let _ = std::fs::remove_dir_all(&dir);
}
