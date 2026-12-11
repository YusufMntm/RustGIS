//! Slope and hillshade on a Mercator elevation model say its cells are shorter on the ground than
//! stored (#4255); aspect, geographic and other projected models say nothing.

use rustgis_data::loss::LossCode;
use rustgis_data::raster::{ColorHint, Crs, GeoTransform, Raster};
use serde_json::json;

use crate::{Project, Session};

/// 21 × 21 cells of 30 m, tilted, centred at 38.49° N, 122.99° W in Web Mercator.
fn dem(name: &str, crs: Crs, gt: GeoTransform) -> Raster {
    let (w, h) = (21u32, 21u32);
    let cells = (0..w * h).map(|i| (i % w + i / w) as f32 * 5.0).collect();
    Raster::new(name, w, h, vec![cells], gt, crs, None, ColorHint::Gray, "Float32").unwrap()
}

/// What running `params` on `dem` says: each notice's text and loss code.
fn said(dem: Raster, params: serde_json::Value) -> Vec<(String, Option<LossCode>)> {
    let mut s = Session::new(Project::default());
    let name = dem.name.clone();
    s.map_mut().add_raster(&name, rustgis_map::raster::RasterLayer::from_path(dem, "dem.tif"));
    let mark = s.notice_mark();
    s.run("raster.function", &params).unwrap();
    s.notices_since(mark).iter().map(|n| (n.text.clone(), n.loss)).collect()
}

fn mercator() -> Raster {
    let to = Crs::LonLat.to(Crs::WebMercator).unwrap();
    let centre = to.point(rustgis_data::Coord::new(-122.99, 38.49)).unwrap();
    dem(
        "dem3857",
        Crs::WebMercator,
        GeoTransform { origin_x: centre.x - 315.0, origin_y: centre.y + 315.0, pixel_width: 30.0, pixel_height: -30.0 },
    )
}

#[test]
fn a_mercator_dem_says_its_cells_are_shorter_on_the_ground() {
    for function in ["slope", "hillshade"] {
        let notes = said(mercator(), json!({"layer": "dem3857", "function": function, "name": "out"}));
        let found: Vec<_> = notes.iter().filter(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale)).collect();
        assert_eq!(found.len(), 1, "{function}: {notes:?}");
        let text = &found[0].0;
        for part in ["dem3857", "EPSG:3857 cells are about 0.78 times as long on the ground", "38.5° N", "zFactor 1.28", "project the DEM"]
        {
            assert!(text.contains(part), "{function}: {part} in {text}");
        }
    }
    let notes = said(mercator(), json!({"layer": "dem3857", "function": "slope", "units": "percent", "name": "out"}));
    assert!(notes.iter().any(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale)), "{notes:?}");
}

#[test]
fn a_zfactor_already_given_gets_no_suggested_number() {
    let notes = said(mercator(), json!({"layer": "dem3857", "function": "slope", "zFactor": 2.0, "name": "out"}));
    let text = notes.iter().find(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale)).map(|(t, _)| t.clone()).unwrap();
    assert!(text.contains("project the DEM to a local system first") && !text.contains("zFactor"), "{text}");
}

#[test]
fn aspect_and_other_systems_say_nothing() {
    let none = |notes: &[(String, Option<LossCode>)]| !notes.iter().any(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale));
    // Aspect isn't affected: both axes stretch alike.
    assert!(none(&said(mercator(), json!({"layer": "dem3857", "function": "aspect", "name": "out"}))));
    // The same grid in UTM 10N, in metres.
    let utm = dem(
        "dem_utm",
        Crs::Epsg(32610),
        GeoTransform { origin_x: 540_000.0, origin_y: 4_260_000.0, pixel_width: 30.0, pixel_height: -30.0 },
    );
    for function in ["slope", "hillshade"] {
        assert!(none(&said(utm.clone(), json!({"layer": "dem_utm", "function": function, "name": "out"}))), "{function}");
    }
    // Longitude/latitude is converted at its centre latitude already.
    let geo = dem("dem_geo", Crs::LonLat, GeoTransform { origin_x: -123.0, origin_y: 38.5, pixel_width: 0.0003, pixel_height: -0.0003 });
    for function in ["slope", "hillshade"] {
        assert!(none(&said(geo.clone(), json!({"layer": "dem_geo", "function": function, "name": "out"}))), "{function}");
    }
}

#[test]
fn a_mercator_dem_near_the_equator_says_nothing() {
    let gt = GeoTransform { origin_x: 0.0, origin_y: 315.0, pixel_width: 30.0, pixel_height: -30.0 };
    let notes = said(dem("dem3857", Crs::WebMercator, gt), json!({"layer": "dem3857", "function": "slope", "name": "out"}));
    assert!(!notes.iter().any(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale)), "{notes:?}");
}

#[test]
fn world_mercator_says_so_too() {
    let to = Crs::LonLat.to(Crs::Epsg(3395)).unwrap();
    let centre = to.point(rustgis_data::Coord::new(-122.99, 60.0)).unwrap();
    let gt = GeoTransform { origin_x: centre.x - 315.0, origin_y: centre.y + 315.0, pixel_width: 30.0, pixel_height: -30.0 };
    let notes = said(dem("dem3395", Crs::Epsg(3395), gt), json!({"layer": "dem3395", "function": "slope", "name": "out"}));
    let text = notes.iter().find(|(_, loss)| *loss == Some(LossCode::ApproximatedCellScale)).map(|(t, _)| t.clone()).unwrap_or_default();
    assert!(text.contains("about 0.50 times") && text.contains("60.0° N") && text.contains("zFactor 2.00"), "{text}");
}
