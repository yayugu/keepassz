import type { EntrySummary, IconBundle } from "../../shared/types";
import { formatPasswordColored } from "../../shared/browser-api";
import { EntryBadge } from "./EntryBadge";
import { IconClock, IconPasskey, IconPaperclip, IconRefresh, IconStar } from "./Icons";

const CARD_BRANDS: Record<string, string> = {
  visa: "Visa",
  mastercard: "Mastercard",
  amex: "American Express",
  jcb: "JCB",
  diners: "Diners Club",
  discover: "Discover",
  unionpay: "UnionPay",
};

/** "Visa •••• 4242" */
export function cardSubtitle(card: { last4: string; brand: string }): string {
  const brand = CARD_BRANDS[card.brand] ?? (card.brand ? card.brand[0].toUpperCase() + card.brand.slice(1) : "Card");
  return card.last4 ? `${brand} •••• ${card.last4}` : brand;
}

export function EntryRow({ entry, icons, dark, selected, onSelect, onFill, quickFill }: {
  entry: EntrySummary;
  icons: IconBundle;
  dark: boolean;
  selected?: boolean;
  onSelect?: () => void;
  onFill: () => void;
  quickFill?: boolean;
}) {
  const subtitle = entry.card ? cardSubtitle(entry.card) : entry.subtitle || entry.username;
  return (
    <div class="kpz-entry-wrap">
      <button
        class="kpz-entry-row"
        data-kpz-item
        aria-pressed={selected}
        onClick={onSelect ?? onFill}
        onDblClick={onSelect ? onFill : undefined}
      >
        <EntryBadge {...entry} dark={dark} icons={icons} selected={selected} size={36} />
        <span class="kpz-grow">
          <span class="kpz-entry-title">
            <span class="kpz-ellipsis">{entry.title}</span>
            {!!entry.attachmentCount && <span title="Attachments"><IconPaperclip size={12} /></span>}
            {entry.hasTotp && <span title="One-time password"><IconClock size={12} /></span>}
            {!onSelect && entry.hasPasskey && <span title="Passkey"><IconPasskey size={12} /></span>}
            {entry.favorite && <span class="kpz-favorite" title="Favorite"><IconStar size={12} /></span>}
          </span>
          {subtitle && <span class="kpz-entry-sub kpz-ellipsis">{subtitle}</span>}
        </span>
      </button>
      {quickFill && (
        <button class="kpz-quick-fill kpz-btn kpz-compact" onClick={onFill} aria-label={`Fill ${entry.title}`}>
          Fill
        </button>
      )}
    </div>
  );
}

export function Countdown({ remaining, period }: { remaining: number; period: number }) {
  const ratio = Math.max(0, Math.min(1, remaining / Math.max(1, period)));
  return (
    <span class={`kpz-countdown kpz-tabular ${remaining <= 5 ? "urgent" : ""}`}>
      {remaining}s
      <span class="kpz-track"><span style={{ width: `${ratio * 100}%` }} /></span>
    </span>
  );
}

export function Password({ value }: { value: string }) {
  return (
    <span class="kpz-mono kpz-password">
      {formatPasswordColored(value).map(({ cls, ch }, i) => <span key={i} class={cls}>{ch}</span>)}
    </span>
  );
}

export function PasswordPreview({ value, onRefresh }: { value: string; onRefresh: () => void }) {
  return (
    <div class="kpz-gen-preview">
      <Password value={value} />
      <button class="kpz-icon-btn" title="Generate another" onClick={onRefresh}>
        <IconRefresh />
      </button>
    </div>
  );
}
