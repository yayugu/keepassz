//! Username / email suggestions in the entry editor.
//!
//! While the Username field or an (unprotected) email custom field is focused, a dropdown under
//! the field offers the usernames and email addresses already used in the vault, most used
//! first, like 1Password's username dropdown. It opens on focusing an empty field and while
//! typing; `↓`/`↑` pick a row, `Enter` or a click fills it in, `Esc` closes only the dropdown
//! (it never cancels the edit), and `↓` reopens it.

use gpui_kit::base::Popup;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{
    Enter as InputEnter, Escape as InputEscape, InputEvent, InputState, MoveDown, MoveUp,
};
use gpui_kit::{
    Anchor, Bounds, Context, Div, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use keepassz_core::{is_email_field_name, rank_identity_suggestions};

use super::{EditorForm, VaultWorkspace};
use crate::ui_helpers::popover_opens_above;

/// Rows shown at most; the dropdown never scrolls.
const SUGGEST_LIMIT: usize = 6;
const SUGGEST_ROW_HEIGHT: f32 = 30.0;
const SUGGEST_PADDING: f32 = 4.0;
/// Upper bound of the dropdown height, used to pick the side it opens on.
const SUGGEST_MAX_HEIGHT: f32 =
    SUGGEST_LIMIT as f32 * SUGGEST_ROW_HEIGHT + 2.0 * SUGGEST_PADDING + 2.0;
/// Field rows pad their label + input column by 10px; the dropdown sits 2px past the row.
const SUGGEST_OFFSET_Y: f32 = 12.0;
/// Border + padding + row inset, so suggestion text starts where the field's text starts.
const SUGGEST_TEXT_INSET: f32 = 1.0 + SUGGEST_PADDING + 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SuggestTarget {
    Username,
    /// A custom field (by row id) whose name means an email address.
    CustomField(u64),
}

pub(super) struct IdentitySuggest {
    target: SuggestTarget,
    items: Vec<String>,
    highlighted: Option<usize>,
}

impl EditorForm {
    /// The input `target` fills and whether it only takes email addresses, while it qualifies.
    fn identity_input(&self, target: SuggestTarget) -> Option<(Entity<InputState>, bool)> {
        match target {
            SuggestTarget::Username => self.show_username.then(|| (self.username.clone(), false)),
            SuggestTarget::CustomField(row_id) => self
                .custom_fields
                .iter()
                .find(|r| r.row_id == row_id)
                .filter(|r| !r.protected && is_email_field_name(&r.name))
                .map(|r| (r.value.clone(), true)),
        }
    }

    fn identity_suggest_for(&self, target: SuggestTarget) -> Option<&IdentitySuggest> {
        self.identity_suggest
            .as_ref()
            .filter(|s| s.target == target)
    }
}

impl VaultWorkspace {
    pub(super) fn on_identity_input_event(
        &mut self,
        target: SuggestTarget,
        state: &Entity<InputState>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Focus => {
                if let Some(form) = &mut self.editor {
                    form.identity_accepted = None;
                }
                if state.read(cx).value().trim().is_empty() {
                    self.open_identity_suggest(target, false, cx);
                }
            }
            InputEvent::Change => {
                let value = state.read(cx).value().to_string();
                let Some(form) = &mut self.editor else { return };
                let just_accepted = form
                    .identity_accepted
                    .take()
                    .is_some_and(|(t, v)| t == target && v == value);
                // Programmatic changes to an unfocused field (Remove Username, ...) never open it.
                if just_accepted || !state.read(cx).focus_handle(cx).is_focused(window) {
                    self.close_identity_suggest(target, cx);
                } else {
                    self.open_identity_suggest(target, false, cx);
                }
            }
            InputEvent::Blur => {
                if let Some(form) = &mut self.editor {
                    form.identity_accepted = None;
                }
                self.close_identity_suggest(target, cx);
            }
            InputEvent::PressEnter { .. } => {}
        }
    }

    /// Shows the suggestions matching the field's text (or closes the dropdown when none do).
    /// Returns whether it is open.
    fn open_identity_suggest(
        &mut self,
        target: SuggestTarget,
        highlight_first: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &mut self.editor else {
            return false;
        };
        let items = match form.identity_input(target) {
            Some((input, emails_only)) => rank_identity_suggestions(
                &form.identity_pool,
                &input.read(cx).value(),
                emails_only,
                SUGGEST_LIMIT,
            ),
            None => Vec::new(),
        };
        let was_open = form.identity_suggest.is_some();
        form.identity_suggest = (!items.is_empty()).then(|| IdentitySuggest {
            target,
            items,
            highlighted: highlight_first.then_some(0),
        });
        let is_open = form.identity_suggest.is_some();
        if is_open || was_open {
            cx.notify();
        }
        is_open
    }

    /// Closes the dropdown if it belongs to `target`; returns whether it was open.
    pub(super) fn close_identity_suggest(
        &mut self,
        target: SuggestTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &mut self.editor else {
            return false;
        };
        if form.identity_suggest_for(target).is_none() {
            return false;
        }
        form.identity_suggest = None;
        cx.notify();
        true
    }

    /// `↓` / `↑`: moves the highlight (wrapping), or `↓` opens the dropdown on the first row.
    fn step_identity_suggest(
        &mut self,
        target: SuggestTarget,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = &mut self.editor else {
            return false;
        };
        let Some(suggest) = form
            .identity_suggest
            .as_mut()
            .filter(|s| s.target == target)
        else {
            return delta > 0 && self.open_identity_suggest(target, true, cx);
        };
        let len = suggest.items.len() as isize;
        suggest.highlighted = Some(match suggest.highlighted {
            None if delta > 0 => 0,
            None => (len - 1) as usize,
            Some(idx) => (idx as isize + delta).rem_euclid(len) as usize,
        });
        cx.notify();
        true
    }

    /// Fills the field with suggestion `idx` and closes the dropdown; returns whether it did.
    fn accept_identity_suggestion(
        &mut self,
        target: SuggestTarget,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.note_activity();
        let Some(form) = &mut self.editor else {
            return false;
        };
        let Some(value) = form
            .identity_suggest_for(target)
            .and_then(|s| s.items.get(idx))
            .cloned()
        else {
            return false;
        };
        let Some((input, _)) = form.identity_input(target) else {
            return false;
        };
        form.identity_suggest = None;
        form.identity_accepted = Some((target, value.clone()));
        // `replace_all` keeps undo history, so Ctrl+Z brings back what was typed.
        input.update(cx, |s, cx| s.replace_all(value, window, cx));
        cx.notify();
        true
    }

    /// Wraps the element holding a suggesting input so `↓ ↑ Enter Esc` reach the dropdown
    /// before the input. GPUI dispatches key bindings before `on_key_down`, and the input
    /// swallows `↑`/`↓` and lets `Esc` through to Cancel Edit, so they are taken in the
    /// capture phase, and only while they act on the dropdown.
    pub(super) fn identity_key_capture(
        &self,
        target: SuggestTarget,
        el: Div,
        cx: &Context<Self>,
    ) -> Div {
        el.capture_action(cx.listener(move |this, _: &MoveDown, _, cx| {
            if this.step_identity_suggest(target, 1, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |this, _: &MoveUp, _, cx| {
            if this.step_identity_suggest(target, -1, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |this, action: &InputEnter, window, cx| {
            let highlighted = this
                .editor
                .as_ref()
                .and_then(|f| f.identity_suggest_for(target))
                .and_then(|s| s.highlighted);
            if !action.secondary
                && let Some(idx) = highlighted
                && this.accept_identity_suggestion(target, idx, window, cx)
            {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |this, _: &InputEscape, _, cx| {
            if this.close_identity_suggest(target, cx) {
                cx.stop_propagation();
            }
        }))
    }

    /// The dropdown for `target`, attached to the field's `.relative()` label + input column
    /// (whose window bounds are `anchor`): below it, or above when it doesn't fit.
    pub(super) fn render_identity_suggest(
        &self,
        form: &EditorForm,
        target: SuggestTarget,
        anchor: Option<Bounds<Pixels>>,
        viewport_h: f32,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let suggest = form.identity_suggest_for(target)?;
        let theme = cx.theme();
        let fg = theme.popover_foreground;
        let hover_bg = theme.list_hover;
        let active_bg = theme.primary;
        let active_fg = theme.primary_foreground;
        let above = popover_opens_above(anchor, SUGGEST_MAX_HEIGHT, viewport_h);

        let rows = suggest.items.iter().enumerate().map(|(idx, value)| {
            let active = suggest.highlighted == Some(idx);
            div()
                .id(SharedString::from(format!("identity-suggest-{idx}")))
                .flex()
                .items_center()
                .h(px(SUGGEST_ROW_HEIGHT))
                .px_3()
                .rounded(px(6.0))
                .cursor_pointer()
                .text_sm()
                .when(active, |el| el.bg(active_bg).text_color(active_fg))
                .when(!active, |el| el.text_color(fg).hover(|s| s.bg(hover_bg)))
                // On mouse down, before the field loses focus to the click.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.accept_identity_suggestion(target, idx, window, cx);
                    }),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(value.clone())),
                )
        });

        let list = div()
            .id("identity-suggest-list")
            .relative()
            .left(px(-SUGGEST_TEXT_INSET))
            .min_w(px(240.0))
            .max_w(px(420.0))
            .flex()
            .flex_col()
            .p(px(SUGGEST_PADDING))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .rounded(px(10.0))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows);

        Some(
            Popup::new("identity-suggest-popup", div())
                .absolute()
                .inset_0()
                .anchor(if above {
                    Anchor::BottomLeft
                } else {
                    Anchor::TopLeft
                })
                .offset(px(SUGGEST_OFFSET_Y))
                .content(list),
        )
    }
}
