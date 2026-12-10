//! The editable multiline styles of the active drawing. MLSTYLE validates and applies the edits.

use cadcraft_doc::{Drawing, MAX_MLINE_ELEMENTS, MLineCaps, MLineStyle, STANDARD_MLINE_STYLE};
use egui::{ComboBox, Ui};
use serde_json::{Value, json};

pub(super) struct Editor {
    original: MLineStyle,
    draft: MLineStyle,
    new_name: String,
}

impl Editor {
    pub(super) fn new(drawing: &Drawing) -> Self {
        let style = drawing.current_mline_style();
        Self { original: style.clone(), draft: style, new_name: String::new() }
    }

    pub(super) fn applied(&mut self, drawing: &Drawing, preferred: Option<&str>) {
        if let Some(style) = preferred.and_then(|name| drawing.mline_style(name)) {
            self.draft = style.clone();
            if style.name.eq_ignore_ascii_case(self.new_name.trim()) {
                self.new_name.clear();
            }
        } else {
            self.draft = drawing.current_mline_style();
        }
        self.original = self.draft.clone();
    }

    pub(super) fn show(&mut self, ui: &mut Ui, drawing: &Drawing, focus: bool) -> Option<Value> {
        let current = drawing.header.str("CMLSTYLE", STANDARD_MLINE_STYLE);
        let label = ui.label(crate::tl!("Style"));
        let styles = ComboBox::from_id_salt("multiline_style").selected_text(&self.draft.name).show_ui(ui, |ui| {
            for style in &drawing.mline_styles {
                if ui.selectable_label(self.draft.name.eq_ignore_ascii_case(&style.name), &style.name).clicked() {
                    self.original = style.clone();
                    self.draft = style.clone();
                    ui.close();
                }
            }
        });
        let combo = styles.response.labelled_by(label.id);
        if focus {
            combo.request_focus();
        }
        let is_current = current.eq_ignore_ascii_case(&self.draft.name);
        let message = ui.label(crate::tf!("Current style: {style}", style = current));
        ui.ctx().accesskit_node_builder(message.id, |node| node.set_live(egui::accesskit::Live::Polite));
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(!is_current, egui::Button::new(crate::tl!("Set Current"))).clicked() {
                action = Some(json!({ "name": self.draft.name, "current": true }));
            }
            let can_delete = !is_current && !self.draft.name.eq_ignore_ascii_case(STANDARD_MLINE_STYLE);
            if ui.add_enabled(can_delete, egui::Button::new(crate::tl!("Delete"))).clicked() {
                action = Some(json!({ "delete": self.draft.name }));
            }
        });
        ui.separator();
        let draft = &mut self.draft;
        let label = ui.label(crate::tl!("Description"));
        ui.add(egui::TextEdit::singleline(&mut draft.description).char_limit(255)).labelled_by(label.id);
        ui.checkbox(&mut draft.joints, crate::tl!("Show joints"));
        fill(ui, draft);
        ui.horizontal_wrapped(|ui| {
            caps(ui, "Start caps", &mut draft.start_caps);
            caps(ui, "End caps", &mut draft.end_caps);
        });
        elements(ui, draft, drawing);

        if ui.add_enabled(*draft != self.original, egui::Button::new(crate::tl!("Apply"))).clicked() {
            action = Some(changes(draft, &self.original));
        }
        ui.separator();
        let label = ui.label(crate::tl!("New style name"));
        ui.add(egui::TextEdit::singleline(&mut self.new_name).char_limit(31)).labelled_by(label.id);
        let name = self.new_name.trim();
        let duplicate = drawing.mline_style(name).is_some();
        if duplicate {
            ui.label(crate::tl!("A style with this name already exists."));
        }
        if ui.add_enabled(!name.is_empty() && !duplicate, egui::Button::new(crate::tl!("Copy"))).clicked() {
            let mut copy = changes(draft, &self.original);
            copy["name"] = json!(name);
            copy["copyFrom"] = json!(draft.name);
            action = Some(copy);
        }
        action
    }
}

