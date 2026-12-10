//! The Layer Properties Manager (LAYER): filter tree, layer table with inline editing, colour /
//! linetype / lineweight pickers, layer states and, inside a layout viewport, the VP Freeze and
//! VP Color columns. Every change runs an engine command (`layer.*`, `layerstate.*`, `vplayer`,
//! `linetype`).

use cadcraft_color::{Color, Rgb, aci_rgb};
use cadcraft_doc::{Handle, Layer, LayerState, Lineweight};
use egui::{Color32, Rect, RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};

use crate::CadApp;
use crate::icons::{self, Icon};
use crate::theme::Tokens;

/// Dialog-local UI state (kept in egui memory between frames).
#[derive(Clone, Debug, Default)]
struct LpmState {
    doc_epoch: u64,
    /// 0 = All, 1 = All Used Layers.
    filter: u8,
    search: String,
    selected: Option<String>,
    /// (layer, buffer) while renaming.
    renaming: Option<(String, String)>,
    /// (layer, buffer) while editing the description.
    describing: Option<(String, String)>,
    sort_desc: bool,
    states: LayerStateControls,
    delete_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct LayerStateControls {
    name: String,
    selected: Option<String>,
}

impl LayerStateControls {
    fn saved(&mut self, ui: &mut egui::Ui, states: &[LayerState], actions: &mut Vec<(&'static str, Value)>) {
        if self.selected.as_ref().is_some_and(|name| !states.iter().any(|state| &state.name == name)) {
            self.selected = None;
        }
        let label = ui.label(crate::tl!("Layer State"));
        let current = self.selected.as_deref().unwrap_or_else(|| crate::tl!("Unsaved Layer State"));
        egui::ComboBox::from_id_salt("layer_states")
            .selected_text(current)
            .width(170.0)
            .show_ui(ui, |ui| {
                for state in states {
                    if ui.selectable_label(self.selected.as_ref() == Some(&state.name), &state.name).clicked() {
                        self.selected = Some(state.name.clone());
                    }
                }
                if states.is_empty() {
                    ui.label(crate::tl!("No saved layer states"));
                }
            })
            .response
            .labelled_by(label.id);
        let has = self.selected.is_some();
        if ui.add_enabled(has, egui::Button::new(crate::tl!("Restore"))).clicked()
            && let Some(name) = &self.selected
        {
            actions.push(("layerstate.restore", json!({ "name": name })));
        }
        if ui.add_enabled(has, egui::Button::new(crate::tl!("Delete"))).clicked()
            && let Some(name) = self.selected.take()
        {
            actions.push(("layerstate.delete", json!({ "name": name })));
        }
    }

    fn save(&mut self, ui: &mut egui::Ui, actions: &mut Vec<(&'static str, Value)>) -> egui::Response {
        let name = crate::tl!("New state name");
        let field = ui.add(egui::TextEdit::singleline(&mut self.name).hint_text(name).desired_width(120.0)).accessible_name(name).on_hover_text(name);
        if ui.add_enabled(!self.name.trim().is_empty(), egui::Button::new(crate::tl!("Save State"))).clicked() {
            let name = self.name.trim().to_string();
            actions.push(("layerstate.save", json!({ "name": name })));
            self.selected = Some(name);
            self.name.clear();
        }
        field
    }
}

/// Open the saved-state controls directly from Format.
pub(crate) fn states_dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Ok(doc) = app.session.doc() else {
        *open = false;
        return;
    };
    let id = egui::Id::unique("layer_states_manager");
    let previous = ctx.data_mut(|data| data.get_temp::<LayerStateControls>(id));
    let first_frame = previous.is_none();
    let mut state = previous.unwrap_or_default();
    let mut actions = Vec::new();
    let mut close = crate::framework::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx);
    let title = crate::tl!("Layer States Manager...").trim_end_matches(['.', '…']);
    egui::Window::new(title)
        .id(id)
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| state.saved(ui, &doc.layer_states, &mut actions));
            ui.horizontal_wrapped(|ui| {
                let field = state.save(ui, &mut actions);
                if first_frame {
                    field.request_focus();
                }
            });
            ui.separator();
            close |= ui.button(crate::tl!("Close")).clicked();
        });
    *open &= !close;
    for (command, params) in actions {
        if let Err(error) = app.run(command, params) {
            app.set_status(error);
        }
    }
    ctx.data_mut(|data| {
        if *open {
            data.insert_temp(id, state);
        } else {
            data.remove_temp::<LayerStateControls>(id);
        }
    });
}

fn rgb32(r: Rgb) -> Color32 {
    Color32::from_rgb(r.0, r.1, r.2)
}

/// A colour swatch.
pub fn swatch(p: &egui::Painter, r: Rect, c: Color) {
    swatch_rgb(p, r, c.resolve(Color::WHITE, Color::WHITE));
}

fn swatch_rgb(p: &egui::Painter, r: Rect, c: Rgb) {
    p.rect_filled(r, 1.0, rgb32(c));
    p.rect_stroke(r, 1.0, Stroke::new(1.0, Color32::from_gray(25)), egui::StrokeKind::Inside);
}

