/**
 * MAIN-world bootstrap script (run_at: document_start, all_frames: true).
 *
 * 1. WebAuthn (Passkey) interception without inline <script> injection (CSP-safe).
 * 2. Top-Layer (<dialog>.showModal) notification so KeePassZ popover overlays stay on top.
 */

(() => {
  const FLAG = "__kpzMainWorldInstalled";
  if ((window as unknown as Record<string, unknown>)[FLAG]) return;
  (window as unknown as Record<string, unknown>)[FLAG] = true;

  // --- 1. Top-Layer (<dialog>.showModal) observation ---
  if (typeof HTMLDialogElement !== "undefined" && HTMLDialogElement.prototype.showModal) {
    const origShowModal = HTMLDialogElement.prototype.showModal;
    HTMLDialogElement.prototype.showModal = function (): void {
      origShowModal.call(this);
      try {
        document.dispatchEvent(new CustomEvent("kpz:top-layer-changed"));
      } catch {
        // ignore
      }
    };
  }

  // --- 3. WebAuthn (Passkey) interception ---
  if (!navigator.credentials) return;

  const origCreate = navigator.credentials.create?.bind(navigator.credentials);
  const origGet = navigator.credentials.get?.bind(navigator.credentials);

  function toBase64Url(buf: ArrayBuffer | ArrayBufferView): string {
    const bytes =
      buf instanceof ArrayBuffer
        ? new Uint8Array(buf)
        : new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
    let bin = "";
    for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
    return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function fromBase64Url(s: string): ArrayBuffer {
    const pad = s.length % 4 === 0 ? "" : "=".repeat(4 - (s.length % 4));
    const b64 = (s + pad).replace(/-/g, "+").replace(/_/g, "/");
    const bin = atob(b64);
    const arr = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
    return arr.buffer;
  }

  function serializePublicKeyOptions(opts: Record<string, unknown>): Record<string, unknown> {
    const out: Record<string, unknown> = { ...opts };
    if (opts.challenge instanceof ArrayBuffer || ArrayBuffer.isView(opts.challenge)) {
      out.challenge = toBase64Url(opts.challenge as ArrayBuffer);
    }
    if (opts.user && typeof opts.user === "object") {
      const u = { ...(opts.user as Record<string, unknown>) };
      if (u.id instanceof ArrayBuffer || ArrayBuffer.isView(u.id)) {
        u.id = toBase64Url(u.id as ArrayBuffer);
      }
      out.user = u;
    }
    for (const key of ["excludeCredentials", "allowCredentials"]) {
      const list = opts[key];
      if (Array.isArray(list)) {
        out[key] = list.map((item: Record<string, unknown>) => ({
          ...item,
          id:
            item.id instanceof ArrayBuffer || ArrayBuffer.isView(item.id)
              ? toBase64Url(item.id as ArrayBuffer)
              : item.id,
        }));
      }
    }
    return out;
  }

  function hydrateCredential(raw: Record<string, unknown>, isCreate: boolean): PublicKeyCredential {
    const rawId = fromBase64Url(String(raw.rawId ?? raw.id ?? ""));
    const resp = (raw.response ?? {}) as Record<string, unknown>;
    const clientDataJSON = fromBase64Url(String(resp.clientDataJSON ?? ""));

    let responseObj: Record<string, unknown>;
    if (isCreate) {
      const attestationObject = fromBase64Url(String(resp.attestationObject ?? ""));
      const authenticatorData = resp.authenticatorData
        ? fromBase64Url(String(resp.authenticatorData))
        : new ArrayBuffer(0);
      const publicKey = resp.publicKey ? fromBase64Url(String(resp.publicKey)) : null;
      const publicKeyAlgorithm =
        typeof resp.publicKeyAlgorithm === "number" ? resp.publicKeyAlgorithm : -7;
      const transports = Array.isArray(resp.transports) ? resp.transports : ["internal", "hybrid"];
      responseObj = {
        clientDataJSON,
        attestationObject,
        getTransports: () => transports,
        getAuthenticatorData: () => authenticatorData,
        getPublicKey: () => publicKey,
        getPublicKeyAlgorithm: () => publicKeyAlgorithm,
      };
    } else {
      responseObj = {
        clientDataJSON,
        authenticatorData: fromBase64Url(String(resp.authenticatorData ?? "")),
        signature: fromBase64Url(String(resp.signature ?? "")),
        userHandle: resp.userHandle ? fromBase64Url(String(resp.userHandle)) : null,
      };
    }

    const cred = {
      id: String(raw.id ?? ""),
      rawId,
      type: "public-key",
      authenticatorAttachment: raw.authenticatorAttachment ?? "platform",
      response: responseObj,
      getClientExtensionResults: () =>
        ((resp.clientExtensionResults ??
          raw.clientExtensionResults) as AuthenticationExtensionsClientOutputs) ?? {},
      toJSON: () => raw,
    };
    return cred as unknown as PublicKeyCredential;
  }

  // The isolated content script loads later (document_idle) than this one (document_start);
  // a page asking for a passkey as it loads waits for it.
  let contentReady = false;
  const readyWaiters: Array<() => void> = [];
  document.addEventListener("kpz:content-ready", () => {
    contentReady = true;
    for (const fn of readyWaiters.splice(0)) fn();
  });
  function whenContentReady(fn: () => void): void {
    if (contentReady) {
      fn();
      return;
    }
    readyWaiters.push(fn);
    document.dispatchEvent(new CustomEvent("kpz:content-ping"));
  }

  type ExtensionReply = { fallback?: boolean; cancel?: boolean; response?: Record<string, unknown>; error?: string };

  function parseReply(ev: Event): (ExtensionReply & { reqId?: string }) | null {
    const rawDetail = (ev as CustomEvent).detail;
    if (typeof rawDetail === "string") {
      try {
        return JSON.parse(rawDetail);
      } catch {
        return null;
      }
    }
    return rawDetail && typeof rawDetail === "object" ? rawDetail : null;
  }

  /**
   * Sends a WebAuthn request to the content script; `onReply` gets its one answer. Returns a
   * function that stops listening.
   */
  function sendPasskeyRequest(
    kind: "create" | "get",
    publicKey: Record<string, unknown>,
    conditional: boolean,
    onReply: (reply: ExtensionReply) => void,
  ): { reqId: string; stop: () => void } {
    const reqId = `kpz-pk-${Date.now()}-${Math.random().toString(36).slice(2)}`;
    const listener = (ev: Event) => {
      const detail = parseReply(ev);
      if (!detail || detail.reqId !== reqId) return;
      stop();
      onReply(detail);
    };
    const stop = () => document.removeEventListener("kpz:passkey-response", listener);
    document.addEventListener("kpz:passkey-response", listener);
    const serialized = serializePublicKeyOptions(publicKey);
    whenContentReady(() => {
      document.dispatchEvent(
        new CustomEvent("kpz:passkey-request", {
          detail: { reqId, kind, conditional, origin: window.location.origin, publicKey: serialized },
        }),
      );
    });
    return { reqId, stop };
  }

  function requestPasskeyFromExtension(
    kind: "create" | "get",
    publicKey: Record<string, unknown>,
  ): Promise<ExtensionReply> {
    return new Promise((resolve) => {
      const { stop } = sendPasskeyRequest(kind, publicKey, false, resolve);
      setTimeout(() => {
        stop();
        resolve({ fallback: true });
      }, 125_000);
    });
  }

  function abortError(signal: AbortSignal): unknown {
    return signal.reason ?? new DOMException("The operation was aborted.", "AbortError");
  }

  /**
   * `mediation: "conditional"`: the page waits, without a dialog, until the user picks a passkey
   * from autofill. KeePassZ's passkeys are offered in its field menu; with none for this site,
   * the browser's own autofill gets the request.
   */
  function conditionalGet(options: CredentialRequestOptions): Promise<Credential | null> {
    const signal = options.signal;
    if (signal?.aborted) return Promise.reject(abortError(signal));
    return new Promise((resolve, reject) => {
      let settled = false;
      const onAbort = () => {
        if (settled) return;
        settled = true;
        request.stop();
        document.dispatchEvent(new CustomEvent("kpz:passkey-abort", { detail: JSON.stringify({ reqId: request.reqId }) }));
        reject(abortError(signal!));
      };
      const request = sendPasskeyRequest(
        "get",
        options.publicKey as unknown as Record<string, unknown>,
        true,
        (reply) => {
          if (settled) return;
          settled = true;
          signal?.removeEventListener("abort", onAbort);
          if (reply.response && reply.response.errorCode === undefined) {
            resolve(hydrateCredential(reply.response, false));
          } else {
            origGet!(options).then(resolve, reject);
          }
        },
      );
      signal?.addEventListener("abort", onAbort, { once: true });
    });
  }

  if (origCreate) {
    navigator.credentials.create = async (
      options?: CredentialCreationOptions,
    ): Promise<Credential | null> => {
      if (!options?.publicKey) {
        return origCreate(options);
      }
      const res = await requestPasskeyFromExtension(
        "create",
        options.publicKey as unknown as Record<string, unknown>,
      );
      if (res.cancel) {
        throw new DOMException(
          "The operation either timed out or was not allowed.",
          "NotAllowedError",
        );
      }
      if (res.fallback || !res.response || res.response.errorCode !== undefined) {
        return origCreate(options);
      }
      return hydrateCredential(res.response, true);
    };
  }

  if (origGet) {
    navigator.credentials.get = async (
      options?: CredentialRequestOptions,
    ): Promise<Credential | null> => {
      if (!options?.publicKey) {
        return origGet(options);
      }
      if (options.mediation === "conditional") {
        return conditionalGet(options);
      }
      const res = await requestPasskeyFromExtension(
        "get",
        options.publicKey as unknown as Record<string, unknown>,
      );
      if (res.fallback || !res.response || res.response.errorCode !== undefined) {
        return origGet(options);
      }
      return hydrateCredential(res.response, false);
    };
  }
})();
