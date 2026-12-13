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

export interface CustomFieldMapping {
  host: string;
  usernameSelector?: string;
  passwordSelector?: string;
  totpSelector?: string;
  submitSelector?: string;
}

// A 640 × 480 toolbar popup fits the browser's 800 × 600 limit up to 125%.
export const POPUP_ZOOM_STEPS = [90, 100, 110, 125] as const;
export type PopupZoom = (typeof POPUP_ZOOM_STEPS)[number];

export interface ExtensionSettings {
  popupZoom: PopupZoom;
  theme: "system" | "light" | "dark";
  inlineIconMode: "focus" | "always" | "off";
  autoOpenInlineOnFocus: boolean;
  showContextMenu: boolean;
  enablePasskeys: boolean;
  enableSavePrompt: boolean;
  defaultPmPromptDismissed: boolean;
  ignoredHosts: string[];
  customFields: Record<string, CustomFieldMapping>;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  popupZoom: 100,
  theme: "system",
  inlineIconMode: "focus",
  autoOpenInlineOnFocus: true,
  showContextMenu: true,
  enablePasskeys: true,
  enableSavePrompt: true,
  defaultPmPromptDismissed: false,
  ignoredHosts: [],
  customFields: {},
};

export interface GeneratorOptions {
  mode: "random" | "passphrase";
  length: number;
  upper: boolean;
  lower: boolean;
  digits: boolean;
  symbols: boolean;
  words: number;
  separator: string;
}

export const DEFAULT_GENERATOR_OPTIONS: GeneratorOptions = {
  mode: "random",
  length: 20,
  upper: true,
  lower: true,
  digits: true,
  symbols: true,
  words: 5,
  separator: "-",
};

export interface PopupTransientState {
  updatedAt: number;
  query: string;
  filter: string;
  selectedUuid: string | null;
  generatorOpen: boolean;
  generatorOptions: GeneratorOptions;
  generatedHistory: string[];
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
  title: string;
  username: string;
  password: string;
  existingUuid?: string;
  existingTitle?: string;
  existingEntries?: Array<{ uuid: string; title: string; username: string }>;
  createdAt: number;
}

export type FieldKind =
  | "username"
  | "email"
  | "current-password"
  | "new-password"
  | "confirm-password"
  | "otp-single"
  | "otp-digit"
  | "other";

export type FormIntent =
  | "login-standard"
  | "login-multistep-user"
  | "login-multistep-pw"
  | "signup"
  | "change-password"
  | "totp-single"
  | "totp-split"
  | "unknown";