/// A colour button (swatch + name) that opens the Select Color popup: the AutoCAD Color Index
/// palette and a true-colour editor. Returns the picked colour. `by` adds ByLayer/ByBlock.
pub fn color_button(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool, width: f32) -> Option<Color> {
    let label = current.name();
    color_button_resolved(ui, id, current, current.resolve(Color::WHITE, Color::WHITE), &label, by, width)
}

/// A colour button whose swatch has already been resolved through its layer/block context.
/// `current` remains the value selected in the palette and `label` remains its logical name
/// (for example, a blue swatch can still be labelled `ByLayer`).
pub fn color_button_resolved(ui: &mut egui::Ui, id: egui::Id, current: Color, resolved: Rgb, label: &str, by: bool, width: f32) -> Option<Color> {
    let t = Tokens::get();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click());
    let p = ui.painter();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), crate::i18n::t(label)));
    if resp.hovered() {
        p.rect_filled(rect, 2.0, t.control_hover.gamma_multiply(0.5));
    }
    swatch_rgb(p, Rect::from_min_size(pos2(rect.left() + 3.0, rect.center().y - 6.0), vec2(12.0, 12.0)), resolved);
    p.text(pos2(rect.left() + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(label), crate::theme::body(), t.text);
    if resp.has_focus() {
        p.rect_stroke(rect, 2.0, ui.visuals().selection.stroke, egui::StrokeKind::Inside);
    }
    let mut out = None;
    egui::Popup::from_toggle_button_response(&resp).id(id).width(300.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        out = color_palette(ui, id, current, by);
        if out.is_some() {
            ui.close();
        }
    });
    out
}

/// The palette body (index colours + true colour).
pub fn color_palette(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool) -> Option<Color> {
    color_palette_with_focus(ui, id, current, by, false)
}

