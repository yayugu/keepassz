import type { DetectedForm } from "./detector/classifier";
import { containsDeep } from "./detector/dom";

export interface CapturedCredentials {
  url: string;
  title: string;
  ogSiteName?: string;
  applicationName?: string;
  appleAppTitle?: string;
  username: string;
  password: string;
}

function readMetaContent(selector: string): string | undefined {
  const value = document.querySelector(selector)?.getAttribute("content")?.trim();
  return value || undefined;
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
  private boundRoots = new WeakSet<Node>();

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
    if (!this.bound) {
      this.bound = true;
      this.attachRoot(document);
    }
    this.bindFormShadowRoots();
  }

  private attachRoot(root: Document | ShadowRoot): void {
    if (this.boundRoots.has(root)) return;
    this.boundRoots.add(root);
    root.addEventListener("input", this.onInput, true);
    root.addEventListener("submit", this.onSubmit, true);
    root.addEventListener("click", this.onClick as EventListener, true);
    root.addEventListener("pointerdown", this.onPointerDown as EventListener, true);
    root.addEventListener("keydown", this.onKeyDown as EventListener, true);
  }

  /**
   * Native `submit` events are NOT composed across Shadow DOM boundaries, so forms inside
   * open ShadowRoots (e.g. Web Components like `<login-page>`) need listeners on their ShadowRoot.
   */
  private bindFormShadowRoots(): void {
    for (const form of this.getForms()) {
      const nodes: Array<Node | undefined> = [
        form.container,
        form.usernameField,
        form.emailField,
        form.passwordField,
        form.newPasswordField,
        form.submitElement,
      ];
      for (const n of nodes) {
        const root = n?.getRootNode?.();
        if (root instanceof ShadowRoot) {
          this.attachRoot(root);
        }
      }
    }
  }

  private snapshotForm(form: DetectedForm): { username: string; password: string } {
    const username =
      form.usernameField?.value?.trim() || form.emailField?.value?.trim() || "";
    const password =
      form.newPasswordField?.value || form.passwordField?.value || "";
    return { username, password };
  }

  private onInput = (): void => {
    this.bindFormShadowRoots();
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
      title: document.title || "",
      ogSiteName: readMetaContent('meta[property="og:site_name"]'),
      applicationName: readMetaContent('meta[name="application-name"]'),
      appleAppTitle: readMetaContent('meta[name="apple-mobile-web-app-title"]'),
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
    return this.getForms().find(
      (f) =>
        (f.submitElement && containsDeep(f.submitElement, el)) ||
        containsDeep(f.container, el),
    );
  }

  private onPointerDown = (ev: PointerEvent): void => {
    if (ev.button !== 0) return;
    const target = ev.composedPath?.()[0] ?? ev.target;
    if (!(target instanceof Element)) return;

    // First check if target is (or is inside) any detected form's submitElement (including <a> or <div> submit buttons)
    const directSubmitForm = this.getForms().find(
      (f) => f.submitElement && containsDeep(f.submitElement, target),
    );
    if (directSubmitForm) {
      this.armFromForm(directSubmitForm);
      return;
    }

    const btn = target.closest(
      "button, input[type='submit'], input[type='button'], input[type='image'], [role='button']",
    );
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
      (f) =>
        f.container === target ||
        containsDeep(target, f.container) ||
        containsDeep(f.container, target),
    );
    if (form) {
      this.noteIdentifier(form);
      this.emitFromForm(form);
    }
  };

  private onClick = (ev: MouseEvent): void => {
    const target = ev.composedPath?.()[0] ?? ev.target;
    if (!(target instanceof Element)) return;
    const directForm = this.getForms().find(
      (f) => f.submitElement && containsDeep(f.submitElement, target),
    );
    const btn = directForm
      ? directForm.submitElement
      : target.closest("button, input[type='submit'], input[type='button'], [role='button']");
    if (!btn) return;
    const form = directForm ?? this.formFor(btn);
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
