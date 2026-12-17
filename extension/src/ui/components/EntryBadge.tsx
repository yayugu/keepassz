import { PAGE_COLORS } from "../../shared/palette";
import type { BorderRgba, IconBundle, IconTile } from "../../shared/types";

interface Props {
  title: string;
  iconId?: string | null;
  customIconUuid?: string | null;
  icons?: IconBundle;
  dark: boolean;
  selected?: boolean;
  size?: number;
}

// Avatar colors live in `src/ui/controls.css` (`--kpz-avatar-0..6-{bg,fg}`).
const AVATAR_PALETTE_COUNT = 7;

// Match the desktop's wrapping usize on 64-bit platforms, even for long titles.
function paletteIndex(title: string, count: number): number {
  let hash = 5381n;
  for (const byte of new TextEncoder().encode(title)) {
    hash = BigInt.asUintN(64, hash * 33n + BigInt(byte));
  }
  return Number(hash % BigInt(count));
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

// entry_icon.rs::emit_apple_squircle: three cubic segments per corner. Use the
// same outline for clipping the whole tile and stroking its 1px inner edge.
const outlines = new Map<number, string>();
function squircle(size: number): string {
  const cached = outlines.get(size);
  if (cached) return cached;
  const radius = size * 0.235;
  const extent = 1.52866483;
  const corners = [
    (u: number, v: number) => [size - u, v],
    (u: number, v: number) => [size - v, size - u],
    (u: number, v: number) => [u, size - v],
    (u: number, v: number) => [v, u],
  ];
  const path = corners.map((map, index) => {
    const p = (u: number, v: number) => map(u * radius, v * radius).join(" ");
    return `${index ? "L" : "M"}${p(extent, 0)}` +
      `C${p(1.08849323, 0)} ${p(0.86840689, 0)} ${p(0.66993427, 0.065496)}` +
      `C${p(0.38409606, 0.15982266)} ${p(0.15982266, 0.38409606)} ${p(0.065496, 0.66993427)}` +
      `C${p(0, 0.86840689)} ${p(0, 1.08849323)} ${p(0, extent)}`;
  }).join("") + "Z";
  outlines.set(size, path);
  return path;
}

function tileBorder(tile: IconTile | undefined, dark: boolean, selected: boolean): BorderRgba | null {
  const border = selected ? tile?.selectedBorder : dark ? tile?.darkBorder : tile?.lightBorder;
  if (border !== undefined) return border;
  // Older hosts have no border metadata. Keep white tiles visible without
  // guessing brand categories from a palette that can change independently.
  if (selected) return [255, 255, 255, 71];
  if (dark) return [255, 255, 255, 36];
  return !tile || tile.lightBg === "#ffffff" ? [17, 24, 44, 26] : null;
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
  const path = squircle(size);
  // Lengths carry their unit: Preact 11 no longer appends `px` to numeric style values.
  const style = { width: `${size}px`, height: `${size}px`, clipPath: `path("${path}")` };
  const custom = customIconUuid && icons?.custom[customIconUuid];
  const asset = !custom && iconId ? icons?.builtin[iconId] : undefined;
  if (custom || asset) {
    const tile = custom ? icons?.customTile : asset;
    const background = dark
      ? tile?.darkBg ?? PAGE_COLORS.tileDarkFallback
      : tile?.lightBg ?? PAGE_COLORS.tileLightFallback;
    const svg = dark && asset?.darkSvg ? asset.darkSvg : asset?.svg;
    const src = custom || `data:image/svg+xml,${encodeURIComponent(svg ?? "")}`;
    const border = tileBorder(tile, dark, selected);
    return (
      <span class="kpz-badge" style={{ ...style, background }}>
        <img src={src} alt="" />
        {border && (
          <svg aria-hidden="true" viewBox={`0 0 ${size} ${size}`} fill="none">
            <path d={path} stroke={`rgb(${border[0]} ${border[1]} ${border[2]} / ${border[3] / 255})`} stroke-width="2" />
          </svg>
        )}
      </span>
    );
  }

  const initials = extractInitials(title);
  const idx = paletteIndex(title, AVATAR_PALETTE_COUNT);
  const [bg, fg] = selected
    ? ["var(--kpz-avatar-sel-bg)", "var(--kpz-on-primary)"]
    : [`var(--kpz-avatar-${idx}-bg)`, `var(--kpz-avatar-${idx}-fg)`];

  return (
    <span
      class="kpz-badge"
      style={{
        ...style,
        background: bg,
        color: fg,
        fontSize: `${size * (isWideScript(initials) ? 0.44 : 0.4)}px`,
      }}
    >
      {initials}
    </span>
  );
}