pub(crate) fn color_palette_with_focus(ui: &mut egui::Ui, id: egui::Id, current: Color, by: bool, focus: bool) -> Option<Color> {
    let t = Tokens::get();
    let tab_id = id.with("tab");
    let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(if matches!(current, Color::True(_)) { 1 } else { 0 });
    let mut out = None;
    ui.horizontal(|ui| {
        for (i, l) in ["Index Color", "True Color"].iter().enumerate() {
            let response = ui.selectable_label(tab == i as u8, crate::i18n::t(l));
            if focus && tab == i as u8 {
                response.request_focus();
            }
            if response.clicked() {
                tab = i as u8;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    ui.separator();
    let cell = |ui: &mut egui::Ui, i: u8, size: f32, out: &mut Option<Color>| {
        let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
        let c = aci_rgb(i);
        ui.painter().rect_filled(r.shrink(0.5), 0.0, Color32::from_rgb(c.0, c.1, c.2));
        let sel = current == Color::Index(i);
        let label = crate::tf!("Index color: {index}", index = i);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), sel, &label));
        if sel || resp.hovered() {
            ui.painter().rect_stroke(r, 0.0, Stroke::new(if sel { 2.0 } else { 1.0 }, Color32::WHITE), egui::StrokeKind::Inside);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 0.0, ui.visuals().selection.stroke, egui::StrokeKind::Outside);
        }
        if resp.on_hover_text(label).clicked() {
            *out = Some(Color::Index(i));
        }
    };
    if tab == 0 {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        // The 240 graded colours: 24 hues × 10 shades.
        for shade in [0u8, 2, 4, 6, 8, 1, 3, 5, 7, 9] {
            ui.horizontal(|ui| {
                for hue in 0..24u8 {
                    cell(ui, 10 + hue * 10 + shade, 11.0, &mut out);
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for i in 1..=9u8 {
                cell(ui, i, 18.0, &mut out);
                ui.add_space(2.0);
            }
            ui.add_space(10.0);
            for i in 250..=255u8 {
                cell(ui, i, 18.0, &mut out);
                ui.add_space(2.0);
            }
        });
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        ui.add_space(6.0);
        if by {
            ui.horizontal(|ui| {
                if ui.button(crate::tl!("ByLayer")).clicked() {
                    out = Some(Color::ByLayer);
                }
                if ui.button(crate::tl!("ByBlock")).clicked() {
                    out = Some(Color::ByBlock);
                }
            });
        }
        ui.label(RichText::new(crate::tf!("Current: {color}", color = crate::i18n::t(&current.name()))).small().color(t.text_dim));
    } else {
        let rid = id.with("rgb");
        let start = current.resolve(Color::Index(7), Color::Index(7));
        let mut c = ui.data_mut(|d| d.get_temp::<[u8; 3]>(rid)).unwrap_or([start.0, start.1, start.2]);
        let mut c32 = Color32::from_rgb(c[0], c[1], c[2]);
        egui::color_picker::color_picker_color32(ui, &mut c32, egui::color_picker::Alpha::Opaque);
        c = [c32.r(), c32.g(), c32.b()];
        ui.horizontal(|ui| {
            for (i, l) in ["R", "G", "B"].iter().enumerate() {
                let label = ui.label(*l);
                if let Some(v) = c.get_mut(i) {
                    ui.add(egui::DragValue::new(v).range(0..=255)).labelled_by(label.id);
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(rid, c));
        if ui.button(crate::tl!("Apply true color")).clicked() {
            out = Some(Color::True(cadcraft_color::Rgb(c[0], c[1], c[2])));
            ui.data_mut(|d| d.remove::<[u8; 3]>(rid));
        }
    }
    out
}

/// A small horizontal bar showing a lineweight.
fn lw_sample(p: &egui::Painter, r: Rect, lw: Lineweight, c: Color32) {
    let w = match lw {
        Lineweight::Mm100(v) => (f32::from(v) / 100.0 * 3.0).clamp(1.0, 7.0),
        _ => 1.0,
    };
    p.line_segment([pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)], Stroke::new(w, c));
}

/// A linetype preview drawn from its own dash pattern.
fn lt_sample(p: &egui::Painter, r: Rect, lt: Option<&cadcraft_doc::Linetype>, c: Color32) {
    let y = r.center().y;
    let Some(lt) = lt.filter(|l| !l.pattern.is_empty() && l.pattern.iter().any(|e| e.length.abs() > 1e-9)) else {
        p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, c));
        return;
    };
    let total: f64 = lt.pattern.iter().map(|e| e.length.abs()).sum::<f64>().max(1e-9);
    let k = f64::from(r.width()) / 2.0 / total;
    let mut x = f64::from(r.left());
    let mut guard = 0;
    while x < f64::from(r.right()) && guard < 200 {
        for e in &lt.pattern {
            let l = e.length.abs() * k;
            let x1 = (x + l).min(f64::from(r.right()));
            if e.length > 0.0 {
                p.line_segment([pos2(x as f32, y), pos2(x1 as f32, y)], Stroke::new(1.0, c));
            } else if e.length == 0.0 {
                p.circle_filled(pos2(x as f32, y), 0.8, c);
            }
            x = x1.max(x + 1.0);
            guard += 1;
        }
    }
}

/// Status column: a green check for the current layer, a sheet for the others.
fn status_icon(p: &egui::Painter, r: Rect, current: bool, used: bool) {
    if current {
        let g = Color32::from_rgb(0x4c, 0xc2, 0x5a);
        p.line_segment([pos2(r.left() + 3.0, r.center().y), pos2(r.left() + 7.0, r.bottom() - 4.0)], Stroke::new(2.0, g));
        p.line_segment([pos2(r.left() + 7.0, r.bottom() - 4.0), pos2(r.right() - 3.0, r.top() + 3.0)], Stroke::new(2.0, g));
    } else {
        let t = Tokens::get();
        let c = if used { t.icon } else { t.text_faint };
        let pts = vec![
            pos2(r.left() + 2.0, r.center().y + 1.0),
            pos2(r.center().x, r.top() + 4.0),
            pos2(r.right() - 2.0, r.center().y - 1.0),
            pos2(r.center().x, r.bottom() - 3.0),
        ];
        p.add(egui::Shape::closed_line(pts, Stroke::new(1.2, c)));
    }
}

/// The key layer lists sort by: the name, ignoring case (the Layer Properties Manager and the
/// Layers palette list layers in the same order, #2858).
pub(crate) fn natural_lower(s: &str) -> String {
    s.to_lowercase()
}

/// The Layer Properties Manager window.
pub fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let t = Tokens::get();
    let sid = egui::Id::unique("lpm_state");
    let mut st: LpmState = ctx.data_mut(|d| d.get_temp(sid)).unwrap_or_default();
    let mut actions: Vec<(&str, Value)> = Vec::new();
    let mut new_layer = None;
    let Ok(dst) = app.session.state() else {
        *open = false;
        return;
    };
    if st.doc_epoch != app.session.doc_epoch {
        st.doc_epoch = app.session.doc_epoch;
        st.selected = None;
        st.renaming = None;
        st.describing = None;
        st.delete_error = None;
    }
    let d = &dst.doc;
    let cur = d.header.str("CLAYER", "0");
    let used = used_layers(d);
    let vp: Option<(Handle, cadcraft_doc::Viewport)> = dst.active_viewport();
    let linetypes: cadcraft_doc::NamedList<cadcraft_doc::Linetype> = d.linetypes.clone();
    let library: Vec<String> = cadcraft_doc::library::standard_linetypes().into_iter().map(|l| l.name).filter(|n| d.linetype(n).is_none()).collect();
    let mut layers: Vec<Layer> = d.layers.to_vec();
    layers.sort_by_key(|l| natural_lower(&l.name));
    if st.sort_desc {
        layers.reverse();
    }
    let total = layers.len();
    let q = st.search.to_lowercase();
    let shown: Vec<Layer> = layers
        .into_iter()
        .filter(|l| st.filter == 0 || used.contains(&l.name.to_ascii_lowercase()))
        .filter(|l| q.is_empty() || crate_wild(&q, &l.name.to_lowercase()))
        .collect();
    let selected = st.selected.as_ref().filter(|name| shown.iter().any(|l| l.name.eq_ignore_ascii_case(name))).cloned();
    let title = match &vp {
        Some(_) => "Layer Properties Manager — current viewport",
        None => "Layer Properties Manager",
    };
    egui::Window::new(crate::i18n::t(title))
        .id(egui::Id::unique("lpm_window"))
        .open(open)
        .default_size(vec2(1180.0, 440.0))
        .min_size(vec2(640.0, 200.0))
        .resizable(true)
        .show(ctx, |ui| {
            // ----- tool row -----
            ui.horizontal(|ui| {
                if icons::button(ui, Icon::Plus, 24.0, "New Layer", false).clicked() {
                    let mut n = 1;
                    while d.layer(&format!("Layer{n}")).is_some() {
                        n += 1;
                    }
                    new_layer = Some(format!("Layer{n}"));
                }
                if ui.add_enabled_ui(selected.is_some(), |ui| icons::button(ui, Icon::Close, 24.0, "Delete Layer", false)).inner.clicked()
                    && let Some(name) = &selected
                {
                    actions.push(("layer.delete", json!({ "name": name })));
                }
                if ui.add_enabled_ui(selected.is_some(), |ui| icons::button(ui, Icon::MakeCurrent, 24.0, "Set Current", false)).inner.clicked()
                    && let Some(name) = &selected
                {
                    actions.push(("layer.current", json!({ "name": name })));
                }
                ui.separator();
                st.states.saved(ui, &d.layer_states, &mut actions);
                st.states.save(ui, &mut actions);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut st.search).hint_text(crate::tl!("Search for layer")).desired_width(160.0))
                        .accessible_name(crate::tl!("Search for layer"))
                        .on_hover_text(crate::tl!("Search for layer"));
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(ui.cursor().right_center() - vec2(8.0, 0.0), vec2(14.0, 14.0)),
                        Icon::Search,
                        false,
                    );
                    ui.add_space(18.0);
                });
            });
            ui.separator();
            // Reserve the footer before sizing the table, so the separator and footer do not
            // push the window past its requested height on every frame (#29).
            let footer_lines = if st.delete_error.is_some() { 2.0 } else { 1.0 };
            let footer_height = footer_lines * ui.text_style_height(&egui::TextStyle::Small) + (footer_lines + 1.0) * ui.spacing().item_spacing.y;
            egui::Panel::bottom("lpm_footer").resizable(false).exact_size(footer_height).frame(egui::Frame::NONE).show(ui, |ui| {
                if let Some(error) = &st.delete_error {
                    let error = crate::i18n::layer_delete_failure(error);
                    let message = ui.add(egui::Label::new(RichText::new(&error).small()).truncate()).on_hover_text(error);
                    ui.ctx().accesskit_node_builder(message.id, |node| node.set_live(egui::accesskit::Live::Assertive));
                }
                ui.label(
                    RichText::new(crate::tf!(
                        "Layers displayed: {shown} of {total}.   Current layer: {layer}",
                        shown = shown.len(),
                        total = total,
                        layer = cur
                    ))
                    .small()
                    .color(t.text_dim),
                );
            });
            let avail = ui.available_height();
            ui.horizontal_top(|ui| {
                ui.set_max_height(avail);
                // ----- filter tree -----
                ui.allocate_ui_with_layout(vec2(150.0, avail), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_width(150.0);
                    ui.label(RichText::new(crate::tl!("Filters")).small().color(t.text_dim));
                    for (i, l) in ["All", "All Used Layers"].iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_space(if i == 0 { 0.0 } else { 14.0 });
                            if ui.selectable_label(st.filter == i as u8, crate::i18n::t(l)).clicked() {
                                st.filter = i as u8;
                            }
                        });
                    }
                    ui.add_space(8.0);
                    if let Some((h, _)) = &vp {
                        ui.label(RichText::new(crate::tf!("Viewport {id}", id = h.hex())).small().color(t.text_dim));
                    }
                });
                ui.separator();
                // ----- the table -----
                ui.vertical(|ui| {
                    egui::ScrollArea::both().id_salt("lpm_table").auto_shrink([false, false]).max_height(avail).show(ui, |ui| {
                        let mut cols: Vec<&str> =
                            vec!["Status", "Name", "On", "Freeze", "Lock", "Plot", "Color", "Linetype", "Lineweight", "Transparency"];
                        if vp.is_some() {
                            cols.extend(["VP Freeze", "VP Color"]);
                        }
                        cols.extend(["New VP Freeze", "Description"]);
                        egui::Grid::new("lpm_grid").striped(true).num_columns(cols.len()).spacing(vec2(10.0, 3.0)).min_row_height(22.0).show(
                            ui,
                            |ui| {
                                for h in &cols {
                                    if *h == "Name" {
                                        let arrow = if st.sort_desc { " ▼" } else { " ▲" };
                                        if ui
                                            .add(
                                                egui::Label::new(RichText::new(format!("{}{arrow}", crate::tl!("Name"))).strong())
                                                    .sense(Sense::click()),
                                            )
                                            .clicked()
                                        {
                                            st.sort_desc = !st.sort_desc;
                                        }
                                    } else {
                                        ui.label(RichText::new(crate::i18n::t(h)).strong());
                                    }
                                }
                                ui.end_row();
                                for l in &shown {
                                    row(
                                        ui,
                                        LayerRow {
                                            layer: l,
                                            current: &cur,
                                            used: &used,
                                            viewport: vp.as_ref(),
                                            linetypes: &linetypes,
                                            library: &library,
                                            state: &mut st,
                                            actions: &mut actions,
                                        },
                                    );
                                    ui.end_row();
                                }
                            },
                        );
                    });
                });
            });
        });
    if let Some(name) = new_layer
        && app.run("layer.new", json!({ "name": name })).is_ok()
    {
        // The new layer is empty, and the active search may hide its generated name.
        st.filter = 0;
        if !crate_wild(&st.search.to_lowercase(), &name.to_lowercase()) {
            st.search.clear();
        }
        st.renaming = Some((name.clone(), name.clone()));
        st.selected = Some(name);
        st.delete_error = None;
        ctx.request_repaint();
    }
    for (c, p) in actions {
        let deleted = (c == "layer.delete").then(|| p["name"].as_str().unwrap_or_default().to_owned());
        let result = app.run(c, p);
        if let Some(name) = deleted {
            st.delete_error = result.err();
            if st.delete_error.is_none() && st.selected.as_deref().is_some_and(|selected| selected.eq_ignore_ascii_case(&name)) {
                st.selected = None;
            }
            ctx.request_repaint();
        }
    }
    ctx.data_mut(|dd| dd.insert_temp(sid, st));
}

