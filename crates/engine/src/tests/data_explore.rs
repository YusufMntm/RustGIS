//! `data.explore`: histograms and correlations honor the layer's definition query and optional
//! `"selected": true` (#4518).
use super::*;
use rustgis_data::{Dataset, Field, FieldType, Geometry, Value as V};

/// The four points of #4518: `v` = 1, 2, 3, 4.
fn pontos() -> Session {
    let mut s = Session::new(Project::default());
    let fc = json!({
        "type": "FeatureCollection",
        "features": (1..=4).map(|v| json!({
            "type": "Feature",
            "properties": {"v": v},
            "geometry": {"type": "Point", "coordinates": [-45.0 + v as f64 * 0.1, -20.0]}
        })).collect::<Vec<_>>()
    });
    s.run("layer.addDataText", &json!({"fileName": "pontos.geojson", "text": fc.to_string()})).unwrap();
    s
}

fn explore(s: &mut Session, p: Value) -> Value {
    s.run("data.explore", &p).unwrap()
}

#[test]
fn definition_query_filters_histograms_and_clearing_restores_all_rows() {
    let mut s = pontos();
    s.run("layer.definitionQuery", &json!({"layer": "pontos", "where": "v > 2"})).unwrap();
    let mark = s.notice_mark();
    let v = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(v["rows"], 2, "{v}");
    assert_eq!(v["selected"], false);
    assert_eq!((v["definitionQuery"].clone(), v["hiddenByQuery"].clone()), (json!(true), json!(2)));
    assert_eq!(v["histograms"][0]["min"], 3.0);
    assert_eq!(v["histograms"][0]["max"], 4.0);
    assert_eq!(v["histograms"][0]["counts"], json!([1, 1]));
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, ["pontos: the exploration of 'v' leaves out the 2 feature(s) its definition query hides"]);
    assert!(s.notices_since(mark).iter().all(|n| n.loss().is_none()), "the layer's data is intact");

    // Matches `table.statistics` on the same filtered layer.
    let stats = s.run("table.statistics", &json!({"layer": "pontos", "field": "v"})).unwrap();
    assert_eq!((v["rows"].clone(), v["hiddenByQuery"].clone()), (stats["rows"].clone(), stats["hiddenByQuery"].clone()));
    assert_eq!((v["histograms"][0]["min"].clone(), v["histograms"][0]["max"].clone()), (stats["min"].clone(), stats["max"].clone()));

    // Clearing the definition query restores all 4 rows with no notice.
    s.run("layer.definitionQuery", &json!({"layer": "pontos", "where": ""})).unwrap();
    let mark = s.notice_mark();
    let all = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(all["rows"], 4, "{all}");
    assert_eq!((all["definitionQuery"].clone(), all["hiddenByQuery"].clone()), (json!(false), json!(0)));
    assert_eq!(all["histograms"][0]["min"], 1.0);
    assert_eq!(all["histograms"][0]["max"], 4.0);
    assert_eq!(all["histograms"][0]["counts"], json!([2, 2]));
    assert!(s.notices_since(mark).is_empty(), "clean unfiltered exploration gives no notice");
}

