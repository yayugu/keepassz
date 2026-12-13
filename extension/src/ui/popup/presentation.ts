import type { CustomField, EntrySummary, PasswordStrength } from "../../shared/types";

// ui_helpers.rs::strength_color and strength_bar. The native host supplies only
// a rating for saved passwords; never fetch a secret to populate the indicator.
export const strengthStyle: Record<PasswordStrength, { ratio: number; color: string }> = {
  Empty: { ratio: 0, color: "transparent" },
  Weak: { ratio: 22, color: "hsl(0 78% 55%)" },
  Fair: { ratio: 44, color: "hsl(28.8 85% 52%)" },
  Good: { ratio: 66, color: "hsl(86.4 62% 46%)" },
  Strong: { ratio: 84, color: "hsl(140.4 65% 44%)" },
  Fantastic: { ratio: 100, color: "hsl(140.4 72% 42%)" },
};

/** keepassz-core::estimate_strength for locally generated previews. */
export function estimateStrength(password: string): PasswordStrength {
  if (!password) return "Empty";
  const length = Array.from(password).length;
  let pool = 0;
  if (/[a-z]/.test(password)) pool += 26;
  if (/[A-Z]/.test(password)) pool += 26;
  if (/[0-9]/.test(password)) pool += 10;
  if (/[^a-zA-Z0-9]/.test(password)) pool += 32;
  const bits = length * Math.log2(pool) * Math.max(0.4, new Set(password).size / length);
  if (length < 8 || bits < 36) return "Weak";
  if (bits < 52) return "Fair";
  if (bits < 72) return "Good";
  if (bits < 96) return "Strong";
  return "Fantastic";
}

/** ui_helpers.rs::classify_custom_field_tier for the unprotected values sent to the popup. */
export function fieldTypography(field: CustomField): string {
  if (field.protected) return "";
  const value = field.value.trim();
  const hasDigit = /[0-9]/.test(value);
  if (hasDigit && /^[0-9 /.:+()-]+$/.test(value)) return "kpz-tabular";
  return hasDigit || /id|user|login|email|key|code|account|license/i.test(field.name) ? "kpz-disambig" : "";
}

export interface PopupEntryGroups {
  sections: boolean;
  matches: EntrySummary[];
  favorites: EntrySummary[];
  other: EntrySummary[];
  ordered: EntrySummary[];
}

export function groupPopupEntries(entries: EntrySummary[], query: string): PopupEntryGroups {
  const sections = !query.trim();
  if (!sections) {
    return { sections: false, matches: entries, favorites: [], other: [], ordered: entries };
  }
  const matches: EntrySummary[] = [];
  const favorites: EntrySummary[] = [];
  const other: EntrySummary[] = [];
  for (const entry of entries) {
    if (entry.matchedForUrl) matches.push(entry);
    else if (entry.favorite) favorites.push(entry);
    else other.push(entry);
  }
  return {
    sections: true,
    matches,
    favorites,
    other,
    ordered: [...matches, ...favorites, ...other],
  };
}
