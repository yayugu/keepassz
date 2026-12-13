import {
  ArrowRight, Ban, Clock, Copy, Crosshair, ExternalLink, Eye, EyeOff, FingerprintPattern,
  Key, Lock, LockOpen, Minus, Paperclip, Plus, RefreshCw, Search, Settings, SlidersVertical, Star, X,
  type LucideIcon,
} from "lucide-preact";

// Match gpui-kit's Lucide glyphs, including the 2-unit stroke at a 24-unit viewBox.
function icon(Glyph: LucideIcon, filled = false) {
  return function ChromeIcon({ size = 15 }: { size?: number }) {
    return <Glyph size={size} aria-hidden="true" fill={filled ? "currentColor" : "none"} />;
  };
}

export const IconMinus = icon(Minus);
export const IconPlus = icon(Plus);
export const IconSearch = icon(Search);
export const IconKey = icon(Key);
export const IconPopout = icon(ExternalLink);
export const IconSettings = icon(Settings);
export const IconLock = icon(Lock);
export const IconUnlock = icon(LockOpen);
export const IconEye = icon(Eye);
export const IconEyeOff = icon(EyeOff);
export const IconCopy = icon(Copy);
export const IconRefresh = icon(RefreshCw);
export const IconBan = icon(Ban);
export const IconCrosshair = icon(Crosshair);
export const IconSliders = icon(SlidersVertical);
export const IconFingerprint = icon(FingerprintPattern);
export const IconClock = icon(Clock);
export const IconPaperclip = icon(Paperclip);
export const IconX = icon(X);
export const IconFillArrow = icon(ArrowRight);
export const IconStar = icon(Star, true);

export function KpzLogoMark({ size = 18 }: { size?: number }) {
  return <span aria-hidden="true" class="kpz-logo" style={{ width: size, height: size }} />;
}
