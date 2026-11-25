use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window, div, hsla,
    prelude::FluentBuilder as _, px,
};
use keepassz_core::{Vault, estimate_strength};
use secrecy::SecretString;

use crate::ui_helpers::strength_badge;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnlockMode {
    Open,
    Create,
}

pub struct UnlockedVault {
    pub path: PathBuf,
    pub vault: Vault,
    pub master_password: SecretString,
    pub keyfile: Option<PathBuf>,
}

pub enum UnlockEvent {
    Unlocked,
    ToggleTheme,
}

pub struct UnlockView {
    mode: UnlockMode,
    recent_vaults: Vec<PathBuf>,
    open_path_input: Entity<InputState>,
    open_password_input: Entity<InputState>,
    open_keyfile_input: Entity<InputState>,
    create_name_input: Entity<InputState>,
    create_path_input: Entity<InputState>,
    create_password_input: Entity<InputState>,
    create_confirm_input: Entity<InputState>,
    error_message: Option<String>,
    pending_unlocked: Option<UnlockedVault>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<UnlockEvent> for UnlockView {}

impl UnlockView {
    pub fn new(
        initial_path: Option<PathBuf>,
        recent_vaults: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default_open = initial_path
            .or_else(|| recent_vaults.first().cloned())
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let default_new_path = default_vault_save_path().display().to_string();

        let mode = if default_open.is_empty() {
            UnlockMode::Create
        } else {
            UnlockMode::Open
        };

        let open_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/vault.kdbx")
                .default_value(default_open)
        });
        let open_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Master password")
        });
        let open_keyfile_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional keyfile path")
        });

        let create_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Personal")
                .default_value("Personal")
        });
        let create_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/new-vault.kdbx")
                .default_value(default_new_path)
        });
        let create_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Choose a strong master password")
        });
        let create_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Confirm master password")
        });

        let sub_open = cx.subscribe_in(&open_password_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_open(window, cx);
            }
        });
        let sub_create_pw =
            cx.subscribe_in(&create_password_input, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
        let sub_create_confirm =
            cx.subscribe_in(&create_confirm_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_create(window, cx);
                }
            });

        // Focus the password field when opening an existing vault.
        if mode == UnlockMode::Open {
            open_password_input.update(cx, |state, cx| state.focus(window, cx));
        }

        Self {
            mode,
            recent_vaults,
            open_path_input,
            open_password_input,
            open_keyfile_input,
            create_name_input,
            create_path_input,
            create_password_input,
            create_confirm_input,
            error_message: None,
            pending_unlocked: None,
            _subscriptions: vec![sub_open, sub_create_pw, sub_create_confirm],
        }
    }

    pub fn take_unlocked(&mut self) -> Option<UnlockedVault> {
        self.pending_unlocked.take()
    }

    fn browse_open_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a KeePass (.kdbx) vault".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_path_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    this.error_message = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_keyfile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a keyfile".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_keyfile_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_create_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_dir = default_vault_save_path()
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&default_dir, Some("Personal.kdbx"));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = rx.await {
                if path.extension().is_none() {
                    path.set_extension("kdbx");
                }
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.create_path_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    this.error_message = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn submit_open(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let path_str = self.open_path_input.read(cx).value().trim().to_string();
        if path_str.is_empty() {
            self.error_message = Some("Please select or enter a .kdbx vault path.".into());
            cx.notify();
            return;
        }
        let path = PathBuf::from(&path_str);
        let password = SecretString::from(self.open_password_input.read(cx).value().to_string());
        let keyfile_str = self.open_keyfile_input.read(cx).value().trim().to_string();
        let keyfile = if keyfile_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(keyfile_str))
        };

        match Vault::open_file(&path, &password, keyfile.as_deref()) {
            Ok(vault) => {
                self.error_message = None;
                self.pending_unlocked = Some(UnlockedVault {
                    path,
                    vault,
                    master_password: password,
                    keyfile,
                });
                cx.emit(UnlockEvent::Unlocked);
            }
            Err(err) => {
                self.error_message = Some(format!("Unable to unlock vault: {err}"));
                cx.notify();
            }
        }
    }

    fn submit_create(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let name = self.create_name_input.read(cx).value().trim().to_string();
        let path_str = self.create_path_input.read(cx).value().trim().to_string();
        let pw = self.create_password_input.read(cx).value().to_string();
        let confirm = self.create_confirm_input.read(cx).value().to_string();

        if path_str.is_empty() {
            self.error_message = Some("Please specify where to save the new .kdbx vault.".into());
            cx.notify();
            return;
        }
        if pw.is_empty() {
            self.error_message = Some("Master password cannot be empty.".into());
            cx.notify();
            return;
        }
        if pw != confirm {
            self.error_message = Some("Master passwords do not match.".into());
            cx.notify();
            return;
        }

        let mut path = PathBuf::from(path_str);
        if path.extension().is_none() {
            path.set_extension("kdbx");
        }
        if path.exists() {
            self.error_message = Some(format!(
                "A file already exists at {}. Choose another path or open it instead.",
                path.display()
            ));
            cx.notify();
            return;
        }

        let vault_name = if name.is_empty() {
            "Personal".to_string()
        } else {
            name
        };
        let vault = Vault::new(vault_name);
        let master = SecretString::from(pw);

        match vault.save_file(&path, &master, None) {
            Ok(()) => {
                self.error_message = None;
                self.pending_unlocked = Some(UnlockedVault {
                    path,
                    vault,
                    master_password: master,
                    keyfile: None,
                });
                cx.emit(UnlockEvent::Unlocked);
            }
            Err(err) => {
                self.error_message = Some(format!("Failed to create vault: {err}"));
                cx.notify();
            }
        }
    }
}

