import { activeLocale, tFor, type Locale } from "../../shared/i18n";
import type { CustomField, EntrySummary, GeneratedRecord, PasswordStrength } from "../../shared/types";

// ui_helpers.rs::strength_color and strength_bar. The native host supplies only
// a rating for saved passwords; never fetch a secret to populate the indicator.
export const strengthStyle: Record<PasswordStrength, { ratio: number; color: string }> = {
  Empty: { ratio: 0, color: "transparent" },
  Weak: { ratio: 22, color: "var(--kpz-strength-weak)" },
  Fair: { ratio: 44, color: "var(--kpz-strength-fair)" },
  Good: { ratio: 66, color: "var(--kpz-strength-good)" },
  Strong: { ratio: 84, color: "var(--kpz-strength-strong)" },
  Fantastic: { ratio: 100, color: "var(--kpz-strength-fantastic)" },
};

/** ui_helpers.rs::classify_custom_field_tier for the unprotected values sent to the popup. */
export function fieldTypography(field: CustomField): string {
  if (field.protected) return "";
  const value = field.value.trim();
  const hasDigit = /[0-9]/.test(value);
  if (hasDigit && /^[0-9 /.:+()-]+$/.test(value)) return "kpz-tabular";
  return hasDigit || /id|user|login|email|key|code|account|license/i.test(field.name) ? "kpz-disambig" : "";
}

// The list/detail split is resizable like the app's (workspace.rs LIST_PANE_* / DETAIL_PANE_MIN_WIDTH),
// in unzoomed popup pixels. The detail pane keeps the app's minimum; the list may go narrower than
// the app's 240px because the popup is only 640px wide.
export const POPUP_LIST_MIN_WIDTH = 200;
export const POPUP_DETAIL_MIN_WIDTH = 300;

export function clampListWidth(width: number, panesWidth: number): number {
  const max = Math.max(POPUP_LIST_MIN_WIDTH, panesWidth - POPUP_DETAIL_MIN_WIDTH);
  return Math.round(Math.min(Math.max(width, POPUP_LIST_MIN_WIDTH), max));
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

/** Generated-password history with the current site's records first (newest first in each). */
export function splitGeneratedHistory(items: GeneratedRecord[], host: string) {
  const sorted = [...items].sort((a, b) => b.usedAt - a.usedAt);
  const site = host ? sorted.filter((r) => r.host === host) : [];
  return { site, other: sorted.filter((r) => !site.includes(r)) };
}

export function usedAgo(time: number, now = Date.now(), locale: Locale = activeLocale()): string {
  const minutes = Math.floor((now - time) / 60_000);
  if (minutes < 1) return tFor(locale, "time.just_now");
  if (minutes < 60) return tFor(locale, "time.minutes_ago", { count: minutes });
  if (minutes < 12 * 60) return tFor(locale, "time.hours_ago", { count: Math.floor(minutes / 60) });
  return new Date(time).toLocaleString(locale, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
}
