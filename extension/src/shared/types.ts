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
  category?: string;
  card?: { last4: string; brand: string } | null;
}

export interface CardData {
  holder: string;
  number: string;
  last4: string;
  expMonth: string;
  expYear: string;
  cvv: string;
  brand: string;
}

export interface IdentitySuggestion {
  value: string;
  isEmail: boolean;
  count: number;
}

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
  matchesUrl?: boolean | null;
}

export type BorderRgba = [number, number, number, number];

export interface IconTile {
  lightBg: string;
  darkBg: string;
  // undefined = legacy host fallback; null = explicitly borderless.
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

export interface ExtraFieldMapping {
  selector: string;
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

export interface GeneratedRecord {
  password: string;
  host: string;
  createdAt: number;
  usedAt: number;
  filled: boolean;
  savedUuid?: string;
}

export interface MultiStepMemory {
  host: string;
  entryUuid: string;
  username: string;
  timestamp: number;
}

export interface PendingCredentialSave {
  tabId: number;
  origin: string;
  url: string;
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