fn changes(draft: &MLineStyle, original: &MLineStyle) -> Value {
    let mut params = json!({ "name": draft.name, "current": false });
    if draft.description != original.description {
        params["description"] = json!(draft.description);
    }
    if draft.joints != original.joints {
        params["joints"] = json!(draft.joints);
    }
    if draft.fill != original.fill {
        params["fill"] = draft.fill.map_or(Value::Bool(false), |c| json!(c.name()));
    }
    for (key, edit, before) in [("startCaps", draft.start_caps, original.start_caps), ("endCaps", draft.end_caps, original.end_caps)] {
        if edit != before {
            params[key] = caps_params(edit);
            // Preserve the stored angle when editing only the cap shapes.
            if edit.angle != before.angle {
                params[key]["angle"] = json!(edit.angle.to_degrees().clamp(10.0, 170.0));
            }
        }
    }
    if draft.elements != original.elements {
        let elements: Vec<_> =
            draft.elements.iter().map(|e| json!({ "offset": e.offset, "color": e.color.name(), "linetype": e.linetype })).collect();
        params["elements"] = json!(elements);
    }
    params
}

fn fill(ui: &mut Ui, style: &mut MLineStyle) {
    ui.horizontal(|ui| {
        let mut enabled = style.fill.is_some();
        if ui.checkbox(&mut enabled, crate::tl!("Fill")).changed() {
            style.fill = enabled.then_some(cadcraft_color::Color::ByLayer);
        }
        if let Some(color) = style.fill.as_mut()
            && let Some(new) = crate::layers::color_button(ui, ui.make_persistent_id("multiline_fill"), *color, true, 110.0)
        {
            *color = new;
        }
    });
}

fn caps(ui: &mut Ui, name: &str, caps: &mut MLineCaps) {
    ui.push_id(name, |ui| {
        ui.vertical(|ui| {
            ui.strong(crate::i18n::t(name));
            ui.checkbox(&mut caps.line, crate::tl!("Line"));
            ui.checkbox(&mut caps.outer_arc, crate::tl!("Outer arc"));
            ui.checkbox(&mut caps.inner_arcs, crate::tl!("Inner arcs"));
            ui.horizontal(|ui| {
                let label = ui.label(crate::tl!("Angle"));
                let mut angle = caps.angle.to_degrees();
                let field = ui.add(egui::DragValue::new(&mut angle).range(10.0..=170.0).suffix("°")).labelled_by(label.id);
                if field.changed() {
                    caps.angle = angle.to_radians();
                }
            });
        });
    });
}

fn caps_params(caps: MLineCaps) -> Value {
    json!({ "line": caps.line, "outerArc": caps.outer_arc, "innerArcs": caps.inner_arcs })
}

fn elements(ui: &mut Ui, style: &mut MLineStyle, drawing: &Drawing) {
    let mut remove = None;
    let count = style.elements.len();
    ui.strong(crate::tl!("Elements"));
    egui::Grid::new("multiline_elements").show(ui, |ui| {
        let offset = ui.label(crate::tl!("Offset"));
        ui.label(crate::tl!("Color"));
        let linetype = ui.label(crate::tl!("Linetype"));
        ui.end_row();
        for (idx, element) in style.elements.iter_mut().enumerate() {
            ui.push_id(idx, |ui| {
                ui.add(egui::DragValue::new(&mut element.offset).speed(0.1)).labelled_by(offset.id);
                if let Some(color) = crate::layers::color_button(ui, ui.make_persistent_id("element_color"), element.color, true, 100.0) {
                    element.color = color;
                }
                ComboBox::from_id_salt("element_linetype")
                    .selected_text(crate::i18n::t(&element.linetype))
                    .show_ui(ui, |ui| {
                        for name in drawing.linetypes.iter().map(|l| l.name.as_str()) {
                            if ui.selectable_label(element.linetype.eq_ignore_ascii_case(name), crate::i18n::t(name)).clicked() {
                                element.linetype = name.into();
                                ui.close();
                            }
                        }
                    })
                    .response
                    .labelled_by(linetype.id);
                if ui.add_enabled(count > 1, egui::Button::new(crate::tl!("Remove"))).clicked() {
                    remove = Some(idx);
                }
            });
            ui.end_row();
        }
    });
    if let Some(idx) = remove {
        style.elements.remove(idx);
    }
    if ui.add_enabled(style.elements.len() < MAX_MLINE_ELEMENTS, egui::Button::new(crate::tl!("Add"))).clicked() {
        style.elements.push(Default::default());
    }
}
