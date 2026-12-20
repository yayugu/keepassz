import type { LanguageSetting } from "./i18n.generated";

export type { LanguageSetting };

export interface AssociationKey {
  id: string;
  key: string;
  hash?: string;
}

export interface Capabilities {
  connected: boolean;
  associated: boolean;
  vaultUnlocked: boolean;
  vaultName: string;
  appVersion: string;
  kpzProtocolVersion: number;
  error?: string;
}

export interface EntrySummary {
  uuid: string;
  title: string;
  username: string;
  subtitle: string;
  url: string;
  groupName: string;
  groupUuid: string;
  favorite: boolean;
  hasTotp: boolean;
  hasPasskey: boolean;
  attachmentCount?: number;
  iconId: string | null;
  customIconUuid: string | null;
  matchedForUrl: boolean;
  /** `login`, `credit_card`, `note`, … (older hosts omit it). */
  category?: string;
  /** Credit cards only. */
  card?: { last4: string; brand: string } | null;
}

/** A payment card's fill data (`number` and `cvv` only with secrets). */
export interface CardData {
  holder: string;
  number: string;
  last4: string;
  /** `01`..`12` or empty. */
  expMonth: string;
  /** Four digits or empty. */
  expYear: string;
  cvv: string;
  brand: string;
}

/** A username or email address used across the vault (sign-up suggestions). */
export interface IdentitySuggestion {
  value: string;
  isEmail: boolean;
  count: number;
}

/** A passkey offered in the field menu while the page waits for one. */
export interface PasskeyOffer {
  uuid: string;
  title: string;
  username: string;
  rpId: string;
}

export interface TotpSnapshot {
  code: string;
  formatted: string;
  remainingSecs: number;
  periodSecs: number;
}

export interface PasskeySummary {
  rpId: string;
  username: string;
}

export interface CustomField {
  name: string;
  value: string;
  protected: boolean;
}

/** The browser's light/dark mode (`prefers-color-scheme` of a top-level extension or web page). */
export type ColorScheme = "light" | "dark";

export type PasswordStrength = "Empty" | "Weak" | "Fair" | "Good" | "Strong" | "Fantastic";

export interface EntryDetail {
  uuid: string;
  title: string;
  username: string;
  hasPassword: boolean;
  passwordStrength?: PasswordStrength;
  password: string | null;
  url: string;
  additionalUrls: string[];
  notes: string;
  favorite: boolean;
  groupName: string;
  groupUuid: string;
  totp: TotpSnapshot | null;
  passkey: PasskeySummary | null;
  customFields: CustomField[];
  iconId: string | null;
  customIconUuid: string | null;
  category?: string;
  card?: CardData | null;
  /** Whether the entry belongs to the URL asked about (`matchUrl`). */
  matchesUrl?: boolean | null;
}

export type BorderRgba = [number, number, number, number];

export interface IconTile {
  lightBg: string;
  darkBg: string;
  // Older native hosts omit these. An explicit null means a borderless tile.
  lightBorder?: BorderRgba | null;
  darkBorder?: BorderRgba | null;
  selectedBorder?: BorderRgba | null;
}

export interface BuiltinIconAsset extends IconTile {
  svg: string;
  darkSvg: string | null;
}

export interface IconBundle {
  builtin: Record<string, BuiltinIconAsset>;
  custom: Record<string, string>;
  customTile?: IconTile;
}

/** A page input filled with one of the entry's own fields. */
export interface ExtraFieldMapping {
  selector: string;
  /** Custom field name in the entry (matched loosely). */
  field: string;
}

export interface CustomFieldMapping {
  host: string;
  usernameSelector?: string;
  passwordSelector?: string;
  totpSelector?: string;
  submitSelector?: string;
  extraFields?: ExtraFieldMapping[];
}

// A 640 × 480 toolbar popup fits the browser's 800 × 600 limit up to 125%.
export const POPUP_ZOOM_STEPS = [90, 100, 110, 125] as const;
export type PopupZoom = (typeof POPUP_ZOOM_STEPS)[number];

export interface ExtensionSettings {
  popupZoom: PopupZoom;
  theme: "system" | "light" | "dark";
  language: LanguageSetting;
  showInlineIcon: boolean;
  autoOpenInlineOnFocus: boolean;
  showContextMenu: boolean;
  enablePasskeys: boolean;
  enableSavePrompt: boolean;
  /** Answer HTTP Basic/Digest sign-in dialogs with matching logins. */
  fillHttpAuth: boolean;
  defaultPmPromptDismissed: boolean;
  ignoredHosts: string[];
  customFields: Record<string, CustomFieldMapping>;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  popupZoom: 100,
  theme: "system",
  language: "system",
  showInlineIcon: true,
  autoOpenInlineOnFocus: true,
  showContextMenu: true,
  enablePasskeys: true,
  enableSavePrompt: true,
  fillHttpAuth: true,
  defaultPmPromptDismissed: false,
  ignoredHosts: [],
  customFields: {},
};

export interface PopupTransientState {
  updatedAt: number;
  query: string;
  selectedUuid: string | null;
  generatorOpen: boolean;
}

/** A generated password that was copied or filled (`storage.session`, see generated-history.ts). */
export interface GeneratedRecord {
  password: string;
  /** Site of the first use; empty when copied outside a website. */
  host: string;
  createdAt: number;
  usedAt: number;
  filled: boolean;
  /** Entry that holds this password, once it is saved from the browser. */
  savedUuid?: string;
}

/**
 * What the user signed in as on the first page of a multi-step login (username first, password
 * on the next page), per tab: the next page's suggestions and save prompt use it.
 */
export interface MultiStepMemory {
  host: string;
  /** Empty when the username was typed rather than filled from an entry. */
  entryUuid: string;
  username: string;
  timestamp: number;
}

export interface PendingCredentialSave {
  tabId: number;
  origin: string;
  /** Normalized URL to store on the saved login (origin without transient auth query params). */
  url: string;
  /** Raw page URL where the form was submitted (used to detect post-submit navigation). */
  submittedUrl?: string;
  title: string;
  username: string;
  password: string;
  existingUuid?: string;
  siteIcons?: IconBundle & { siteIconId?: string };
  existingEntries?: Array<{ uuid: string; title: string; username: string }>;
  createdAt: number;
}

export type CardFieldKind =
  | "cc-name"
  | "cc-given-name"
  | "cc-family-name"
  | "cc-number"
  | "cc-exp"
  | "cc-exp-month"
  | "cc-exp-year"
  | "cc-csc"
  | "cc-type";

export type FieldKind =
  | "username"
  | "email"
  | "current-password"
  | "new-password"
  | "confirm-password"
  | "otp-single"
  | "otp-digit"
  | CardFieldKind
  | "other";

export type FormIntent =
  | "login-standard"
  | "login-multistep-user"
  | "login-multistep-pw"
  | "signup"
  | "change-password"
  | "totp-single"
  | "totp-split"
  | "credit-card"
  | "unknown";