/// One Layer Properties Manager row.
struct LayerRow<'a> {
    layer: &'a Layer,
    current: &'a str,
    used: &'a std::collections::HashSet<String>,
    viewport: Option<&'a (Handle, cadcraft_doc::Viewport)>,
    linetypes: &'a cadcraft_doc::NamedList<cadcraft_doc::Linetype>,
    library: &'a [String],
    state: &'a mut LpmState,
    actions: &'a mut Vec<(&'static str, Value)>,
}

fn row(ui: &mut egui::Ui, args: LayerRow<'_>) {
    let LayerRow { layer: l, current: cur, used, viewport: vp, linetypes, library, state: st, actions } = args;
    let t = Tokens::get();
    let name = layer_identity(ui, l, cur, used, st, actions);
    // On / Freeze / Lock / Plot.
    if icons::button(ui, if l.on { Icon::Bulb } else { Icon::BulbOff }, 20.0, "On/Off", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "on": !l.on })));
    }
    if icons::button(ui, if l.frozen { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze/Thaw in all viewports", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "frozen": !l.frozen })));
    }
    if icons::button(ui, if l.locked { Icon::Lock } else { Icon::Unlock }, 20.0, "Lock/Unlock", false).clicked() {
        actions.push(("layer.set", json!({ "name": name, "locked": !l.locked })));
    }
    let pr = icons::button(ui, Icon::Plot, 20.0, if l.plot { "Plot (click: do not plot)" } else { "Do not plot (click: plot)" }, false);
    if !l.plot {
        let r = pr.rect.shrink(3.0);
        ui.painter().line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.6, Color32::from_rgb(0xe0, 0x50, 0x50)));
    }
    if pr.clicked() {
        actions.push(("layer.set", json!({ "name": name, "plot": !l.plot })));
    }
    // Color.
    if let Some(c) = color_button(ui, egui::Id::unique(("lpm_color", &name)), l.color, false, 96.0) {
        actions.push(("layer.set", json!({ "name": name, "color": c.name() })));
    }
    // Linetype.
    let lt_resp = ui
        .allocate_ui(vec2(130.0, 20.0), |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(130.0, 20.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.control_hover.gamma_multiply(0.5));
            }
            lt_sample(
                ui.painter(),
                Rect::from_min_size(pos2(r.left() + 3.0, r.top()), vec2(30.0, r.height())),
                linetypes.by_name(&l.linetype),
                t.text,
            );
            ui.painter().text(pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, &l.linetype, crate::theme::body(), t.text);
            resp
        })
        .inner;
    egui::Popup::from_toggle_button_response(&lt_resp)
        .id(egui::Id::unique(("lpm_lt", &name)))
        .width(240.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.label(RichText::new(crate::tl!("Loaded linetypes")).small().color(t.text_dim));
            for lt in linetypes.iter().filter(|x| !["bylayer", "byblock"].contains(&x.name.to_ascii_lowercase().as_str())) {
                let (r, resp) = ui.allocate_exact_size(vec2(230.0, 20.0), Sense::click());
                if resp.hovered() || lt.name.eq_ignore_ascii_case(&l.linetype) {
                    ui.painter().rect_filled(r, 2.0, t.accent.gamma_multiply(if resp.hovered() { 0.6 } else { 0.3 }));
                }
                lt_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(50.0, r.height())), Some(lt), t.text);
                ui.painter().text(pos2(r.left() + 62.0, r.center().y), egui::Align2::LEFT_CENTER, &lt.name, crate::theme::body(), t.text);
                if resp.on_hover_text(&lt.description).clicked() {
                    actions.push(("layer.set", json!({ "name": name, "linetype": lt.name })));
                    ui.close();
                }
            }
            if !library.is_empty() {
                ui.separator();
                ui.menu_button("Load...", |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for n in library {
                            if ui.button(n).clicked() {
                                actions.push(("linetype", json!({ "load": n })));
                                actions.push(("layer.set", json!({ "name": name, "linetype": n })));
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    if ui.button(crate::tl!("Load all")).clicked() {
                        actions.push(("linetype", json!({ "load": "*" })));
                        ui.close();
                    }
                });
            }
        });
    // Lineweight.
    let lw_resp = ui
        .allocate_ui(vec2(100.0, 20.0), |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(100.0, 20.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.control_hover.gamma_multiply(0.5));
            }
            lw_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 3.0, r.top()), vec2(22.0, r.height())), l.lineweight, t.text);
            ui.painter().text(
                pos2(r.left() + 30.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                crate::i18n::t(&l.lineweight.name()),
                crate::theme::body(),
                t.text,
            );
            resp
        })
        .inner;
    egui::Popup::from_toggle_button_response(&lw_resp)
        .id(egui::Id::unique(("lpm_lw", &name)))
        .width(170.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                let opts = std::iter::once(Lineweight::Default).chain(Lineweight::STANDARD.iter().map(|v| Lineweight::Mm100(*v)));
                for lw in opts {
                    let (r, resp) = ui.allocate_exact_size(vec2(160.0, 20.0), Sense::click());
                    if resp.hovered() || lw == l.lineweight {
                        ui.painter().rect_filled(r, 2.0, t.accent.gamma_multiply(if resp.hovered() { 0.6 } else { 0.3 }));
                    }
                    lw_sample(ui.painter(), Rect::from_min_size(pos2(r.left() + 4.0, r.top()), vec2(40.0, r.height())), lw, t.text);
                    ui.painter().text(
                        pos2(r.left() + 52.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        crate::i18n::t(&lw.name()),
                        crate::theme::body(),
                        t.text,
                    );
                    if resp.clicked() {
                        let v = match lw {
                            Lineweight::Mm100(v) => json!(f64::from(v) / 100.0),
                            _ => json!("Default"),
                        };
                        actions.push(("layer.set", json!({ "name": name, "lineweight": v })));
                        ui.close();
                    }
                }
            });
        });
    // Transparency (commits when the drag or edit ends).
    let tid = egui::Id::unique(("lpm_tr", &name));
    let mut tr = ui.data_mut(|d| d.get_temp::<u8>(tid)).unwrap_or(l.transparency);
    let r = ui.add(egui::DragValue::new(&mut tr).range(0..=90).speed(0.5)).accessible_name(crate::tl!("Transparency"));
    if r.dragged() || r.has_focus() {
        ui.data_mut(|d| d.insert_temp(tid, tr));
    }
    if (r.drag_stopped() || r.lost_focus()) && tr != l.transparency {
        actions.push(("layer.set", json!({ "name": name, "transparency": tr })));
        ui.data_mut(|d| d.remove::<u8>(tid));
    } else if !r.dragged() && !r.has_focus() {
        ui.data_mut(|d| d.remove::<u8>(tid));
    }
    // VP Freeze / VP Color (inside a layout viewport).
    if let Some((h, v)) = vp {
        let vf = v.frozen_layers.iter().any(|f| f.eq_ignore_ascii_case(&name));
        if icons::button(ui, if vf { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze/Thaw in the current viewport", false).clicked() {
            let key = if vf { "thaw" } else { "freeze" };
            actions.push(("vplayer", json!({ "handle": h.hex(), key: [name] })));
        }
        let vc = v.layer_colors.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, c)| *c);
        ui.horizontal(|ui| {
            if let Some(c) = color_button(ui, egui::Id::unique(("lpm_vpcolor", &name)), vc.unwrap_or(l.color), false, 96.0) {
                actions.push(("vplayer", json!({ "handle": h.hex(), "colors": { name.clone(): c.name() } })));
            }
            if vc.is_some() && ui.small_button("×").on_hover_text(crate::tl!("Remove the viewport override")).clicked() {
                actions.push(("vplayer", json!({ "handle": h.hex(), "colors": { name.clone(): Value::Null } })));
            }
        });
    }
    // New VP Freeze.
    let nvf = icons::button(ui, if l.vp_freeze_new { Icon::Snowflake } else { Icon::Sun }, 20.0, "Freeze in new viewports", false);
    {
        // A small "new" mark distinguishes it from the Freeze column.
        let r = nvf.rect;
        ui.painter().rect_filled(Rect::from_min_size(r.right_bottom() - vec2(7.0, 7.0), vec2(6.0, 6.0)), 1.0, t.icon_accent);
    }
    if nvf.clicked() {
        actions.push(("layer.set", json!({ "name": name, "newVpFreeze": !l.vp_freeze_new })));
    }
    // Description (double-click to edit).
    match st.describing.clone() {
        Some((n, mut buf)) if n.eq_ignore_ascii_case(&name) => {
            let r = ui
                .add(egui::TextEdit::singleline(&mut buf).desired_width(200.0).id(egui::Id::unique(("lpm_desc", &name))))
                .accessible_name(crate::tl!("Description"));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            if r.lost_focus() {
                if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && buf != l.description {
                    actions.push(("layer.set", json!({ "name": name, "description": buf })));
                }
                st.describing = None;
            } else {
                st.describing = Some((n, buf));
            }
        }
        _ => {
            let text = if l.description.is_empty() { RichText::new("—").color(t.text_faint) } else { RichText::new(&l.description) };
            let layout = egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Min).with_main_justify(true);
            let r = ui.allocate_ui_with_layout(vec2(200.0, 20.0), layout, |ui| ui.add(egui::Label::new(text).sense(Sense::click()).truncate())).inner;
            if r.on_hover_text(crate::tl!("Double-click to edit the description")).double_clicked() {
                st.describing = Some((name.clone(), l.description.clone()));
            }
        }
    }
}

