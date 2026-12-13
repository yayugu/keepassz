/**
 * MAIN-world bootstrap script (run_at: document_start, all_frames: true).
 *
 * 1. WebAuthn (Passkey) interception without inline <script> injection (CSP-safe).
 * 2. Closed Shadow DOM observation (Dashlane-style) so login forms inside closed
 *    Web Components are still discoverable.
 * 3. Top-Layer (<dialog>.showModal) notification so KeePassZ popover overlays stay on top.
 */

(() => {
  const FLAG = "__kpzMainWorldInstalled";
  if ((window as unknown as Record<string, unknown>)[FLAG]) return;
  (window as unknown as Record<string, unknown>)[FLAG] = true;

  // --- 1. Closed Shadow DOM observation ---
  const origAttachShadow = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (init: ShadowRootInit): ShadowRoot {
    const root = origAttachShadow.call(this, init);
    if (init && init.mode === "closed") {
      try {
        // Expose on a non-enumerable symbol-like property only when closed inputs exist.
        // We notify the isolated world via a lightweight DOM event on document.
        document.dispatchEvent(new CustomEvent("kpz:closed-shadow-created"));
      } catch {
        // ignore
      }
    }
    return root;
  };

  // --- 2. Top-Layer (<dialog>.showModal) observation ---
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

  function requestPasskeyFromExtension(
    kind: "create" | "get",
    publicKey: Record<string, unknown>,
  ): Promise<{ fallback?: boolean; response?: Record<string, unknown>; error?: string }> {
    return new Promise((resolve) => {
      const reqId = `kpz-pk-${Date.now()}-${Math.random().toString(36).slice(2)}`;
      const onReply = (ev: Event) => {
        const rawDetail = (ev as CustomEvent).detail;
        let detail: {
          reqId?: string;
          fallback?: boolean;
          response?: Record<string, unknown>;
          error?: string;
        } | null = null;
        if (typeof rawDetail === "string") {
          try {
            detail = JSON.parse(rawDetail);
          } catch {
            return;
          }
        } else if (rawDetail && typeof rawDetail === "object") {
          detail = rawDetail as typeof detail;
        }
        if (!detail || detail.reqId !== reqId) return;
        document.removeEventListener("kpz:passkey-response", onReply);
        resolve(detail);
      };
      document.addEventListener("kpz:passkey-response", onReply);
      document.dispatchEvent(
        new CustomEvent("kpz:passkey-request", {
          detail: {
            reqId,
            kind,
            origin: window.location.origin,
            publicKey: serializePublicKeyOptions(publicKey),
          },
        }),
      );
      setTimeout(() => {
        document.removeEventListener("kpz:passkey-response", onReply);
        resolve({ fallback: true });
      }, 125_000);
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
      if (!options?.publicKey || options.mediation === "conditional") {
        return origGet(options);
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
