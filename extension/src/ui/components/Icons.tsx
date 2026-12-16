import {
  ArrowLeft, ArrowRight, Ban, Check, ChevronDown, Clock, Copy, CreditCard, Crosshair, EllipsisVertical, ExternalLink,
  Eye, EyeOff, Globe, LockOpen, Mail, Minus, Paperclip, Plus, RefreshCw, Search, Settings, Sparkles, Star, User,
  UserRoundKey, X,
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
export const IconSparkles = icon(Sparkles);
export const IconPopout = icon(ExternalLink);
export const IconSettings = icon(Settings);
export const IconUnlock = icon(LockOpen);
export const IconEye = icon(Eye);
export const IconEyeOff = icon(EyeOff);
export const IconCopy = icon(Copy);
export const IconRefresh = icon(RefreshCw);
export const IconBan = icon(Ban);
export const IconCrosshair = icon(Crosshair);
export const IconMoreVertical = icon(EllipsisVertical);
export const IconPasskey = icon(UserRoundKey);
export const IconClock = icon(Clock);
export const IconPaperclip = icon(Paperclip);
export const IconX = icon(X);
export const IconFillArrow = icon(ArrowRight);
export const IconArrowLeft = icon(ArrowLeft);
export const IconCheck = icon(Check);
export const IconChevronDown = icon(ChevronDown);
export const IconStar = icon(Star, true);
export const IconCard = icon(CreditCard);
export const IconMail = icon(Mail);
export const IconUser = icon(User);
export const IconGlobe = icon(Globe);

export function KpzLogoMark({ size = 18 }: { size?: number }) {
  // Preact 11 sets numeric style values as-is (no implicit `px`), so give lengths their unit.
  return <span aria-hidden="true" class="kpz-logo" style={{ width: `${size}px`, height: `${size}px` }} />;
}
