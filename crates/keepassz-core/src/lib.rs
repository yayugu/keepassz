pub mod browser;
pub mod config;
pub mod entry_icon;
pub mod error;
pub mod import;
pub mod passkey;
pub mod password;
pub mod sync;
pub mod template;
pub mod vault;

pub use config::{
    AppConfig, DEFAULT_UI_ZOOM_PERCENT, SavedWindowBounds, SidebarCollapsed, ThemePreference,
    TrayIconStyle, TrayIconTheme, UI_ZOOM_STEPS, normalize_ui_zoom_percent, step_ui_zoom_percent,
};
pub use entry_icon::{
    AUTO_CATEGORY_ICON_IDS, ENTRY_ICON_CUSTOM_DATA_KEY, EntryCategory, EntryIcon, EntryIconChoice,
    MAPPED_SERVICE_ICON_IDS, classify_entry_category, classify_entry_category_with_template,
    detect_card_brand_icon, detect_category_icon_id, detect_category_icon_id_with_template,
    is_card_number_field, resolve_entry_icon, resolve_entry_icon_with_template,
    resolve_service_icon_id,
};
pub use error::{Result, VaultError};
pub use import::{IMPORT_GUIDE_URL, ImportError, ImportReport, ImportSource};
pub use password::{
    PassphraseOptions, PasswordOptions, PasswordStrength, estimate_strength, generate_passphrase,
    generate_password,
};
pub use sync::{
    DROPBOX_REDIRECT_URI, DetectedSyncFolder, DropboxBackend, GOOGLE_DRIVE_SCOPE,
    GOOGLE_REDIRECT_URI, GoogleDriveBackend, OAuthTokens, ONEDRIVE_REDIRECT_URI, ONEDRIVE_SCOPES,
    OneDriveBackend, PendingOAuth, PkcePair, RemoteBrowserItem, RemoteMeta, RemoteVaultFile,
    SYNC_GUIDE_URL, SyncBackend, SyncBackendConfig, SyncBackendKind, SyncError, SyncOutcome,
    SyncProfile, SyncResult, SyncState, SyncedFolderProvider, WebDavBackend, begin_dropbox_oauth,
    begin_google_oauth, begin_onedrive_oauth, build_backend, default_dropbox_app_key,
    default_google_client_id, default_google_client_secret, default_onedrive_client_id,
    detect_synced_folder, open_in_browser, run_dropbox_oauth, run_dropbox_oauth_cancellable,
    run_google_oauth, run_google_oauth_cancellable, run_onedrive_oauth,
    run_onedrive_oauth_cancellable, sync_vault,
};
pub use template::{
    ENTRY_TEMPLATE_CUSTOM_DATA_KEY, EntryTemplate, TemplateEditorField, TemplateFieldSpec,
    same_semantic_field,
};
pub use vault::{
    AttachmentInfo, CategorySummary, CustomField, DraftAttachment, EntryDetail, EntryDraft,
    EntrySummary, FAVORITE_TAG, FIELD_ORDER_CUSTOM_DATA_KEY, GroupSummary, IdentitySuggestion,
    PasskeySummary, SaveReport, SidebarFilter, SidebarSnapshot, SortField, TagSummary,
    TotpSnapshot, Vault, is_email_field_name, is_internal_tag, normalize_totp_uri,
    rank_identity_suggestions, sort_custom_fields, unique_attachment_name,
};