#[test]
fn correlation_matrix_uses_only_rows_kept_by_definition_query() {
    let mut s = Session::new(Project::default());
    let mut ds = Dataset::new(
        "pairs",
        rustgis_data::GeometryType::Point,
        vec![Field::new("x", FieldType::Double), Field::new("y", FieldType::Double), Field::new("keep", FieldType::Integer)],
    );
    // Kept rows have r = +1; hidden rows have r = -1 so all rows together have r = 0.
    let rows = [(1.0, 1.0, 1), (2.0, 2.0, 1), (3.0, 3.0, 1), (1.0, 3.0, 0), (2.0, 2.0, 0), (3.0, 1.0, 0)];
    for (i, (x, y, k)) in rows.into_iter().enumerate() {
        ds.push(Some(Geometry::Point(rustgis_geom::Coord::new(i as f64, 0.0))), vec![V::Float(x), V::Float(y), V::Int(k)]);
    }
    crate::cmd::layer::add_dataset(&mut s, ds);

    let unfiltered = explore(&mut s, json!({"layer": "pairs", "fields": ["x", "y"]}));
    assert!(unfiltered["correlation"][0][1].as_f64().unwrap().abs() < 1e-12, "{unfiltered}");

    s.run("layer.definitionQuery", &json!({"layer": "pairs", "where": "keep = 1"})).unwrap();
    let mark = s.notice_mark();
    let filtered = explore(&mut s, json!({"layer": "pairs", "fields": ["x", "y"]}));
    assert_eq!(
        (filtered["rows"].clone(), filtered["definitionQuery"].clone(), filtered["hiddenByQuery"].clone()),
        (json!(3), json!(true), json!(3))
    );
    assert!((filtered["correlation"][0][1].as_f64().unwrap() - 1.0).abs() < 1e-12, "{filtered}");
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, ["pairs: the exploration of 'x', 'y' leaves out the 3 feature(s) its definition query hides"]);
}

#[test]
fn selection_and_definition_query_compose_like_table_statistics() {
    let mut s = pontos();
    s.run("layer.definitionQuery", &json!({"layer": "pontos", "where": "v > 2"})).unwrap();
    // Row 0 (v=1) is hidden, row 2 (v=3) is kept and duplicated, row 99 is out of range.
    s.run("select.rows", &json!({"layer": "pontos", "rows": [0, 2, 2, 99], "mode": "new"})).unwrap();

    // Without selected: all rows kept by the query are explored regardless of selection.
    let all_kept = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(
        (all_kept["selected"].clone(), all_kept["rows"].clone(), all_kept["hiddenByQuery"].clone()),
        (json!(false), json!(2), json!(2))
    );

    // With selected: only selected rows kept by the query are explored.
    let mark = s.notice_mark();
    let sel = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2, "selected": true}));
    assert_eq!((sel["selected"].clone(), sel["rows"].clone(), sel["hiddenByQuery"].clone()), (json!(true), json!(1), json!(1)), "{sel}");
    assert_eq!((sel["histograms"][0]["min"].clone(), sel["histograms"][0]["max"].clone()), (json!(3.0), json!(3.0)));
    assert_eq!(sel["histograms"][0]["counts"], json!([1, 0]));
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, ["pontos: the exploration of 'v' leaves out the 1 selected feature(s) its definition query hides"]);

    // Only a hidden row selected: 0 rows explored, 1 hidden reported.
    s.run("select.rows", &json!({"layer": "pontos", "rows": [0], "mode": "new"})).unwrap();
    let mark = s.notice_mark();
    let hidden_only = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2, "selected": true}));
    assert_eq!((hidden_only["rows"].clone(), hidden_only["hiddenByQuery"].clone()), (json!(0), json!(1)));
    assert_eq!((hidden_only["histograms"][0]["min"].clone(), hidden_only["histograms"][0]["max"].clone()), (Value::Null, Value::Null));
    assert_eq!(hidden_only["histograms"][0]["counts"], json!([0, 0]));
    assert_eq!(s.notices_since(mark).len(), 1);

    // Nothing selected with selected=true: 0 rows, 0 hidden, no notice.
    s.run("select.clear", &Value::Null).unwrap();
    let mark = s.notice_mark();
    let empty_sel = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2, "selected": true}));
    assert_eq!(
        (empty_sel["rows"].clone(), empty_sel["definitionQuery"].clone(), empty_sel["hiddenByQuery"].clone()),
        (json!(0), json!(true), json!(0))
    );
    assert!(s.notices_since(mark).is_empty());
}

