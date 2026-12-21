//! `layout.publication`'s Sources default to the visible layers' credits (#5081).

use super::layout_credits::{Dir, credited_with};
use super::*;
use rustgis_map::layout::{ElementKind, Layout};

const AREA: [f64; 4] = [-38.62, -3.83, -38.47, -3.70];

fn sources_text(l: &Layout) -> Option<&str> {
    l.elements.iter().find(|e| e.name == "Sources").and_then(|e| match &e.kind {
        ElementKind::Text { text, .. } => Some(text.as_str()),
        _ => None,
    })
}

fn credit_warnings(r: &Value) -> Vec<&str> {
    r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|w| w.contains("no credit")).collect()
}

/// Without `sources`, a publication sheet fills Sources with the distinct credits of the visible
/// layers in layer order, basemap/tile attributions last; duplicates (after trim) and hidden layers
/// are left out, and all-credited produces no missing-credit warning.
#[test]
fn publication_sources_default_to_visible_layer_credits_and_tile_attributions() {
    let dir = Dir::new("pub-sources-default");
    // `world()` has layers top-first: Cities, Rivers, Lakes, Countries, plus an MBTiles basemap.
    let mut s = credited_with(&dir, "T");
    s.run("layer.credit", &json!({"layer": "Cities", "credit": "A"})).unwrap();
    s.run("layer.credit", &json!({"layer": "Rivers", "credit": "B"})).unwrap();
    s.run("layer.credit", &json!({"layer": "Lakes", "credit": "  A  "})).unwrap();
    s.run("layer.credit", &json!({"layer": "Countries", "credit": "C"})).unwrap();
    s.run("layer.visibility", &json!({"layer": "Countries", "visible": false})).unwrap();

    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), Some("A\nB\nT"), "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "all visible layers credited: {r}");
}

/// Explicit `"sources": ["X"]` is kept as given, and explicit `"sources": []` keeps Sources empty
/// with no uncredited-layer warning.
#[test]
fn explicit_sources_override_or_clear_without_warning() {
    let mut s = world();
    s.run("layer.credit", &json!({"layer": "Countries", "credit": "A"})).unwrap();
    // Cities, Rivers, Lakes have no credit.
    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA, "sources": ["X"]})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), Some("X"), "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "{r}");

    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA, "sources": []})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), None, "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "{r}");
}

/// When Sources is filled by default, visible layers without a credit are named in a warning;
/// hidden layers without a credit aren't, and when all visible layers are credited no warning is
/// emitted.
#[test]
fn visible_layers_without_credit_warn_by_name_and_hidden_do_not() {
    let mut s = world();
    // Layer order top-first: Cities, Rivers, Lakes, Countries.
    s.run("layer.credit", &json!({"layer": "Cities", "credit": "A"})).unwrap();
    s.run("layer.credit", &json!({"layer": "Lakes", "credit": "B"})).unwrap();
    // Rivers is visible without a credit; Countries is hidden without a credit.
    s.run("layer.visibility", &json!({"layer": "Countries", "visible": false})).unwrap();

    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), Some("A\nB"), "{r}");
    let warned = credit_warnings(&r);
    assert_eq!(warned.len(), 1, "{r}");
    assert!(warned[0].contains("Rivers"), "names uncredited visible layer: {warned:?}");
    assert!(!warned[0].contains("Countries"), "hidden layer not named: {warned:?}");

    // Crediting Rivers leaves all visible layers credited: no warning.
    s.run("layer.credit", &json!({"layer": "Rivers", "credit": "C"})).unwrap();
    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), Some("A\nC\nB"), "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "{r}");
}

/// More than `MAX_PUBLICATION_LINES` distinct credits keeps the first ones and reports a
/// `dropped.copyright` loss notice, and many uncredited layers cap the names listed.
#[test]
fn default_sources_cap_credits_and_uncredited_layer_names() {
    use rustgis_data::{Dataset, Geometry, GeometryType};
    use rustgis_geom::Coord;
    let mut s = Session::new(Project::default());
    s.map_mut().basemap = rustgis_map::Basemap::Blank;
    let limit = crate::cmd::layout::MAX_PUBLICATION_LINES;
    // `add_dataset` inserts on top: add in reverse so index 0 is Layer 0 and Blank 0 is first.
    for i in (0..7).rev() {
        let mut ds = Dataset::new(format!("Blank {i}"), GeometryType::Point, vec![]);
        ds.push(Some(Geometry::Point(Coord::new(0.0, 0.0))), vec![]);
        s.map_mut().add_dataset(ds);
    }
    for i in (0..(limit + 3)).rev() {
        let mut ds = Dataset::new(format!("Layer {i}"), GeometryType::Point, vec![]);
        ds.push(Some(Geometry::Point(Coord::new(0.0, 0.0))), vec![]);
        let id = s.map_mut().add_dataset(ds);
        if let Some(l) = s.map_mut().layer_mut(id) {
            l.credit = Some(format!("Credit {i}"));
        }
    }

    let mark = s.notice_mark();
    let r = s.run("layout.publication", &json!({"profile": "a0-portrait", "extent": [-1.0, -1.0, 1.0, 1.0], "legend": "none"})).unwrap();
    let l = s.project.layouts.last().unwrap();
    let text = sources_text(l).expect("Sources element");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), limit, "{lines:?}");
    assert_eq!(lines[0], "Credit 0");
    assert_eq!(lines[limit - 1], format!("Credit {}", limit - 1));
    let losses: Vec<_> = s
        .notices_since(mark)
        .iter()
        .filter(|n| n.loss() == Some(rustgis_data::loss::LossCode::DroppedCopyright))
        .map(|n| n.text.clone())
        .collect();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("3") && losses[0].contains("Sources"), "{losses:?}");

    let warned = credit_warnings(&r);
    assert_eq!(warned.len(), 1, "{r}");
    assert!(warned[0].contains("Blank 0") && warned[0].contains("and 2 more"), "{warned:?}");
}

/// A layer outside its scale range at the sheet's scale isn't credited in Sources or warned as
/// uncredited, matching the map's credit line; a figure leaves Sources to its caption without
/// false warnings.
#[test]
fn scale_range_and_figure_profiles_behave_cleanly() {
    let mut s = world();
    s.run("layer.credit", &json!({"layer": "Countries", "credit": "A"})).unwrap();
    s.run("layer.credit", &json!({"layer": "Lakes", "credit": "B"})).unwrap();
    s.run("layer.scaleRange", &json!({"layer": "Lakes", "max": 100_000_000})).unwrap();
    s.run("layer.visibility", &json!({"layer": "Rivers", "visible": false})).unwrap();
    s.run("layer.visibility", &json!({"layer": "Cities", "visible": false})).unwrap();

    // At 1:1,000,000, Lakes (max 1:100M) does not draw, so only Countries' credit A is listed.
    let r = s.run("layout.publication", &json!({"profile": "a4-portrait", "extent": AREA, "scale": 1_000_000})).unwrap();
    let l = s.project.layouts.last().unwrap();
    assert_eq!(sources_text(l), Some("A"), "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "{r}");

    // On a figure, omitting `sources` leaves Sources to the caption with no warning.
    s.run("layer.visibility", &json!({"layer": "Rivers", "visible": true})).unwrap();
    let r = s.run("layout.publication", &json!({"profile": "figure-1col", "extent": AREA})).unwrap();
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("sources goes in the figure's caption"), "{r}");
    assert_eq!(credit_warnings(&r), Vec::<&str>::new(), "{r}");
}
