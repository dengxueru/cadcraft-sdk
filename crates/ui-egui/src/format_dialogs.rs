//! Settings opened by the Format menu and the corresponding bare commands.

use cadcraft_color::{Color, Rgb};
use cadcraft_doc::{Handle, Lineweight};
use egui::{ComboBox, Context, Id, Ui};
use serde_json::{Value, json};

use crate::CadApp;

mod multiline;

pub(super) struct State {
    id: &'static str,
    title: &'static str,
    document: u64,
    settings: Settings,
    error: Option<String>,
    restore_focus: Option<Option<Id>>,
}

enum Settings {
    Color(Color),
    Lineweight(Lineweight),
    PlotStyle { current: Option<String>, choices: Vec<String>, handles: Vec<Handle> },
    Multiline(Box<multiline::Editor>),
}

pub(super) fn route(app: &mut CadApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !params.is_null() || !matches!(id, "color" | "col" | "colour" | "lweight" | "lw" | "lineweight" | "plotstyle" | "mlstyle") {
        return None;
    }
    let drawing = app.session.state().ok()?;
    let document = drawing.uid;
    let header = &drawing.doc.header;
    let current = app.session.current_common();
    let (id, title, settings) = match id {
        "color" | "col" | "colour" => {
            let rgb = header.get("CECOLOR_RGB").and_then(|v| v.as_i64()).and_then(|v| u32::try_from(v).ok());
            ("color", "Color", Settings::Color(rgb.map_or(current.color, |v| Color::True(Rgb::from_u32(v)))))
        }
        "lweight" | "lw" | "lineweight" => ("lweight", "Lineweight", Settings::Lineweight(current.lineweight)),
        "plotstyle" => (
            "plotstyle",
            "Plot style",
            match plot_styles(app) {
                Ok(settings) => settings,
                Err(error) => return Some(Err(error)),
            },
        ),
        "mlstyle" => ("mlstyle", "Multiline Style...", Settings::Multiline(Box::new(multiline::Editor::new(&drawing.doc)))),
        _ => return None,
    };
    app.format_dialog = Some(State { id, title, document, settings, error: None, restore_focus: None });
    app.ui.dialog = Some(id.into());
    Some(Ok(Value::Null))
}

fn plot_styles(app: &mut CadApp) -> Result<Settings, String> {
    let report = app.run("plotstyle", json!({}))?;
    let drawing = app.session.doc().map_err(|e| e.to_string())?;
    let handles = app.session.selection();
    let mut selected = handles.iter().filter_map(|&h| drawing.entity(h)).map(|e| e.common.plot_style.as_str());
    let current = match selected.next() {
        Some(first) => selected.all(|name| name.eq_ignore_ascii_case(first)).then(|| first.to_string()),
        None => report["current"].as_str().map(str::to_string),
    };
    let mut choices = vec!["ByLayer".into(), "ByBlock".into()];
    for name in report["styles"].as_array().into_iter().flatten().filter_map(Value::as_str).chain(current.as_deref()) {
        if !choices.iter().any(|c: &String| c.eq_ignore_ascii_case(name)) {
            choices.push(name.into());
        }
    }
    Ok(Settings::PlotStyle { current, choices, handles })
}

pub(super) fn active(app: &CadApp) -> bool {
    app.format_dialog.as_ref().is_some_and(|state| app.ui.dialog.as_deref() == Some(state.id))
}

