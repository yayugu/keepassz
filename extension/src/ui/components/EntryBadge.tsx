import type { IconBundle } from "../../shared/types";

interface Props {
  title: string;
  iconId?: string | null;
  customIconUuid?: string | null;
  icons?: IconBundle;
  dark: boolean;
  selected?: boolean;
  size?: number;
}

// Exact match to crates/keepassz/src/ui_helpers.rs::palette_for_title
const DARK_PALETTES: [string, string][] = [
  ["hsla(208.8, 65%, 56%, 0.22)", "hsl(208.8, 85%, 76%)"], // Blue
  ["hsla(147.6, 58%, 48%, 0.22)", "hsl(147.6, 72%, 70%)"], // Emerald
  ["hsla(273.6, 58%, 60%, 0.22)", "hsl(273.6, 80%, 78%)"], // Violet
  ["hsla(28.8, 76%, 54%, 0.22)", "hsl(28.8, 90%, 74%)"], // Amber
  ["hsla(342, 68%, 58%, 0.22)", "hsl(342, 84%, 76%)"], // Rose
  ["hsla(183.6, 64%, 48%, 0.22)", "hsl(183.6, 78%, 72%)"], // Cyan
  ["hsla(234, 60%, 60%, 0.22)", "hsl(234, 82%, 78%)"], // Indigo
];

const LIGHT_PALETTES: [string, string][] = [
  ["hsla(208.8, 70%, 52%, 0.16)", "hsl(208.8, 72%, 40%)"], // Blue
  ["hsla(147.6, 62%, 45%, 0.16)", "hsl(147.6, 66%, 32%)"], // Emerald
  ["hsla(273.6, 58%, 56%, 0.16)", "hsl(273.6, 58%, 42%)"], // Violet
  ["hsla(25.2, 78%, 52%, 0.16)", "hsl(25.2, 76%, 40%)"], // Amber
  ["hsla(342, 68%, 54%, 0.16)", "hsl(342, 68%, 42%)"], // Rose
  ["hsla(183.6, 68%, 46%, 0.16)", "hsl(183.6, 70%, 34%)"], // Cyan
  ["hsla(234, 62%, 56%, 0.16)", "hsl(234, 62%, 42%)"], // Indigo
];

function djb2Hash(s: string): number {
  const bytes = new TextEncoder().encode(s);
  let hash = 5381;
  for (let i = 0; i < bytes.length; i++) {
    hash = ((hash * 33) + bytes[i]) >>> 0;
  }
  return hash;
}

function isWideScript(ch: string): boolean {
  const cp = ch.codePointAt(0) ?? 0;
  return (
    (cp >= 0x3040 && cp <= 0x30ff) ||
    (cp >= 0x31f0 && cp <= 0x31ff) ||
    (cp >= 0x3400 && cp <= 0x4dbf) ||
    (cp >= 0x4e00 && cp <= 0x9fff) ||
    (cp >= 0xac00 && cp <= 0xd7af) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xff66 && cp <= 0xff9f)
  );
}

/** Exact match to crates/keepassz/src/ui_helpers.rs::extract_initials ("Ga", "Gb", "Kt", "三"). */
function extractInitials(title: string): string {
  const words = title
    .trim()
    .split(/\s+/)
    .map((w) => Array.from(w).filter((c) => /[\p{L}\p{N}]/u.test(c)).join(""))
    .filter(Boolean);

  if (words.length === 0) {
    const first = Array.from(title.trim())[0];
    return first ? first.toUpperCase() : "?";
  }

  const firstChars = Array.from(words[0]);
  const first = firstChars[0];
  if (isWideScript(first)) return first;

  const secondFromNext = words[1] ? Array.from(words[1])[0] : undefined;
  const second =
    (secondFromNext && !isWideScript(secondFromNext) ? secondFromNext : undefined) ??
    (firstChars[1] && !isWideScript(firstChars[1]) ? firstChars[1] : undefined);

  let out = first.toUpperCase();
  if (second) {
    if (/^[A-Za-z]$/.test(first) && /^[A-Za-z]$/.test(second)) {
      out += second.toLowerCase();
    } else {
      out += second;
    }
  }
  return out;
}

export function EntryBadge({
  title,
  iconId,
  customIconUuid,
  icons,
  dark,
  selected = false,
  size = 28,
}: Props) {
  const radius = Math.round(size * 0.24);
  const style = {
    width: `${size}px`,
    height: `${size}px`,
    borderRadius: `${radius}px`,
    fontSize: `${Math.round(size * 0.4)}px`,
  };

  if (customIconUuid && icons?.custom[customIconUuid]) {
    return (
      <span class="kpz-badge" style={{ ...style, background: dark ? "#2c2f38" : "#ffffff" }}>
        <img src={icons.custom[customIconUuid]} alt="" />
      </span>
    );
  }

  if (iconId && icons?.builtin[iconId]) {
    const asset = icons.builtin[iconId];
    const bg = dark ? asset.darkBg : asset.lightBg;
    const svg = dark && asset.darkSvg ? asset.darkSvg : asset.svg;
    return (
      <span
        class="kpz-badge"
        style={{ ...style, background: bg }}
        dangerouslySetInnerHTML={{ __html: svg }}
      />
    );
  }

  const initials = extractInitials(title);
  const palettes = dark ? DARK_PALETTES : LIGHT_PALETTES;
  const [bg, fg] = selected
    ? ["rgba(255, 255, 255, 0.22)", "#ffffff"]
    : palettes[djb2Hash(title) % palettes.length];

  return (
    <span
      class="kpz-badge"
      style={{
        ...style,
        background: bg,
        color: fg,
      }}
    >
      {initials}
    </span>
  );
}

export function TotpRing({
  remaining,
  period = 30,
  size = 20,
}: {
  remaining: number;
  period?: number;
  size?: number;
}) {
  const r = (size - 3.5) / 2;
  const circ = 2 * Math.PI * r;
  const ratio = Math.max(0, Math.min(1, remaining / Math.max(1, period)));
  const offset = circ * (1 - ratio);
  const urgent = remaining <= 5;
  const color = urgent ? "var(--kpz-danger)" : "var(--kpz-ring)";

  return (
    <span
      style={{
        display: "inline-flex",
        alignItems: "center",
        gap: "5px",
        fontSize: "11.5px",
        color: urgent ? "var(--kpz-danger)" : "var(--kpz-text-muted)",
        fontFeatureSettings: '"tnum" 1, "zero" 1, "ss02" 1',
      }}
    >
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`}>
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke="var(--kpz-border)"
          stroke-width="2.2"
        />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke={color}
          stroke-width="2.2"
          stroke-dasharray={circ}
          stroke-dashoffset={offset}
          stroke-linecap="round"
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
        />
      </svg>
      <span>{remaining}s</span>
    </span>
  );
}