fn default_vault_save_path() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join("Documents").join("Personal.kdbx"))
        .unwrap_or_else(|| PathBuf::from("Personal.kdbx"))
}

impl Render for UnlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_open = self.mode == UnlockMode::Open;
        let is_dark = theme.is_dark();
        let create_pw_strength = estimate_strength(self.create_password_input.read(cx).value().as_ref());

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .p_3()
                    .child(
                        Button::new("unlock-theme-toggle")
                            .ghost()
                            .small()
                            .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(UnlockEvent::ToggleTheme);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(460.0))
                            .p_6()
                            .gap_4()
                            .rounded_xl()
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_md()
                            // Header
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(48.0))
                                            .h(px(48.0))
                                            .rounded_xl()
                                            .bg(hsla(0.58, 0.72, 0.50, 0.14))
                                            .text_color(hsla(0.58, 0.78, 0.48, 1.0))
                                            .child(Icon::new(IconName::Shield).size_6()),
                                    )
                                    .child(div().text_xl().font_semibold().child("KeePassZ"))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("Fast, open-source KDBX password manager"),
                                    ),
                            )
                            // Mode tabs
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(theme.secondary)
                                    .child(
                                        div().flex_1().child(
                                            Button::new("mode-open")
                                                .w_full()
                                                .small()
                                                .when(is_open, |b| b.primary())
                                                .when(!is_open, |b| b.ghost())
                                                .label("Open Vault")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.mode = UnlockMode::Open;
                                                    this.error_message = None;
                                                    this.open_password_input.update(cx, |s, cx| {
                                                        s.focus(window, cx);
                                                    });
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("mode-create")
                                                .w_full()
                                                .small()
                                                .when(!is_open, |b| b.primary())
                                                .when(is_open, |b| b.ghost())
                                                .label("Create New Vault")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.mode = UnlockMode::Create;
                                                    this.error_message = None;
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            )
                            // Open Vault form
                            .when(is_open, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Vault File (.kdbx)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().child(Input::new(
                                                                &self.open_path_input,
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new("browse-vault")
                                                                .outline()
                                                                .label("Browse")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_open_vault(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .when(!self.recent_vaults.is_empty(), |col| {
                                            let recents = self.recent_vaults.clone();
                                            col.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(recents.into_iter().enumerate().map(
                                                        |(idx, path)| {
                                                            let label = path
                                                                .file_name()
                                                                .and_then(|n| n.to_str())
                                                                .unwrap_or("vault.kdbx")
                                                                .to_string();
                                                            let full = path.display().to_string();
                                                            Button::new(SharedString::from(format!(
                                                                "recent-{idx}"
                                                            )))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(IconName::FolderOpen)
                                                            .label(label)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.open_path_input.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.set_value(
                                                                                full.clone(),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    this.open_password_input
                                                                        .update(cx, |s, cx| {
                                                                            s.focus(window, cx);
                                                                        });
                                                                },
                                                            ))
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Master Password"),
                                                )
                                                .child(
                                                    Input::new(&self.open_password_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Keyfile (Optional)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().child(Input::new(
                                                                &self.open_keyfile_input,
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new("browse-keyfile")
                                                                .outline()
                                                                .label("Browse")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_keyfile(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            Button::new("unlock-submit")
                                                .w_full()
                                                .primary()
                                                .icon(IconName::KeyRound)
                                                .label("Unlock Vault")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_open(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Create New Vault form
                            .when(!is_open, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Vault Name"),
                                                )
                                                .child(Input::new(&self.create_name_input)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Save Location (.kdbx)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().child(Input::new(
                                                                &self.create_path_input,
                                                            )),
                                                        )
                                                        .child(
                                                            Button::new("choose-create-path")
                                                                .outline()
                                                                .label("Choose")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_create_path(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(theme.muted_foreground)
                                                                .child("Master Password"),
                                                        )
                                                        .child(strength_badge(create_pw_strength)),
                                                )
                                                .child(
                                                    Input::new(&self.create_password_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(theme.muted_foreground)
                                                        .child("Confirm Master Password"),
                                                )
                                                .child(
                                                    Input::new(&self.create_confirm_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            Button::new("create-submit")
                                                .w_full()
                                                .primary()
                                                .icon(IconName::Plus)
                                                .label("Create & Unlock Vault")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_create(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Error banner
                            .when_some(self.error_message.clone(), |el, err| {
                                el.child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(hsla(0.0, 0.78, 0.50, 0.14))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.72, 0.50, 0.40))
                                        .text_xs()
                                        .text_color(hsla(0.0, 0.75, 0.45, 1.0))
                                        .child(SharedString::from(err)),
                                )
                            }),
                    ),
            )
    }
}