fn layer_identity(
    ui: &mut egui::Ui,
    l: &Layer,
    cur: &str,
    used: &std::collections::HashSet<String>,
    st: &mut LpmState,
    actions: &mut Vec<(&'static str, Value)>,
) -> String {
    let t = Tokens::get();
    let name = l.name.clone();
    let current = name.eq_ignore_ascii_case(cur);
    let is_used = used.contains(&name.to_ascii_lowercase());
    let selected = st.selected.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&name));
    // Status.
    let (sr, sresp) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
    if selected {
        ui.painter().rect_filled(sr, 2.0, t.accent.gamma_multiply(0.35));
    }
    status_icon(ui.painter(), sr.shrink(2.0), current, is_used);
    let tip = if current {
        "Current layer"
    } else if is_used {
        "Layer contains objects (double-click to make current)"
    } else {
        "Layer is empty (double-click to make current)"
    };
    if sresp.on_hover_text(crate::i18n::t(tip)).double_clicked() {
        actions.push(("layer.current", json!({ "name": name })));
    }
    // Name (double-click or F2-style rename).
    let name_cell_size = vec2(150.0, 20.0);
    match st.renaming.clone() {
        Some((n, mut buf)) if n.eq_ignore_ascii_case(&name) => {
            let r = ui
                .add_sized(name_cell_size, egui::TextEdit::singleline(&mut buf).id(egui::Id::unique(("lpm_rename", &name))))
                .accessible_name(crate::tl!("Name"));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
                r.scroll_to_me(None);
            }
            if r.lost_focus() {
                let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if !cancel && buf.trim() != name && !buf.trim().is_empty() {
                    actions.push(("layer.set", json!({ "name": name, "newName": buf.trim() })));
                    st.selected = Some(buf.trim().to_string());
                }
                st.renaming = None;
            } else {
                st.renaming = Some((n, buf));
            }
        }
        _ => {
            let font = crate::theme::body();
            let text = RichText::new(&name).font(font.clone());
            let r = ui.add_sized(name_cell_size, egui::Button::selectable(selected, (text, egui::Atom::grow())).gap(0.0).truncate());
            let focused = r.has_focus();
            if (r.hovered() || focused)
                && ui.painter().layout_no_wrap(name.clone(), font, t.text).size().x + 2.0 * ui.spacing().button_padding.x > r.rect.width()
            {
                let tooltip = if focused { egui::Tooltip::for_widget(&r) } else { egui::Tooltip::for_enabled(&r) };
                tooltip.show(|ui| ui.add(egui::Label::new(&name).wrap()));
            }
            if r.clicked() {
                st.delete_error = None;
                st.selected = Some(name.clone());
            }
            if r.double_clicked() && name != "0" && !name.eq_ignore_ascii_case("Defpoints") {
                st.renaming = Some((name.clone(), name.clone()));
            }
            r.context_menu(|ui| {
                if ui.button(crate::tl!("Set Current")).clicked() {
                    actions.push(("layer.current", json!({ "name": name })));
                    ui.close();
                }
                if ui.button(crate::tl!("Rename Layer")).clicked() {
                    st.renaming = Some((name.clone(), name.clone()));
                    ui.close();
                }
                if ui.button(crate::tl!("Delete Layer")).clicked() {
                    actions.push(("layer.delete", json!({ "name": name })));
                    ui.close();
                }
            });
        }
    }
    name
}

