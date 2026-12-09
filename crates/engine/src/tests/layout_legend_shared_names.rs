//! A legend's lists name layers, and reach every layer of the name (#3288).

use super::*;

/// A world layout and its legend.
fn laid_out() -> (Session, u64) {
    let mut s = world();
    s.run("layout.new", &json!({"template": "map"})).unwrap();
    let legend = s.project.layouts[0].elements.iter().find(|e| e.kind.code() == "legend").unwrap().id.into();
    (s, legend)
}

/// The active map's layer `name`, as inputs bind it.
fn binding(s: &Session, name: &str) -> (u64, u32) {
    (s.map().instance_id(), s.map().layer_by_name(name).unwrap().id)
}

/// The layers `id` binds for `p`, in order.
fn bound(s: &Session, id: &str, p: &Value) -> Vec<(u64, u32)> {
    let spec = crate::cmd::all().into_iter().find(|c| c.id == id).unwrap();
    let mut layers = spec.inputs.unwrap()(&crate::cmd::InputSource::input_context(s), p).unwrap().layers;
    layers.sort_unstable();
    layers
}

/// Both commands that give a legend its lists, each with `given` among its parameters.
fn calls(legend: u64, given: &Value) -> [(&'static str, Value); 2] {
    let mut add = given.clone();
    add["kind"] = json!("legend");
    let mut update = given.clone();
    update["element"] = json!(legend);
    [("layout.addElement", add), ("layout.update", update)]
}

#[test]
fn every_legend_list_binds_all_the_layers_of_a_name() {
    let (mut s, legend) = laid_out();
    // Taken while each still has a name of its own, then Cities is renamed to share one.
    let mut both = vec![binding(&s, "Rivers"), binding(&s, "Cities")];
    both.sort_unstable();
    s.run("layer.rename", &json!({"layer": "Cities", "name": "Rivers"})).unwrap();
    for given in [
        json!({"exclude": ["Rivers"]}),
        json!({"layerOrder": ["Rivers"]}),
        json!({"columnBreaks": ["Rivers"]}),
        json!({"labels": {"Rivers": "Water"}}),
        json!({"classLabels": {"Rivers": null}}),
        json!({"hiddenClasses": {"Rivers": null}}),
        json!({"exclude": ["RIVERS"]}),
        // Two lists that name them bind each once.
        json!({"exclude": ["Rivers"], "labels": {"rivers": "Water"}}),
    ] {
        for (id, p) in calls(legend, &given) {
            assert_eq!(bound(&s, id, &p), both, "{id} {p}");
        }
    }
}

#[test]
fn a_legend_list_binds_only_the_layers_of_the_names_it_gives() {
    let (mut s, legend) = laid_out();
    // A layer of the same name in another map isn't the frame's.
    let mut second = s.map().clone();
    second.name = "Second".into();
    second.renew_instance_id();
    for l in &mut second.layers {
        l.renew_instance_id();
    }
    s.project.maps.push(second);
    let one = vec![binding(&s, "Rivers")];
    for (id, p) in calls(legend, &json!({"exclude": ["Rivers"]})) {
        assert_eq!(bound(&s, id, &p), one, "{id} {p}");
    }
    for (id, p) in calls(legend, &json!({})) {
        assert_eq!(bound(&s, id, &p), Vec::new(), "{id} {p}");
    }
}

/// The legend's saved settings.
fn saved(s: &Session, legend: u64) -> Value {
    let e = s.project.layouts[0].element(legend as u32).unwrap();
    serde_json::to_value(&e.kind).unwrap()["Legend"].clone()
}

/// A layout with two layers named `Rivers` (Cities, classed uniquely so class labels apply, renamed
/// to Rivers) and every per-layer legend setting set on `Rivers`.
fn shared_rivers() -> (Session, u64, u32, String) {
    let (mut s, legend) = laid_out();
    let cities = s.map().layer_by_name("Cities").unwrap().id;
    s.run("layer.symbology", &json!({"layer": cities, "type": "unique", "field": "name"})).unwrap();
    let class = s.map().layer(cities).unwrap().renderer.legend()[0].label.clone();
    s.run("layer.rename", &json!({"layer": cities, "name": "Rivers"})).unwrap();
    s.run(
        "layout.update",
        &json!({
            "element": legend,
            "exclude": ["Rivers"],
            "labels": {"Rivers": "Water"},
            "classLabels": {"Rivers": {class.clone(): "Main"}},
            "layerOrder": ["Rivers", "Countries"],
            "columnBreaks": ["Rivers"],
        }),
    )
    .unwrap();
    (s, legend, cities, class)
}

#[test]
fn renaming_one_of_two_same_named_layers_copies_its_legend_settings() {
    let (mut s, legend, cities, class) = shared_rivers();
    let mark = s.notice_mark();
    s.run("layer.rename", &json!({"layer": cities, "name": "Streams"})).unwrap();
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
    let got = saved(&s, legend);
    assert_eq!(got["exclude"], json!(["Rivers", "Streams"]));
    assert_eq!(got["labels"], json!({"Rivers": "Water", "Streams": "Water"}));
    assert_eq!(got["class_labels"], json!({"Rivers": {class.clone(): "Main"}, "Streams": {class: "Main"}}));
    assert_eq!(got["layer_order"], json!(["Rivers", "Streams", "Countries"]));
    // Column breaks open one column at the first row of a name, so copying would split the column.
    assert_eq!(got["column_breaks"], json!(["Rivers"]));
}

#[test]
fn renaming_one_of_two_same_named_layers_onto_a_third_says_what_was_lost() {
    let (mut s, legend, cities, class) = shared_rivers();
    let mark = s.notice_mark();
    s.run("layer.rename", &json!({"layer": cities, "name": "Countries"})).unwrap();
    let notices: Vec<&str> = s.notices_since(mark).iter().map(|n| n.text.as_str()).collect();
    assert!(notices.iter().any(|t| t.contains("'Rivers', renamed 'Countries', lost its label in 1 legend(s)")), "{notices:?}");
    assert!(notices.iter().any(|t| t.contains("'Rivers', renamed 'Countries', lost its class labels in 1 legend(s)")), "{notices:?}");
    let got = saved(&s, legend);
    assert_eq!(got["exclude"], json!(["Rivers"]));
    assert_eq!(got["labels"], json!({"Rivers": "Water"}));
    assert_eq!(got["class_labels"], json!({"Rivers": {class: "Main"}}));
    assert_eq!(got["layer_order"], json!(["Rivers", "Countries"]));
    assert_eq!(got["column_breaks"], json!(["Rivers"]));
}

#[test]
fn removing_one_of_two_same_named_layers_keeps_the_legends_settings() {
    let (mut s, legend, cities, _) = shared_rivers();
    let before = saved(&s, legend);
    let mark = s.notice_mark();
    s.run("layer.remove", &json!({"layer": cities})).unwrap();
    assert_eq!(saved(&s, legend), before);
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
}

#[test]
fn undoing_a_shared_name_rename_restores_the_legends_settings() {
    let (mut s, legend, cities, _) = shared_rivers();
    let before = saved(&s, legend);
    let depth = s.undo_depth();
    s.run("layer.rename", &json!({"layer": cities, "name": "Streams"})).unwrap();
    assert_eq!(s.undo_depth(), depth + 1);
    assert_ne!(saved(&s, legend), before);
    s.run("edit.undo", &Value::Null).unwrap();
    assert_eq!(saved(&s, legend), before);
    assert_eq!(s.undo_depth(), depth);
}

#[test]
fn renaming_a_tile_layer_that_shares_a_name_copies_its_legend_settings() {
    let (mut s, legend) = laid_out();
    s.run(
        "map.addTiles",
        &json!({
            "url": "https://maps.example.org/wms/{bbox-epsg-3857}",
            "name": "Rivers",
            "overlay": true,
            "legend": "https://maps.example.org/legend.png",
        }),
    )
    .unwrap();
    s.run(
        "layout.update",
        &json!({
            "element": legend,
            "exclude": ["Rivers"],
            "labels": {"Rivers": "Water"},
            "layerOrder": ["Rivers", "Countries"],
            "columnBreaks": ["Rivers"],
        }),
    )
    .unwrap();
    let mark = s.notice_mark();
    s.run("map.setTiles", &json!({"name": "Rivers", "rename": "River tiles"})).unwrap();
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
    let got = saved(&s, legend);
    assert_eq!(got["exclude"], json!(["Rivers", "River tiles"]));
    assert_eq!(got["labels"], json!({"Rivers": "Water", "River tiles": "Water"}));
    assert_eq!(got["layer_order"], json!(["Rivers", "River tiles", "Countries"]));
    assert_eq!(got["column_breaks"], json!(["Rivers"]));
}

#[test]
fn case_only_rename_of_a_shared_name_leaves_legend_settings_and_says_nothing() {
    let (mut s, legend, cities, _) = shared_rivers();
    let before = saved(&s, legend);
    let mark = s.notice_mark();
    s.run("layer.rename", &json!({"layer": cities, "name": "rivers"})).unwrap();
    assert!(s.notices_since(mark).is_empty(), "{:?}", s.notices_since(mark));
    assert_eq!(saved(&s, legend), before);
}
