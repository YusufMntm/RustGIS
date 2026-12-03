//! Layout elements past the page's edge (#3389): a plain notice where one is placed, moved or
//! resized there, or where the page shrinks under it, and `dropped.off-page` where an export cuts
//! or leaves it out.

use super::*;
use rustgis_data::loss::LossCode;

fn blank() -> Session {
    isolate_plugins();
    let mut s = Session::new(Project::default());
    s.run("layout.new", &json!({"template": "blank", "width": 120, "height": 90})).unwrap();
    s
}

fn off_page_notes(s: &Session) -> Vec<&crate::Notice> {
    s.notices.iter().filter(|n| n.text.contains("past the page's") || n.text.contains("off the page")).collect()
}

#[test]
fn an_element_placed_past_the_edge_is_told_how_far_and_one_inside_is_not() {
    let mut s = blank();
    s.notices.clear();
    let line =
        s.run("layout.addElement", &json!({"kind": "line", "x": 80, "y": 40, "w": 80.3, "h": 4, "dir": "horizontal"})).unwrap()["element"]
            .clone();
    let notes = off_page_notes(&s);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].text.contains(&format!("({line}) runs 40.3 mm past the page's right edge, so an export cuts it there")),
        "{}",
        notes[0].text
    );
    assert_eq!(notes[0].loss(), None, "nothing is lost until it is exported");

    s.notices.clear();
    s.run("layout.addElement", &json!({"kind": "rectangle", "x": 10, "y": 10, "w": 30, "h": 20})).unwrap();
    assert!(off_page_notes(&s).is_empty(), "{:?}", s.notices);

    // Moved inside, it isn't said; moved wholly off, it is left out.
    s.notices.clear();
    s.run("layout.update", &json!({"element": line, "x": 10, "w": 50})).unwrap();
    assert!(off_page_notes(&s).is_empty(), "{:?}", s.notices);
    s.run("layout.update", &json!({"element": line, "x": 200})).unwrap();
    let notes = off_page_notes(&s);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].text.contains("is off the page, so an export leaves it out"), "{}", notes[0].text);
    // A change that doesn't move it says nothing again.
    s.notices.clear();
    s.run("layout.update", &json!({"element": line, "name": "Rule"})).unwrap();
    assert!(off_page_notes(&s).is_empty(), "{:?}", s.notices);
    // A copy of it is told too.
    s.run("layout.duplicateElement", &json!({"element": line})).unwrap();
    assert_eq!(off_page_notes(&s).len(), 1, "{:?}", s.notices);
}

#[test]
fn a_page_turned_under_its_elements_says_which_run_off_it() {
    let mut s = blank();
    let wide = s.run("layout.addElement", &json!({"kind": "rectangle", "x": 10, "y": 10, "w": 100, "h": 20})).unwrap()["element"].clone();
    s.run("layout.update", &json!({"element": wide, "name": "Band"})).unwrap();
    s.run("layout.addElement", &json!({"kind": "rectangle", "x": 10, "y": 40, "w": 20, "h": 20})).unwrap();
    s.notices.clear();
    s.run("layout.page", &json!({"orientation": "portrait"})).unwrap();
    let notes = off_page_notes(&s);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].text.starts_with(&format!("1 layout element(s) runs past the page's edge")), "{}", notes[0].text);
    assert!(notes[0].text.contains(&format!("Band ({wide})")), "{}", notes[0].text);
    // The same size again says nothing.
    s.notices.clear();
    s.run("layout.page", &json!({"orientation": "portrait"})).unwrap();
    assert!(off_page_notes(&s).is_empty(), "{:?}", s.notices);
}

#[test]
fn an_export_says_what_it_cuts_at_the_edge_with_its_code_and_a_clean_one_does_not() {
    let mut s = blank();
    let dir = std::env::temp_dir().join(format!("rustgis-layout-off-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = s.run("layout.addElement", &json!({"kind": "rectangle", "x": 100, "y": 10, "w": 40, "h": 20})).unwrap()["element"].clone();
    let b = s.run("layout.addElement", &json!({"kind": "ellipse", "x": 300, "y": 10, "w": 20, "h": 20})).unwrap()["element"].clone();
    for clean in [false, true] {
        if clean {
            s.run("layout.update", &json!({"element": a, "x": 10})).unwrap();
            s.run("layout.update", &json!({"element": b, "x": 60})).unwrap();
        }
        for ext in ["png", "pdf", "svg"] {
            s.notices.clear();
            s.run("layout.export", &json!({"path": dir.join(format!("page.{ext}")), "dpi": 48})).unwrap();
            let coded: Vec<_> = s.notices.iter().filter(|n| n.loss() == Some(LossCode::DroppedOffPage)).collect();
            if clean {
                assert!(coded.is_empty(), "{ext}: {coded:?}");
            } else {
                assert_eq!(coded.len(), 1, "{ext}: {:?}", s.notices);
                let note = &coded[0].text;
                assert!(note.starts_with("2 layout element(s) run past the page's edge"), "{ext}: {note}");
                assert!(note.contains(&format!("({a})")) && note.contains(&format!("({b})")), "{ext}: {note}");
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
