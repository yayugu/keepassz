use super::*;
use keepassz_core::IMPORT_GUIDE_URL;

/// The exact snapshot the user reviewed. Nothing is written until Create, and
/// replacing the export on disk after selection cannot change what gets saved.
pub(super) struct StagedImport {
    pub vault: Vault,
    pub report: ImportReport,
}

impl StagedImport {
    fn read(path: &Path, expected: ImportSource) -> Result<Self, String> {
        let mut vault = Vault::new("");
        let report = vault
            .import_file(path)
            .map_err(|err| crate::workspace::format_import_error(&err))?;
        if report.source != expected {
            return Err(rust_i18n::t!(
                "unlock.import_mismatch",
                actual = report.source.label(),
                expected = expected.label()
            )
            .into_owned());
        }
        if report.imported == 0 {
            return Err(
                rust_i18n::t!("settings.vault.import_empty", source = expected.label())
                    .into_owned(),
            );
        }
        Ok(Self { vault, report })
    }

    pub fn preview(&self) -> SharedString {
        rust_i18n::t!(
            "unlock.import_preview",
            source = self.report.source.label(),
            count = self.report.imported
        )
        .into_owned()
        .into()
    }
}

struct ExportGuide {
    address: Option<&'static str>,
    anchor: &'static str,
    format: &'static str,
    steps: [&'static str; 2],
}

fn guide(source: ImportSource) -> ExportGuide {
    match source {
        ImportSource::OnePassword => ExportGuide {
            address: None,
            anchor: "1password",
            format: ".1pux",
            steps: ["unlock.export_1p", "unlock.save_1p"],
        },
        ImportSource::Bitwarden => ExportGuide {
            address: None,
            anchor: "bitwarden",
            format: ".zip / .json",
            steps: ["unlock.export_bw", "unlock.save_bw"],
        },
        ImportSource::Chrome => ExportGuide {
            address: Some("chrome://password-manager/settings"),
            anchor: "google-chrome",
            format: ".csv",
            steps: ["unlock.export_chrome", "unlock.save_chrome"],
        },
        ImportSource::Firefox => ExportGuide {
            address: Some("about:logins"),
            anchor: "firefox",
            format: ".csv",
            steps: ["unlock.export_firefox", "unlock.save_firefox"],
        },
        ImportSource::ApplePasswords => ExportGuide {
            address: None,
            anchor: "apple-passwords",
            format: ".csv",
            steps: ["unlock.export_apple", "unlock.save_apple"],
        },
    }
}

impl UnlockView {
    fn choose_export(&mut self, source: ImportSource, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("settings.vault.import_prompt")),
        });
        self.unlocking = true;
        self.error_message = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = match rx.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    cx.background_executor()
                        .spawn(async move { StagedImport::read(&paths[0], source).map(Some) })
                        .await
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err(ts("unlock.import_picker_error")),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.unlocking = false;
                match result {
                    Ok(Some(staged)) => {
                        this.staged_import = Some(staged);
                        this.goto_wizard(WizardStep::CreateDetails, window, cx);
                    }
                    Ok(None) => (),
                    Err(message) => this.error_message = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn help_link(label: &'static str, url: String, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(label)
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .font_medium()
            .text_color(cx.theme().primary)
            .cursor_pointer()
            .hover(|s| s.underline())
            .child(tr(label))
            .child(Icon::new(IconName::ExternalLink).size_3())
            .on_click(cx.listener(move |this, _, _, cx| this.open_migration_help(&url, cx)))
    }

    pub(super) fn render_import_sources(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = theme.secondary_hover;
        let border = theme.border;
        let mut rows = div()
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(border);
        let sources = [
            ImportSource::OnePassword,
            ImportSource::Bitwarden,
            ImportSource::Chrome,
            ImportSource::Firefox,
            ImportSource::ApplePasswords,
        ];
        for (index, source) in sources.into_iter().map(Some).chain([None]).enumerate() {
            let label = source
                .map(|s| SharedString::from(s.label()))
                .unwrap_or_else(|| tr("unlock.import_other"));
            rows = rows.child(
                div()
                    .id(("migration-source", index))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2p5()
                    .when(index > 0, |row| row.border_t_1().border_color(border))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_medium()
                            .child(label),
                    )
                    .child(Icon::new(IconName::ChevronRight).size_4().text_color(muted))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let step = source
                            .map(WizardStep::ImportFile)
                            .unwrap_or(WizardStep::OtherManager);
                        this.goto_wizard(step, window, cx);
                    })),
            );
        }
        let rows =
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(rows)
                .child(div().flex().justify_center().child(Self::help_link(
                    "unlock.export_guide",
                    format!(
                        "{IMPORT_GUIDE_URL}#from-1password-bitwarden-chrome-firefox-apple-passwords"
                    ),
                    cx,
                )));
        self.wizard_card(
            WizardStep::Welcome,
            0,
            4,
            tr("unlock.import_source"),
            None,
            rows,
            cx,
        )
    }

    fn step_number(number: usize, bg: Hsla) -> impl IntoElement {
        div()
            .size(px(22.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(bg)
            .text_xs()
            .font_semibold()
            .child(number.to_string())
    }

    pub(super) fn render_import_file(
        &self,
        source: ImportSource,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ExportGuide {
            address,
            format,
            steps,
            anchor,
        } = guide(source);
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .children(steps.into_iter().enumerate().map(|(index, line)| {
                div()
                    .flex()
                    .gap_3()
                    .child(Self::step_number(index + 1, cx.theme().secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .text_sm()
                            .child(SelectableText::new(line, tr(line)))
                            .when_some(address.filter(|_| index == 0), |col, url| {
                                col.child(
                                    div().flex().child(
                                        div()
                                            .min_w_0()
                                            .rounded_md()
                                            .px_2()
                                            .py_1()
                                            .bg(cx.theme().secondary)
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .text_sm()
                                            .child(SelectableText::new(url, url)),
                                    ),
                                )
                            }),
                    )
            }))
            .child(div().flex().pl(px(34.)).child(Self::help_link(
                "unlock.export_guide",
                format!("{IMPORT_GUIDE_URL}#{anchor}"),
                cx,
            )))
            .child(
                Button::new("choose-export")
                    .primary()
                    .large()
                    .w_full()
                    .disabled(self.unlocking)
                    .icon(if self.unlocking {
                        IconName::LoaderCircle
                    } else {
                        IconName::FolderOpen
                    })
                    .label(if self.unlocking {
                        ts("unlock.check_export")
                    } else {
                        rust_i18n::t!("unlock.choose_export", format = format).into_owned()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_export(source, window, cx)
                    })),
            );
        self.wizard_card(
            WizardStep::ImportSource,
            1,
            4,
            rust_i18n::t!("unlock.import_from", source = source.label()).into_owned(),
            None,
            content,
            cx,
        )
    }

    fn open_migration_help(&mut self, url: &str, cx: &mut Context<Self>) {
        if open_browser_url(url, cx).is_err() {
            self.error_message = Some(
                rust_i18n::t!("unlock.import_link_error", url = IMPORT_GUIDE_URL).into_owned(),
            );
            cx.notify();
        }
    }

    pub(super) fn render_other_manager(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let hover = theme.secondary_hover;
        let step = |number, label: &'static str, icon| {
            div()
                .id(label)
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(Self::step_number(number, theme.secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .font_medium()
                        .child(tr(label)),
                )
                .child(Icon::new(icon).size_4().text_color(theme.muted_foreground))
        };
        let content = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                step(1, "unlock.other_guide", IconName::ExternalLink).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.open_migration_help(&format!("{IMPORT_GUIDE_URL}#for-others"), cx);
                    },
                )),
            )
            .child(
                step(2, "unlock.other_open", IconName::ChevronRight).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.goto_wizard(WizardStep::ExistingSource, window, cx);
                    },
                )),
            );
        self.wizard_card(
            WizardStep::ImportSource,
            0,
            1,
            tr("unlock.other_title"),
            None,
            content,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../keepassz-core/tests/fixtures/import")
            .join(name)
    }

    #[test]
    fn stages_only_matching_exports() {
        for (name, source) in [
            ("1password.1pux", ImportSource::OnePassword),
            ("bitwarden.json", ImportSource::Bitwarden),
            ("bitwarden.zip", ImportSource::Bitwarden),
            ("chrome.csv", ImportSource::Chrome),
            ("firefox.csv", ImportSource::Firefox),
            ("apple_passwords.csv", ImportSource::ApplePasswords),
        ] {
            let staged = StagedImport::read(&fixture(name), source).unwrap();
            assert!(staged.report.imported > 0);
            assert_eq!(staged.report.source, source);
            assert!(staged.preview().contains(source.label()));
        }
        let mismatch = StagedImport::read(&fixture("firefox.csv"), ImportSource::Chrome)
            .err()
            .unwrap();
        assert!(mismatch.contains("Firefox") && mismatch.contains("Google Chrome"));
        assert!(StagedImport::read(&fixture("missing.csv"), ImportSource::Chrome).is_err());
    }

    #[test]
    fn first_encrypted_save_contains_the_reviewed_items() {
        let mut staged = StagedImport::read(&fixture("chrome.csv"), ImportSource::Chrome).unwrap();
        staged.vault.set_name("Migrated");
        let password = SecretString::from(uuid::Uuid::new_v4().to_string());
        let bytes = staged.vault.save_bytes(&password, None).unwrap();
        let reopened = Vault::open_bytes(&bytes, &password, None).unwrap();
        assert_eq!(reopened.name(), "Migrated");
        assert_eq!(reopened.active_count(), staged.report.imported);
    }
}