#[test]
fn query_matching_all_hiding_all_and_unreadable_query_behave_cleanly() {
    let mut s = pontos();
    // Query matching every row: definitionQuery is true, hiddenByQuery is 0, no notice.
    s.run("layer.definitionQuery", &json!({"layer": "pontos", "where": "v > 0"})).unwrap();
    let mark = s.notice_mark();
    let keep_all = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(
        (keep_all["rows"].clone(), keep_all["definitionQuery"].clone(), keep_all["hiddenByQuery"].clone()),
        (json!(4), json!(true), json!(0))
    );
    assert!(s.notices_since(mark).is_empty(), "query keeping all rows emits no notice");

    // Query hiding every row: 0 rows, null min/max, zero counts, plain notice.
    s.run("layer.definitionQuery", &json!({"layer": "pontos", "where": "v > 100"})).unwrap();
    let mark = s.notice_mark();
    let hide_all = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(
        (hide_all["rows"].clone(), hide_all["definitionQuery"].clone(), hide_all["hiddenByQuery"].clone()),
        (json!(0), json!(true), json!(4))
    );
    assert_eq!((hide_all["histograms"][0]["min"].clone(), hide_all["histograms"][0]["max"].clone()), (Value::Null, Value::Null));
    assert_eq!(hide_all["histograms"][0]["counts"], json!([0, 0]));
    assert_eq!(hide_all["correlation"], json!([[null]]));
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, ["pontos: the exploration of 'v' leaves out the 4 feature(s) its definition query hides"]);

    // Unreadable definition query: falls back to all rows and reports AssumedNoQuery.
    let id = s.map().layer_by_name("pontos").unwrap().id;
    s.map_mut().layer_mut(id).unwrap().definition_query = Some("nope > 2".into());
    let mark = s.notice_mark();
    let fallback = explore(&mut s, json!({"layer": "pontos", "fields": ["v"], "bins": 2}));
    assert_eq!(
        (fallback["rows"].clone(), fallback["definitionQuery"].clone(), fallback["hiddenByQuery"].clone()),
        (json!(4), json!(false), json!(0))
    );
    assert_eq!(fallback["histograms"][0]["counts"], json!([2, 2]));
    let why = rustgis_data::rows::Query::compile(Some("nope > 2"), &s.map().layer(id).unwrap().dataset).err().unwrap();
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, [format!("1 layer with an unreadable definition query; reading without that query: pontos: {why}")]);
    let codes: Vec<_> = s.notices_since(mark).iter().map(|n| n.loss()).collect();
    assert_eq!(codes, [Some(rustgis_data::loss::LossCode::AssumedNoQuery)]);
}

#[test]
fn many_fields_notice_is_concise_and_command_is_read_only() {
    let mut s = Session::new(Project::default());
    let mut ds = Dataset::new(
        "wide",
        rustgis_data::GeometryType::Point,
        vec![
            Field::new("a", FieldType::Integer),
            Field::new("b", FieldType::Integer),
            Field::new("c", FieldType::Integer),
            Field::new("d", FieldType::Integer),
        ],
    );
    for v in 1..=3 {
        ds.push(Some(Geometry::Point(rustgis_geom::Coord::new(v as f64, 0.0))), vec![V::Int(v), V::Int(v), V::Int(v), V::Int(v)]);
    }
    crate::cmd::layer::add_dataset(&mut s, ds);
    s.run("layer.definitionQuery", &json!({"layer": "wide", "where": "a > 1"})).unwrap();
    let (depth, dirty) = (s.undo_depth(), s.dirty());
    let mark = s.notice_mark();
    let res = explore(&mut s, json!({"layer": "wide"}));
    assert_eq!((res["rows"].clone(), res["hiddenByQuery"].clone()), (json!(2), json!(1)));
    assert_eq!((s.undo_depth(), s.dirty()), (depth, dirty), "read only: no undo step or dirty flag");
    let said: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert_eq!(said, ["wide: the exploration of 4 fields leaves out the 1 feature(s) its definition query hides"]);
}
