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

const MIN_PASSWORD_LENGTH = 2;
const SPA_SUBMIT_CHECK_DELAY_MS = 600;
const POINTER_ACTION_SELECTOR =
  "button, input[type='submit'], input[type='button'], input[type='image'], [role='button']";
const CLICK_ACTION_SELECTOR =
  "button, input[type='submit'], input[type='button'], [role='button']";

function readMetaContent(selector: string): string | undefined {
  const value = document.querySelector(selector)?.getAttribute("content")?.trim();
  return value || undefined;
}

function hasMismatchedConfirmPassword(form: DetectedForm): boolean {
  return Boolean(
    form.newPasswordField &&
      form.confirmPasswordField?.value &&
      form.newPasswordField.value !== form.confirmPasswordField.value,
  );
}

export class SubmitWatcher {
  private lastTyped = new Map<Element, { username: string; password: string }>();
  private readonly getForms: () => DetectedForm[];
  private readonly onCapture: (creds: CapturedCredentials) => void;
  private readonly onArm: (creds: CapturedCredentials) => void;
  private readonly onIdentifier: (username: string) => void;
  private readonly pageUrl: () => string;
  private lastIdentifier = "";
  private bound = false;
  private boundRoots = new WeakSet<Node>();

  // onArm fires on pointerdown/Enter because navigating forms can unload before the submit message lands.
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

  // Native submit events are not composed across Shadow DOM boundaries.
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
      for (const node of nodes) {
        const root = node?.getRootNode?.();
        if (root instanceof ShadowRoot) this.attachRoot(root);
      }
    }
  }

  private snapshotForm(form: DetectedForm): { username: string; password: string } {
    const username = form.usernameField?.value?.trim() || form.emailField?.value?.trim() || "";
    const password = form.newPasswordField?.value || form.passwordField?.value || "";
    return { username, password };
  }

  private onInput = (): void => {
    this.bindFormShadowRoots();
    for (const form of this.getForms()) {
      const snap = this.snapshotForm(form);
      if (snap.password.length >= MIN_PASSWORD_LENGTH) {
        this.lastTyped.set(form.container, snap);
      }
    }
  };

  private credentialsFor(form: DetectedForm): CapturedCredentials | null {
    const snap = this.snapshotForm(form);
    const prev = this.lastTyped.get(form.container);
    const username = snap.username || prev?.username || "";
    const password = snap.password || prev?.password || "";
    if (password.length < MIN_PASSWORD_LENGTH || hasMismatchedConfirmPassword(form)) {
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

  private noteIdentifier(form: DetectedForm | undefined): void {
    if (form?.intent !== "login-multistep-user") return;
    const username = (form.usernameField?.value || form.emailField?.value || "").trim();
    if (!username || username === this.lastIdentifier) return;
    this.lastIdentifier = username;
    this.onIdentifier(username);
  }

  private findFormBySubmitTarget(target: Element): DetectedForm | undefined {
    return this.getForms().find(
      (f) => f.submitElement && containsDeep(f.submitElement, target),
    );
  }

  private formFor(el: Element): DetectedForm | undefined {
    return this.getForms().find(
      (f) =>
        (f.submitElement && containsDeep(f.submitElement, el)) ||
        containsDeep(f.container, el),
    );
  }

  private isSubmittableButton(btn: Element, form: DetectedForm): boolean {
    return (
      form.submitElement === btn ||
      (btn instanceof HTMLButtonElement && btn.type === "submit" && btn.form !== null) ||
      (btn instanceof HTMLInputElement && btn.form !== null)
    );
  }

  private onPointerDown = (ev: PointerEvent): void => {
    if (ev.button !== 0) return;
    const target = ev.composedPath?.()[0] ?? ev.target;
    if (!(target instanceof Element)) return;

    const directSubmitForm = this.findFormBySubmitTarget(target);
    if (directSubmitForm) {
      this.armFromForm(directSubmitForm);
      return;
    }

    const btn = target.closest(POINTER_ACTION_SELECTOR);
    if (!btn) return;
    const form = this.formFor(btn);
    this.noteIdentifier(form);
    if (form && this.isSubmittableButton(btn, form)) {
      this.armFromForm(form);
    }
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
    const directForm = this.findFormBySubmitTarget(target);
    const btn = directForm ? directForm.submitElement : target.closest(CLICK_ACTION_SELECTOR);
    if (!btn) return;
    const form = directForm ?? this.formFor(btn);
    if (!form) return;
    if (!this.snapshotForm(form).password) return;
    // SPA forms without native submit typically unmount the password field after submission.
    const pwEl = form.newPasswordField ?? form.passwordField;
    setTimeout(() => {
      if (!pwEl?.isConnected) {
        this.emitFromForm(form);
      }
    }, SPA_SUBMIT_CHECK_DELAY_MS);
  };
}
