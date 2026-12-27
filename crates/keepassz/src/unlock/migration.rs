use super::*;
use keepassz_core::IMPORT_GUIDE_URL;

/// The exact snapshot the user reviewed. Nothing is written until Create, and
/// replacing the export on disk after selection cannot change what gets saved.
pub(super) struct StagedImport {
    pub vault: Vault,
    pub report: ImportReport,
    pub back_step: WizardStep,
}

impl StagedImport {
    fn read(path: &Path, expected: ImportSource) -> Result<Self, String> {
        let mut vault = Vault::new("");
        let report = vault
            .import_file(path)
            .map_err(|err| crate::workspace::format_import_error(&err))?;
        let matches = if expected == ImportSource::Csv {
            matches!(
                report.source,
                ImportSource::Csv
                    | ImportSource::Chrome
                    | ImportSource::Firefox
                    | ImportSource::ApplePasswords
            )
        } else {
            report.source == expected
        };
        if !matches {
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
        Ok(Self {
            vault,
            report,
            back_step: WizardStep::ImportFile(expected),
        })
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
    addresses: &'static [&'static str],
    anchor: &'static str,
    format: &'static str,
    steps: [&'static str; 2],
}

fn source_row_label(source: ImportSource) -> SharedString {
    match source {
        ImportSource::Chrome => tr("unlock.import_chrome_row"),
        ImportSource::Csv => tr("unlock.import_csv_row"),
        _ => SharedString::from(source.label()),
    }
}

fn guide(source: ImportSource) -> ExportGuide {
    match source {
        ImportSource::OnePassword => ExportGuide {
            addresses: &[],
            anchor: "1password",
            format: ".1pux",
            steps: ["unlock.export_1p", "unlock.save_1p"],
        },
        ImportSource::Bitwarden => ExportGuide {
            addresses: &[],
            anchor: "bitwarden",
            format: ".zip / .json",
            steps: ["unlock.export_bw", "unlock.save_bw"],
        },
        ImportSource::Chrome => ExportGuide {
            addresses: &[
                "chrome://password-manager/settings",
                "edge://wallet/passwords",
            ],
            anchor: "chrome-edge-chromium-browsers",
            format: ".csv",
            steps: ["unlock.export_chrome", "unlock.save_chrome"],
        },
        ImportSource::Firefox => ExportGuide {
            addresses: &["about:logins"],
            anchor: "firefox",
            format: ".csv",
            steps: ["unlock.export_firefox", "unlock.save_firefox"],
        },
        ImportSource::ApplePasswords => ExportGuide {
            addresses: &[],
            anchor: "apple-passwords",
            format: ".csv",
            steps: ["unlock.export_apple", "unlock.save_apple"],
        },
        ImportSource::Csv => ExportGuide {
            addresses: &[],
            anchor: "from-other-password-managers",
            format: ".csv",
            steps: ["unlock.export_csv", "unlock.save_csv"],
        },
    }
}

impl UnlockView {
    fn copy_export_address(
        &mut self,
        url: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
        self.copied_export_url_seq += 1;
        let seq = self.copied_export_url_seq;
        self.copied_export_url = Some((url, seq));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_export_url == Some((url, seq)) {
                    this.copied_export_url = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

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
        let pal = crate::palette::palette(cx.theme().is_dark());
        div()
            .id(label)
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .font_medium()
            .text_color(pal.link)
            .cursor_pointer()
            .hover(move |s| s.text_color(pal.link_hover).underline())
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
            ImportSource::Csv,
        ];
        for (index, source) in sources.into_iter().enumerate() {
            let label = source_row_label(source);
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
                        this.goto_wizard(WizardStep::ImportFile(source), window, cx);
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
                    format!("{IMPORT_GUIDE_URL}#from-1password-bitwarden-browsers"),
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

    fn step_number(number: usize, border: Hsla, fg: Hsla) -> impl IntoElement {
        div()
            .size(px(22.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(border)
            .text_color(fg)
            .text_xs()
            .font_medium()
            .child(number.to_string())
    }

    pub(super) fn render_import_file(
        &self,
        source: ImportSource,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ExportGuide {
            addresses,
            format,
            steps,
            anchor,
        } = guide(source);
        let pal = crate::palette::palette(cx.theme().is_dark());
        let step_border = pal.input_border;
        let pill_bg = pal.card;
        let pill_border = pal.border;
        let muted = pal.muted_fg;
        let fg = pal.fg;
        let mono_font = cx.theme().mono_font_family.clone();
        let success_color = pal.success;
        let copied_url = self.copied_export_url.map(|(u, _)| u);
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .children(steps.into_iter().enumerate().map(|(index, line)| {
                let show_addresses = index == 0 && !addresses.is_empty();
                let mono = mono_font.clone();
                div()
                    .flex()
                    .gap_3()
                    .child(Self::step_number(index + 1, step_border, muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .text_sm()
                            .child(SelectableText::new(line, tr(line)))
                            .when(show_addresses, |col| {
                                col.children(addresses.iter().copied().map(|url| {
                                    let is_copied = copied_url == Some(url);
                                    div().flex().child(
                                        div()
                                            .min_w_0()
                                            .max_w_full()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .rounded_md()
                                            .pl_2p5()
                                            .pr_1()
                                            .py_0p5()
                                            .bg(pill_bg)
                                            .border_1()
                                            .border_color(pill_border)
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .font_family(mono.clone())
                                                    .text_xs()
                                                    .text_color(fg)
                                                    .child(SelectableText::new(url, url)),
                                            )
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "copy-export-addr-{url}"
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .icon(
                                                    Icon::new(if is_copied {
                                                        IconName::Check
                                                    } else {
                                                        IconName::Copy
                                                    })
                                                    .size_3p5()
                                                    .text_color(if is_copied {
                                                        success_color
                                                    } else {
                                                        muted
                                                    }),
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.copy_export_address(url, window, cx);
                                                    },
                                                )),
                                            ),
                                    )
                                }))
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
        let heading = match source {
            ImportSource::Chrome => tr("unlock.import_from_chrome"),
            _ => SharedString::from(
                rust_i18n::t!("unlock.import_from", source = source.label()).into_owned(),
            ),
        };
        self.wizard_card(WizardStep::ImportSource, 1, 4, heading, None, content, cx)
    }

    fn open_migration_help(&mut self, url: &str, cx: &mut Context<Self>) {
        if open_browser_url(url, cx).is_err() {
            self.error_message = Some(
                rust_i18n::t!("unlock.import_link_error", url = IMPORT_GUIDE_URL).into_owned(),
            );
            cx.notify();
        }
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
        assert!(
            mismatch.contains("Firefox") && mismatch.contains("Chrome, Edge & Chromium Browsers")
        );
        assert!(StagedImport::read(&fixture("missing.csv"), ImportSource::Chrome).is_err());

        // "Other (.csv)" (Csv) accepts any CSV export and returns to ImportFile(Csv) on Back.
        let staged_csv = StagedImport::read(&fixture("chrome.csv"), ImportSource::Csv).unwrap();
        assert_eq!(
            staged_csv.back_step,
            WizardStep::ImportFile(ImportSource::Csv)
        );
        assert!(staged_csv.report.imported > 0);
        assert!(StagedImport::read(&fixture("1password.1pux"), ImportSource::Csv).is_err());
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
