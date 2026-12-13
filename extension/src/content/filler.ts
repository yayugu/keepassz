import type { DetectedForm } from "./detector/classifier";

const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
  HTMLInputElement.prototype,
  "value",
)?.set;

/**
 * Framework-safe value injection (React, Vue, Angular, Svelte controlled inputs).
 */
export function setInputValueSafely(input: HTMLInputElement, value: string): void {
  if (input.disabled || input.readOnly) return;

  input.focus({ preventScroll: true });

  if (nativeInputValueSetter) {
    nativeInputValueSetter.call(input, value);
  } else {
    input.value = value;
  }

  // React 16+ internal _valueTracker invalidation
  const tracker = (input as unknown as { _valueTracker?: { setValue: (v: string) => void } })
    ._valueTracker;
  if (tracker) {
    tracker.setValue("");
  }

  try {
    input.dispatchEvent(
      new InputEvent("beforeinput", {
        bubbles: true,
        cancelable: true,
        composed: true,
        data: value,
        inputType: "insertReplacementText",
      }),
    );
  } catch {
    // older environments
  }

  input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  input.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
}

export function fillSplitOtp(fields: HTMLInputElement[], code: string): boolean {
  const digits = code.replace(/\s+/g, "").slice(0, fields.length);
  if (!digits) return false;
  for (let i = 0; i < digits.length && i < fields.length; i++) {
    setInputValueSafely(fields[i], digits[i]);
  }
  return true;
}

const EMAIL_VALUE_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

export function looksLikeEmailAddress(value: string): boolean {
  return EMAIL_VALUE_RE.test(value.trim());
}

function pickIdentifierField(
  form: DetectedForm,
  username: string,
  targetInput?: HTMLInputElement,
): HTMLInputElement | undefined {
  const { usernameField, emailField } = form;
  if (!usernameField && !emailField) return undefined;
  if (!emailField || usernameField === emailField) return usernameField ?? emailField;
  if (!usernameField) return emailField;

  if (targetInput === emailField) return emailField;
  if (targetInput === usernameField) return usernameField;
  return looksLikeEmailAddress(username) ? emailField : usernameField;
}

export function fillFormCredentials(
  form: DetectedForm,
  creds: { username?: string; password?: string; totp?: string },
  options: { targetInput?: HTMLInputElement } = {},
): boolean {
  let filled = false;

  if (form.totpSplitFields && creds.totp) {
    filled = fillSplitOtp(form.totpSplitFields, creds.totp) || filled;
  }
  if (form.totpField && creds.totp) {
    setInputValueSafely(form.totpField, creds.totp);
    filled = true;
  }
  if (creds.username) {
    const targetUserField = pickIdentifierField(form, creds.username, options.targetInput);
    if (targetUserField) {
      setInputValueSafely(targetUserField, creds.username);
      filled = true;
    }
  }
  const pwField =
    form.passwordField ??
    (form.intent !== "change-password" && !form.confirmPasswordField
      ? form.newPasswordField
      : undefined);
  if (pwField && creds.password) {
    setInputValueSafely(pwField, creds.password);
    filled = true;
  }
  return filled;
}

export function fillNewPassword(form: DetectedForm, password: string): boolean {
  let filled = false;
  if (form.newPasswordField) {
    setInputValueSafely(form.newPasswordField, password);
    filled = true;
  }
  if (form.confirmPasswordField) {
    setInputValueSafely(form.confirmPasswordField, password);
    filled = true;
  }
  if (!filled && form.passwordField) {
    setInputValueSafely(form.passwordField, password);
    filled = true;
  }
  return filled;
}