fn used_layers(d: &cadcraft_doc::Drawing) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    let ents = d.model.iter().chain(d.layouts.iter().flat_map(|l| l.entities.iter())).chain(d.blocks.values().flat_map(|b| b.entities.iter()));
    for e in ents.take(5_000_000) {
        if !set.contains(&e.common.layer.to_ascii_lowercase()) {
            set.insert(e.common.layer.to_ascii_lowercase());
        }
        // Layers proxy graphics draw on are in use too (as in the engine's PURGE scan).
        if let cadcraft_doc::EntityKind::Unknown(u) = &e.kind {
            set.extend(u.graphics.iter().map(|g| g.common.layer.to_ascii_lowercase()));
        }
    }
    set
}

/// Layer search: plain text matches anywhere; `*` / `?` are wildcards.
fn crate_wild(q: &str, name: &str) -> bool {
    if !q.contains('*') && !q.contains('?') {
        return name.contains(q);
    }
    wild(q.as_bytes(), name.as_bytes())
}

fn wild(p: &[u8], t: &[u8]) -> bool {
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        match p.get(pi) {
            Some(b'*') => {
                star = Some(pi);
                pi += 1;
                mark = ti;
            }
            Some(&c) if c == b'?' || Some(&c) == t.get(ti) => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some(s) => {
                    pi = s + 1;
                    mark += 1;
                    ti = mark;
                }
                None => return false,
            },
        }
    }
    p.iter().skip(pi).all(|c| *c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable, by};

    fn manager_harness(mut app: CadApp) -> Harness<'static, CadApp> {
        app.start("ui.dialog.layers");
        Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(&ui.ctx().clone());
                app.ui(ui);
            },
            app,
        )
    }

    #[test]
    fn layer_search() {
        assert!(crate_wild("wal", "walls"));
        assert!(crate_wild("w*s", "walls"));
        assert!(crate_wild("?alls", "walls"));
        assert!(!crate_wild("x*", "walls"));
    }

    #[test]
    fn new_layer_reveals_its_row_through_filters_and_scrolling() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_doc::Drawing::default(), "Layers", None);
        let mut app = CadApp::new(session, crate::Services::default());
        for i in 0..40 {
            app.run("layer.new", json!({ "name": format!("Earlier{i:02}") })).unwrap();
        }
        let mut harness = manager_harness(app);
        harness.get_by_label("All Used Layers").click();
        harness.run();
        harness.get_by_label("Search for layer").focus();
        harness.run();
        harness.get_by_label("Search for layer").type_text("no match");
        harness.run();
        assert_eq!(harness.get_by_label("Search for layer").value().as_deref(), Some("no match"));
        harness.get_by_label("New Layer").click();
        harness.run_steps(8);

        let row = harness.get(by().role(egui::accesskit::Role::TextInput).value("Layer1")).rect();
        let toolbar_bottom = harness.get_by_label("New Layer").rect().bottom();
        let footer_top = harness.get(by().label_contains("Layers displayed:")).rect().top();
        assert!(row.top() > toolbar_bottom && row.bottom() < footer_top, "new layer must appear inside the visible table");
        assert!(!harness.get_by_label("Delete Layer").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Set Current").accesskit_node().is_disabled());
    }

    #[test]
    fn layer_actions_require_selection_and_explain_rejected_deletion() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_doc::Drawing::default(), "Layers", None);
        let mut app = CadApp::new(session, crate::Services::default());
        for name in ["ActiveLayer", "EmptyLayer"] {
            app.run("layer.new", json!({ "name": name })).unwrap();
        }
        let mut harness = manager_harness(app);
        assert!(harness.get_by_label("Delete Layer").accesskit_node().is_disabled());
        assert!(harness.get_by_label("Set Current").accesskit_node().is_disabled());

        harness.get_by_label("ActiveLayer").click();
        harness.run();
        harness.get_by_label("Set Current").click();
        harness.run();
        harness.get_by_label("Delete Layer").click();
        harness.run();
        harness.get_by_label("Could not delete layer (cannot delete layer 0, Defpoints or the current layer)");
        assert!(harness.state().session.doc().unwrap().layer("ActiveLayer").is_some());

        harness.get_by_label("All Used Layers").click();
        harness.run();
        assert!(harness.get_by_label("Delete Layer").accesskit_node().is_disabled());
        assert!(harness.get_by_label("Set Current").accesskit_node().is_disabled());

        harness.get_by_label("All").click();
        harness.run();
        harness.get_by_label("EmptyLayer").click();
        harness.run();
        harness.get_by_label("Delete Layer").click();
        harness.run();
        assert!(harness.state().session.doc().unwrap().layer("EmptyLayer").is_none());
        assert!(harness.get_by_label("Delete Layer").accesskit_node().is_disabled());
        assert!(harness.get_by_label("Set Current").accesskit_node().is_disabled());
    }

    /// Issue #29: just opening the dialog must not grow its window frame after frame.
    #[test]
    fn dialog_keeps_its_height() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_engine::sample::default_sample(), "Bracket", None);
        let mut app = CadApp::new(session, crate::Services::default());
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1600.0, 1000.0));
        let mut heights = Vec::new();
        for _ in 0..30 {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let mut open = true;
                dialog(&mut app, ui.ctx(), &mut open);
            });
            out.textures_delta.clear();
            let id = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("lpm_window"));
            heights.push(ctx.memory(|m| m.area_rect(id.id)).map_or(0.0, |r| r.height()));
        }
        let (first, last) = (heights[5], heights[29]);
        assert!(first > 0.0 && first < 700.0 && (last - first).abs() < 0.5, "window height drifted: {heights:?}");
    }

    #[test]
    fn dragging_the_corner_reveals_more_layers_without_height_drift() {
        let mut session = cadcraft_engine::Session::new();
        session.open_drawing(cadcraft_engine::sample::default_sample(), "Resize", None);
        let mut app = CadApp::new(session, crate::Services::default());
        for i in 0..40 {
            app.run("layer.new", json!({ "name": format!("ResizeLayer{i:02}") })).unwrap();
        }
        let mut harness = manager_harness(app);
        harness.run_steps(6);

        let visible_layers = |h: &Harness<'_, CadApp>| {
            h.output()
                .shapes
                .iter()
                .filter(|entry| {
                    matches!(&entry.shape, egui::Shape::Text(text)
                        if text.galley.text().starts_with("ResizeLayer") && entry.clip_rect.contains_rect(text.visual_bounding_rect()))
                })
                .count()
        };
        let corner =
            |h: &Harness<'_, CadApp>| h.get_by_role_and_label(egui::accesskit::Role::Splitter, "Resize window bottom-right corner").rect().center();
        let before = visible_layers(&harness);
        assert!(before > 0);
        let start = corner(&harness);
        let end = start + vec2(0.0, 220.0);
        harness.hover_at(start);
        harness.run_steps(2);
        harness.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        harness.run_steps(2);
        for step in 1..=4 {
            harness.event(Event::PointerMoved(start.lerp(end, step as f32 / 4.0)));
            harness.run_steps(2);
        }
        harness.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        harness.run_steps(2);
        let released = corner(&harness).y;
        assert!(released > start.y && visible_layers(&harness) > before, "the expanded window should reveal additional rows");
        harness.run_steps(24);
        assert!((corner(&harness).y - released).abs() < 0.5, "the height changed after releasing the corner");
    }
}
