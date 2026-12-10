//! The Format menu must let users supply the input that these commands need (#54223).

use cadcraft_color::Color;
use cadcraft_doc::Lineweight;
use cadcraft_engine::Session;
use cadcraft_geom::Vec2;
use cadcraft_ui_egui::{CadApp, Services};
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

fn harness(session: Session) -> Harness<'static, CadApp> {
    let mut app = CadApp::new(session, Services::default());
    app.ui.in_window_menu = true;
    let mut h = Harness::builder().with_context_setup(cadcraft_ui_egui::framework::install_headless).with_size(vec2(1280.0, 900.0)).build_ui_state(
        |ui, app: &mut CadApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn click(h: &mut Harness<'_, CadApp>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

fn format(h: &mut Harness<'_, CadApp>, item: &str) {
    click(h, "Format");
    click(h, item);
}

fn dialog_click(h: &mut Harness<'_, CadApp>, dialog: &str, label: &str) {
    h.get_by_role_and_label(Role::Dialog, dialog).get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

#[test]
fn format_color_opens_a_keyboard_reachable_palette_and_applies_the_choice() {
    let mut h = harness(Session::new());
    format(&mut h, "Color...");
    let picker = h.get_by_role_and_label(Role::Dialog, "Color");
    assert!(picker.get_by_label("Index Color").is_focused());
    click(&mut h, "Index color: 1");
    assert_eq!(h.state().session.current_common().color, Color::Index(1));
    assert!(h.query_by_role_and_label(Role::Dialog, "Color").is_none());
}

#[test]
fn format_lineweight_applies_the_weight_only_on_confirmation() {
    let mut h = harness(Session::new());
    let weight = h.state().session.current_common().lineweight;
    format(&mut h, "Lineweight...");
    let combo = h.get_by_role_and_label(Role::Dialog, "Lineweight").get_by_role(Role::ComboBox);
    assert!(combo.is_focused());
    combo.click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "0.25 mm").click_accesskit();
    h.run_steps(4);
    assert_eq!(h.state().session.current_common().lineweight, weight);
    dialog_click(&mut h, "Lineweight", "OK");
    assert_eq!(h.state().session.current_common().lineweight, Lineweight::Mm100(25));
}

#[test]
fn format_plot_style_assigns_the_style_to_the_selected_object() {
    let mut session = Session::new();
    session.execute("line", &json!({ "points": [[0, 0], [10, 10]] })).unwrap();
    let handle = session.doc().unwrap().model.iter().next().unwrap().handle;
    session.set_selection(vec![handle]);
    let current = session.current_common().plot_style;
    let mut h = harness(session);
    format(&mut h, "Plot Style...");
    h.get_by_role_and_label(Role::Dialog, "Plot style").get_by_role(Role::ComboBox).click();
    h.run_steps(4);
    click(&mut h, "ByBlock");
    dialog_click(&mut h, "Plot style", "OK");
    let session = &h.state().session;
    assert_eq!(session.current_common().plot_style, current);
    assert_eq!(session.doc().unwrap().entity(handle).unwrap().common.plot_style, "ByBlock");
}

#[test]
fn format_drawing_limits_commits_only_after_both_corners() {
    let mut h = harness(Session::new());
    let before = h.state().session.zoom_limits().unwrap();
    format(&mut h, "Drawing Limits");
    assert!(h.state().session.current_prompt().unwrap().accept.point);
    type_point(&mut h, "20,30");
    assert!(h.state().session.current_prompt().unwrap().corner);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().session.current_prompt().is_none());
    assert_eq!(h.state().session.zoom_limits().unwrap(), before);

    format(&mut h, "Drawing Limits");
    type_point(&mut h, "20,30");
    type_point(&mut h, "#3,5");
    assert!(h.state().session.current_prompt().is_none());
    let limits = h.state().session.zoom_limits().unwrap();
    assert_eq!(limits.min, Vec2::new(3.0, 5.0));
    assert_eq!(limits.max, Vec2::new(20.0, 30.0));
}

fn type_point(h: &mut Harness<'_, CadApp>, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
}

#[test]
fn format_multiline_style_copies_a_style_and_can_make_it_current() {
    let mut h = harness(Session::new());
    let before = h.state().session.doc().unwrap().current_mline_style();
    format(&mut h, "Multiline Style...");
    let name = h.get_by_role_and_label(Role::TextInput, "New style name");
    name.focus();
    name.type_text("Facade");
    h.run_steps(4);
    dialog_click(&mut h, "Multiline Style...", "Copy");
    let drawing = h.state().session.doc().unwrap();
    assert_eq!(drawing.mline_style("Facade").unwrap().elements, before.elements);
    assert_eq!(drawing.current_mline_style(), before);
    dialog_click(&mut h, "Multiline Style...", "Set Current");
    assert_eq!(h.state().session.doc().unwrap().current_mline_style().name, "Facade");
}
