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
  theme: "light" | "dark";
  appVersion: string;
  kpzProtocolVersion: number;
  features: string[];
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
  iconId: string | null;
  customIconUuid: string | null;
  matchedForUrl: boolean;
  usageCount: number;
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

export interface EntryDetail {
  uuid: string;
  title: string;
  username: string;
  hasPassword: boolean;
  password: string | null;
  url: string;
  additionalUrls: string[];
  notes: string;
  tags: string[];
  favorite: boolean;
  groupName: string;
  groupUuid: string;
  totp: TotpSnapshot | null;
  passkey: PasskeySummary | null;
  customFields: CustomField[];
  iconId: string | null;
  customIconUuid: string | null;
}

export interface BuiltinIconAsset {
  lightBg: string;
  darkBg: string;
  svg: string;
  darkSvg: string | null;
}

export interface IconBundle {
  builtin: Record<string, BuiltinIconAsset>;
  custom: Record<string, string>;
}

export interface GroupNode {
  name: string;
  uuid: string;
  children: GroupNode[];
}

export interface IgnoredFieldRule {
  host: string;
  selector: string;
}

export interface CustomFieldMapping {
  host: string;
  usernameSelector?: string;
  passwordSelector?: string;
  totpSelector?: string;
  submitSelector?: string;
}

export interface ExtensionSettings {
  theme: "system" | "light" | "dark";
  inlineIconMode: "focus" | "always" | "off";
  autoOpenInlineOnFocus: boolean;
  autoTriggerDesktopUnlock: boolean;
  enablePasskeys: boolean;
  enableSavePrompt: boolean;
  clipboardClearSeconds: number;
  defaultPmPromptDismissed: boolean;
  ignoredHosts: string[];
  ignoredPaths: string[];
  ignoredFields: IgnoredFieldRule[];
  customFields: Record<string, CustomFieldMapping>;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  theme: "system",
  inlineIconMode: "focus",
  autoOpenInlineOnFocus: true,
  autoTriggerDesktopUnlock: true,
  enablePasskeys: true,
  enableSavePrompt: true,
  clipboardClearSeconds: 30,
  defaultPmPromptDismissed: false,
  ignoredHosts: [],
  ignoredPaths: [],
  ignoredFields: [],
  customFields: {},
};

export interface GeneratorOptions {
  mode: "random" | "passphrase" | "pin";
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
