//! Drains `Session::ui_requests` after a command runs, so a request the
//! engine queues alongside its result never silently vanishes.
//!
//! Before this module existed, `session.ui_requests` was only ever read
//! inside `CalcApp::save`'s own narrow before/after check — anything
//! else a command pushed (an import warning, `file.close`'s
//! `Dialog("saveChanges")`, `file.options`'s `Dialog("options")`, …)
//! just sat there forever, since nothing else ever looked.
//! [`drain`] is the one place that now does, called from
//! `CalcApp::run_command_id`'s generic dispatch arm right after a
//! command runs (and from `CalcApp::open_path`, for `file.open`'s own
//! `warnings`).
//!
//! `CalcApp::open_with_dialog`/`save_as_with_dialog` already answer
//! `Dialog("open")`/`Dialog("saveAs")` themselves, inline, the
//! moment they run `file.open`/`file.saveAs` with no path — that request
//! never reaches `session.ui_requests` at all, since
//! `CalcApp::command_wants_dialog` truncates it straight back off the
//! queue before returning. [`drain`] answers the same two kinds the same
//! way regardless, for the rarer case of a request still sitting in the
//! queue when something *else* runs (e.g. a catalog id this crate has no
//! special case for, reached through `quadraui-mcp`/`quadraui::control`
//! rather than `run_command_id`).

use gridcraft_engine::UiRequest;
use quadraui::Backend;
use serde_json::Value;

use crate::app::CalcApp;

/// A command's own JSON result carries one of these top-level fields
/// with a number worth telling the user about — `data.removeDuplicates`'s
/// `removed`, and friends. Checked in this order; the first match wins.
const COUNT_FIELDS: &[&str] = &["removed", "replaced", "hiddenRows", "count"];

/// `result`'s own count field, humanised for the status bar — `None`
/// when it carries none of [`COUNT_FIELDS`]. `CalcApp::run_command_id`'s
/// generic dispatch arm is the only caller: the ids this crate special-
/// cases (`edit.paste`/`copy`/`cut`, `file.save`/`open`/`saveAs`/the
/// exports) already report through their own `anyhow::Result<()>`, with
/// nothing left to summarise here.
pub(crate) fn summarize_result(result: &Value) -> Option<String> {
    let obj = result.as_object()?;
    COUNT_FIELDS.iter().find_map(|&field| {
        obj.get(field)
            .and_then(Value::as_i64)
            .map(|n| format!("{}: {n}", humanize_field(field)))
    })
}

/// `"hiddenRows"` → `"Hidden rows"`, `"removed"` → `"Removed"` — split a
/// `camelCase` JSON field name on its capital letters and title-case the
/// first word, the same shape every field in [`COUNT_FIELDS`] has.
fn humanize_field(field: &str) -> String {
    let mut out = String::new();
    for (i, c) in field.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Pop every request `app`'s session has queued and act on it, leaving
/// the queue empty when this returns either way:
///
/// - [`UiRequest::Message`] goes to the status bar
///   (`CalcApp::set_status`).
/// - [`UiRequest::Dialog`] is dispatched by its `kind`:
///   - `"open"`/`"saveAs"` answer it with the backend's file dialogs,
///     the same as `CalcApp::open_with_dialog`/`save_as_with_dialog`
///     (see this module's own doc for why a request of either kind
///     essentially never actually reaches here).
///   - `"saveChanges"` opens the same Save/Don't Save/Cancel
///     confirmation `CalcApp::request_quit` does — the engine's own way
///     of asking before e.g. `file.close` discards a dirty workbook.
///     When `CalcApp::close_or_confirm` left a reissue target for the
///     command that queued this request (`CalcApp::take_pending_reissue`),
///     resolving it re-runs that command with `force: true`
///     (`CalcApp::open_quit_dialog_reissue`) instead of ending the whole
///     process the way the plain `CalcApp::open_quit_dialog` fallback
///     still does for a request with no more context than a title.
///   - Anything else reports `"‹kind› is not available yet"` instead of
///     silently doing nothing.
///
/// A request earlier in the queue that sets the status line doesn't
/// stop a later one from overwriting it — the last request queued wins,
/// same as the engine itself only ever expects one live dialog request
/// to matter at a time.
pub(crate) fn drain(app: &mut CalcApp, backend: &mut dyn Backend) {
    for request in app.take_ui_requests() {
        match request {
            UiRequest::Message(text) => app.set_status(Some(text)),
            UiRequest::Dialog(kind, payload) => match kind.as_str() {
                "open" => {
                    if let Err(e) = app.open_with_dialog(backend) {
                        app.set_status(Some(e.to_string()));
                    }
                }
                "saveAs" => {
                    if let Err(e) = app.save_as_with_dialog(backend) {
                        app.set_status(Some(e.to_string()));
                    }
                }
                "saveChanges" => {
                    let title = payload
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    match app.take_pending_reissue() {
                        Some((id, params)) => app.open_quit_dialog_reissue(title, id, params),
                        None => app.open_quit_dialog(title),
                    }
                }
                other => {
                    app.set_status(Some(format!("\"{other}\" is not available yet")));
                }
            },
            // Neither `EditCell` (F2-start-editing) nor `InsertName`
            // (drop a defined name at the formula caret) nor `OpenUrl`
            // (follow a hyperlink) has a command in this app's own
            // surface that queues one yet — same "say so rather than
            // silently doing nothing" treatment as an unhandled
            // `Dialog` kind above, once one does.
            other @ (UiRequest::EditCell(_) | UiRequest::InsertName(_) | UiRequest::OpenUrl(_)) => {
                app.set_status(Some(format!("{other:?} is not available yet")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `drain`/`summarize_result`'s `CalcApp`-dependent tests
    // (an unknown `Dialog` kind, the queue staying empty after
    // `handle`) live in `app.rs`'s own test module instead: `session`
    // is private to that module, so a test that pushes a `UiRequest`
    // directly onto it, or calls the private `run_command_id`, has to
    // sit there rather than here.

    #[test]
    fn summarize_result_reads_the_first_known_count_field() {
        assert_eq!(
            summarize_result(&serde_json::json!({"removed": 3, "remaining": 7})),
            Some("Removed: 3".to_string())
        );
        assert_eq!(
            summarize_result(&serde_json::json!({"hiddenRows": 2})),
            Some("Hidden rows: 2".to_string())
        );
        assert_eq!(summarize_result(&serde_json::json!({"path": "x"})), None);
        assert_eq!(summarize_result(&serde_json::json!("not an object")), None);
    }
}
