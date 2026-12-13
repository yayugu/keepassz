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