pub(super) fn show(app: &mut CadApp, ctx: &Context) -> bool {
    let Some(mut state) = app.format_dialog.take() else { return false };
    if app.ui.dialog.as_deref() != Some(state.id) {
        return false;
    }
    let Some(drawing) = app.session.state().ok().filter(|drawing| drawing.uid == state.document) else {
        app.ui.dialog = None;
        return true;
    };

    let id = Id::unique(("format_settings", state.id));
    let first = state.restore_focus.is_none();
    let restore = state.restore_focus.unwrap_or_else(|| ctx.memory(|m| m.focused()));
    let title = crate::i18n::t(state.title);
    let area = egui::Modal::default_area(id).fade_in(false).accessible_name(title);
    let mut close = crate::framework::escape_pressed(ctx) && !egui::Popup::is_any_open(ctx);
    let mut action = None;
    crate::modal::instant(ctx, id).area(area).show(ctx, |ui| {
        let focus = first && ui.is_visible();
        if focus {
            state.restore_focus = Some(restore);
        }
        ui.set_max_width((ctx.content_rect().width() - 32.0).clamp(280.0, 520.0));
        ui.heading(title);
        let available = (ctx.content_rect().height() - 120.0).max(100.0);
        egui::ScrollArea::vertical().max_height(available).show(ui, |ui| {
            action = match &mut state.settings {
                Settings::Color(current) => {
                    if first {
                        ctx.data_mut(|d| {
                            d.remove_temp::<u8>(id.with("tab"));
                            d.remove_temp::<[u8; 3]>(id.with("rgb"));
                        });
                    }
                    crate::layers::color_palette_with_focus(ui, id, *current, true, focus).map(|c| json!({ "color": c.name() }))
                }
                Settings::Lineweight(current) => {
                    lineweight(ui, current, focus);
                    None
                }
                Settings::PlotStyle { current, choices, .. } => {
                    plot_style(ui, current, choices, focus);
                    None
                }
                Settings::Multiline(editor) => editor.show(ui, &drawing.doc, focus),
            };
        });
        if let Some(error) = &state.error {
            let message = ui.label(error);
            ctx.accesskit_node_builder(message.id, |node| node.set_live(egui::accesskit::Live::Assertive));
        }
        ui.separator();
        ui.horizontal(|ui| {
            match &state.settings {
                Settings::Lineweight(selected) if ui.button(crate::tl!("OK")).clicked() => {
                    let value = match *selected {
                        Lineweight::Mm100(n) => json!(f64::from(n) / 100.0),
                        other => json!(other.name()),
                    };
                    action = Some(json!({ "lineweight": value }));
                }
                Settings::PlotStyle { current, handles, .. } if ui.add_enabled(current.is_some(), egui::Button::new(crate::tl!("OK"))).clicked() => {
                    if handles.iter().any(|&handle| drawing.doc.entity(handle).is_none()) {
                        state.error = Some(crate::tl!("The drawing changed. Close the window and open it again.").into());
                        ctx.request_repaint();
                    } else if let Some(name) = current {
                        let handles: Vec<_> = handles.iter().map(|h| h.hex()).collect();
                        action = Some(json!({ "name": name, "handles": handles }));
                    }
                }
                _ => {}
            }
            let dismiss = match state.settings {
                Settings::Lineweight(_) | Settings::PlotStyle { .. } => crate::tl!("Cancel"),
                _ => crate::tl!("Close"),
            };
            close |= ui.button(dismiss).clicked();
        });
    });
    if !close && let Some(params) = action {
        ctx.request_repaint();
        let style = if state.id == "mlstyle" { params["name"].as_str().map(str::to_string) } else { None };
        let set_current = params["current"].as_bool() == Some(true);
        state.error = match app.run(state.id, params) {
            Ok(result) if state.id == "plotstyle" && result["changed"].as_u64() == Some(0) => {
                Some(crate::tl!("No selected objects accepted the plot style.").into())
            }
            Ok(_) => {
                close = !matches!(state.settings, Settings::Multiline(_));
                if !set_current
                    && let Settings::Multiline(editor) = &mut state.settings
                    && let Ok(drawing) = app.session.doc()
                {
                    editor.applied(drawing, style.as_deref());
                }
                None
            }
            Err(error) => Some(error),
        };
    }
    if close {
        app.ui.dialog = None;
        let id = restore.filter(|&id| ctx.read_response(id).is_some()).unwrap_or_else(crate::framework::drawing_id);
        ctx.memory_mut(|m| m.request_focus(id));
    } else {
        app.format_dialog = Some(state);
    }
    if close || first {
        ctx.request_repaint();
    }
    true
}

fn lineweight(ui: &mut Ui, selected: &mut Lineweight, focus: bool) {
    let name = |value: Lineweight| crate::i18n::t(&value.name()).to_string();
    let label = ui.label(crate::tl!("Lineweight"));
    let control = ComboBox::from_id_salt("current_lineweight").selected_text(name(*selected)).show_ui(ui, |ui| {
        let logical = [Lineweight::ByLayer, Lineweight::ByBlock, Lineweight::Default];
        for value in logical.into_iter().chain(Lineweight::STANDARD.into_iter().map(Lineweight::Mm100)) {
            if ui.selectable_value(selected, value, name(value)).clicked() {
                ui.close();
            }
        }
    });
    let combo = control.response.labelled_by(label.id);
    if focus {
        combo.request_focus();
    }
}

fn plot_style(ui: &mut Ui, selected: &mut Option<String>, choices: &[String], focus: bool) {
    let label = ui.label(crate::tl!("Plot style"));
    let text = selected.as_deref().map(crate::i18n::t).unwrap_or_else(|| crate::tl!("Choose a plot style"));
    let control = ComboBox::from_id_salt("current_plot_style").selected_text(text).show_ui(ui, |ui| {
        for item in choices {
            if ui.selectable_label(selected.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(item)), crate::i18n::t(item)).clicked() {
                *selected = Some(item.clone());
                ui.close();
            }
        }
    });
    let combo = control.response.labelled_by(label.id);
    if focus {
        combo.request_focus();
    }
}
