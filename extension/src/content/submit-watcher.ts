import type { DetectedForm } from "./detector/classifier";

export interface CapturedCredentials {
  url: string;
  title: string;
  username: string;
  password: string;
}

/**
 * Watches form submissions and SPA login transitions to prompt saving/updating credentials,
 * while ignoring empty passwords or obviously failed logins.
 */
export class SubmitWatcher {
  private lastTyped = new Map<Element, { username: string; password: string }>();
  private getForms: () => DetectedForm[];
  private onCapture: (creds: CapturedCredentials) => void;
  private bound = false;

  constructor(getForms: () => DetectedForm[], onCapture: (creds: CapturedCredentials) => void) {
    this.getForms = getForms;
    this.onCapture = onCapture;
  }

  start(): void {
    if (this.bound) return;
    this.bound = true;
    document.addEventListener("input", this.onInput, true);
    document.addEventListener("submit", this.onSubmit, true);
    document.addEventListener("click", this.onClick, true);
  }

  private snapshotForm(form: DetectedForm): { username: string; password: string } {
    const username =
      form.usernameField?.value?.trim() || form.emailField?.value?.trim() || "";
    const password =
      form.newPasswordField?.value || form.passwordField?.value || "";
    return { username, password };
  }

  private onInput = (): void => {
    for (const form of this.getForms()) {
      const snap = this.snapshotForm(form);
      if (snap.password.length >= 2) {
        this.lastTyped.set(form.container, snap);
      }
    }
  };

  private emitFromForm(form: DetectedForm): void {
    const snap = this.snapshotForm(form);
    const prev = this.lastTyped.get(form.container);
    const username = snap.username || prev?.username || "";
    const password = snap.password || prev?.password || "";
    if (!password || password.length < 2) return;
    // Skip mismatched confirmation passwords on signup/change forms
    if (
      form.newPasswordField &&
      form.confirmPasswordField &&
      form.confirmPasswordField.value &&
      form.newPasswordField.value !== form.confirmPasswordField.value
    ) {
      return;
    }
    this.lastTyped.delete(form.container);
    this.onCapture({
      url: window.location.href,
      title: document.title || window.location.hostname,
      username,
      password,
    });
  }

  private onSubmit = (ev: Event): void => {
    const target = ev.target as Element | null;
    if (!target) return;
    const form = this.getForms().find(
      (f) => f.container === target || target.contains(f.container) || f.container.contains(target),
    );
    if (form) {
      this.emitFromForm(form);
    }
  };

  private onClick = (ev: MouseEvent): void => {
    const btn = (ev.target as HTMLElement | null)?.closest(
      "button, input[type='submit'], [role='button']",
    );
    if (!btn) return;
    const form = this.getForms().find((f) => f.container.contains(btn) || f.submitElement === btn);
    if (!form) return;
    const snap = this.snapshotForm(form);
    if (!snap.password) return;
    // For SPA forms that don't fire native submit, check shortly after click if password field cleared/disappeared.
    const pwEl = form.newPasswordField ?? form.passwordField;
    setTimeout(() => {
      if (!pwEl?.isConnected) {
        this.emitFromForm(form);
      }
    }, 600);
  };
}
