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
  private onArm: (creds: CapturedCredentials) => void;
  private onIdentifier: (username: string) => void;
  private pageUrl: () => string;
  private lastIdentifier = "";
  private bound = false;

  /**
   * `onArm` gets the credentials a moment before a submit (pointer down on the submit button,
   * Enter in a field): a form that navigates can unload the page before `onCapture`'s message
   * leaves it. `onIdentifier` gets the username sent from the first page of a multi-step
   * login (username first, password on the next page).
   */
  constructor(
    getForms: () => DetectedForm[],
    onCapture: (creds: CapturedCredentials) => void,
    onArm: (creds: CapturedCredentials) => void = () => {},
    onIdentifier: (username: string) => void = () => {},
    pageUrl: () => string = () => window.location.href,
  ) {
    this.getForms = getForms;
    this.onCapture = onCapture;
    this.onArm = onArm;
    this.onIdentifier = onIdentifier;
    this.pageUrl = pageUrl;
  }

  start(): void {
    if (this.bound) return;
    this.bound = true;
    document.addEventListener("input", this.onInput, true);
    document.addEventListener("submit", this.onSubmit, true);
    document.addEventListener("click", this.onClick, true);
    document.addEventListener("pointerdown", this.onPointerDown, true);
    document.addEventListener("keydown", this.onKeyDown, true);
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

  /** Credentials to report for `form`, or null when there is nothing worth saving. */
  private credentialsFor(form: DetectedForm): CapturedCredentials | null {
    const snap = this.snapshotForm(form);
    const prev = this.lastTyped.get(form.container);
    const username = snap.username || prev?.username || "";
    const password = snap.password || prev?.password || "";
    if (!password || password.length < 2) return null;
    // Skip mismatched confirmation passwords on signup/change forms
    if (
      form.newPasswordField &&
      form.confirmPasswordField &&
      form.confirmPasswordField.value &&
      form.newPasswordField.value !== form.confirmPasswordField.value
    ) {
      return null;
    }
    return {
      url: this.pageUrl(),
      title: document.title || window.location.hostname,
      username,
      password,
    };
  }

  private emitFromForm(form: DetectedForm): void {
    const creds = this.credentialsFor(form);
    if (!creds) return;
    this.lastTyped.delete(form.container);
    this.onCapture(creds);
  }

  private armFromForm(form: DetectedForm | undefined): void {
    this.noteIdentifier(form);
    const creds = form && this.credentialsFor(form);
    if (creds) this.onArm(creds);
  }

  /** An identifier-only step being sent: remember who is signing in. */
  private noteIdentifier(form: DetectedForm | undefined): void {
    if (form?.intent !== "login-multistep-user") return;
    const username = (form.usernameField?.value || form.emailField?.value || "").trim();
    if (!username || username === this.lastIdentifier) return;
    this.lastIdentifier = username;
    this.onIdentifier(username);
  }

  private formFor(el: Element): DetectedForm | undefined {
    return this.getForms().find((f) => f.container.contains(el) || f.submitElement === el);
  }

  private onPointerDown = (ev: PointerEvent): void => {
    if (ev.button !== 0) return;
    const target = ev.composedPath?.()[0] ?? ev.target;
    if (!(target instanceof Element)) return;
    const btn = target.closest("button, input[type='submit'], input[type='image'], [role='button']");
    if (!btn) return;
    const form = this.formFor(btn);
    // "Next" on a username-only step is often a plain button.
    this.noteIdentifier(form);
    // Only what submits: the detected submit control, or a submit button of a real <form>.
    const submits = form && (form.submitElement === btn
      || (btn instanceof HTMLButtonElement && btn.type === "submit" && btn.form !== null)
      || (btn instanceof HTMLInputElement && btn.form !== null));
    if (submits) this.armFromForm(form);
  };

  private onKeyDown = (ev: KeyboardEvent): void => {
    if (ev.key !== "Enter" || ev.isComposing) return;
    const target = ev.composedPath?.()[0] ?? ev.target;
    if (target instanceof HTMLInputElement) this.armFromForm(this.formFor(target));
  };

  private onSubmit = (ev: Event): void => {
    const target = ev.target as Element | null;
    if (!target) return;
    const form = this.getForms().find(
      (f) => f.container === target || target.contains(f.container) || f.container.contains(target),
    );
    if (form) {
      this.noteIdentifier(form);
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
