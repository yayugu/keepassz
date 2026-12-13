import {
  type BoxKeyPair,
  decryptBox,
  encryptBox,
  fromBase64,
  generateKeyPair,
  incrementNonce,
  randomClientId,
  randomNonce,
  toBase64,
} from "../shared/crypto";
import { loadAssociations, upsertAssociation } from "../shared/storage";
import type {
  AssociationKey,
  BuiltinIconAsset,
  Capabilities,
  EntryDetail,
  EntrySummary,
  GeneratorOptions,
  IconBundle,
} from "../shared/types";

export const KPZ_HOST_NAME = "org.keepassz.keepassz_browser";
export const KPXC_FALLBACK_HOST_NAME = "org.keepassxc.keepassxc_browser";

interface PendingRequest {
  action: string;
  expectedNonce: string;
  resolve: (value: Record<string, unknown>) => void;
  reject: (err: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

type EventListener = (event: "locked" | "unlocked" | "disconnected") => void;

export class NativeClient {
  private port: chrome.runtime.Port | null = null;
  private clientId = randomClientId();
  private keyPair: BoxKeyPair = generateKeyPair();
  private serverPublicKey: Uint8Array | null = null;
  private associated = false;
  private connecting: Promise<void> | null = null;
  private pending: PendingRequest[] = [];
  private listeners = new Set<EventListener>();
  private iconCache: IconBundle = { builtin: {}, custom: {} };
  private lastError: string | undefined;

  onEvent(fn: EventListener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(ev: "locked" | "unlocked" | "disconnected"): void {
    for (const fn of this.listeners) {
      try {
        fn(ev);
      } catch {
        // ignore listener errors
      }
    }
  }

  private resetSession(reason?: string): void {
    this.port = null;
    this.serverPublicKey = null;
    this.associated = false;
    this.lastError = reason;
    const old = this.pending.splice(0, this.pending.length);
    for (const p of old) {
      clearTimeout(p.timer);
      p.reject(new Error(reason ?? "Disconnected from KeePassZ"));
    }
  }

  private handleMessage(msg: Record<string, unknown>): void {
    const action = typeof msg.action === "string" ? msg.action : "";
    if (action === "database-locked") {
      this.associated = false;
      this.iconCache = { builtin: {}, custom: {} };
      this.emit("locked");
      return;
    }
    if (action === "database-unlocked") {
      this.emit("unlocked");
      return;
    }

    const idx = this.pending.findIndex((p) => p.action === action);
    if (idx === -1) return;
    const req = this.pending.splice(idx, 1)[0];
    clearTimeout(req.timer);

    if (msg.errorCode !== undefined) {
      const errMsg = typeof msg.error === "string" ? msg.error : `Error ${msg.errorCode}`;
      const err = new Error(errMsg) as Error & { errorCode?: string };
      err.errorCode = String(msg.errorCode);
      req.reject(err);
      return;
    }

    if (action === "change-public-keys" || action === "kpz-launch-app") {
      req.resolve(msg);
      return;
    }

    const cipher = typeof msg.message === "string" ? msg.message : "";
    const nonce = typeof msg.nonce === "string" ? msg.nonce : "";
    if (!cipher || !nonce || !this.serverPublicKey) {
      req.reject(new Error("Invalid encrypted response from KeePassZ"));
      return;
    }
    if (nonce !== req.expectedNonce) {
      req.reject(new Error("Nonce mismatch from KeePassZ"));
      return;
    }
    const plain = decryptBox(cipher, nonce, this.serverPublicKey, this.keyPair.secretKey);
    if (!plain) {
      req.reject(new Error("Failed to decrypt response from KeePassZ"));
      return;
    }
    req.resolve(plain);
  }

  private openPort(hostName: string): chrome.runtime.Port {
    const port = chrome.runtime.connectNative(hostName);
    port.onMessage.addListener((m) => {
      if (m && typeof m === "object") {
        this.handleMessage(m as Record<string, unknown>);
      }
    });
    port.onDisconnect.addListener(() => {
      const msg = chrome.runtime.lastError?.message ?? "Native host disconnected";
      if (this.port === port) {
        this.resetSession(msg);
        this.emit("disconnected");
      }
    });
    return port;
  }

  async ensureConnected(): Promise<void> {
    if (this.port && this.serverPublicKey) return;
    if (this.connecting) return this.connecting;

    this.connecting = (async () => {
      this.keyPair = generateKeyPair();
      this.clientId = randomClientId();
      this.serverPublicKey = null;
      this.associated = false;

      const tryHost = async (hostName: string) => {
        const port = this.openPort(hostName);
        this.port = port;
        const nonceB64 = toBase64(randomNonce());
        const expectedNonce = incrementNonce(nonceB64);
        const resp = await this.sendRaw(
          {
            action: "change-public-keys",
            publicKey: toBase64(this.keyPair.publicKey),
            nonce: nonceB64,
            clientID: this.clientId,
          },
          "change-public-keys",
          expectedNonce,
          5000,
        );
        const pk = typeof resp.publicKey === "string" ? resp.publicKey : "";
        if (!pk) throw new Error("Missing server public key");
        this.serverPublicKey = fromBase64(pk);
        this.lastError = undefined;
      };

      try {
        await tryHost(KPZ_HOST_NAME);
      } catch {
        this.resetSession();
        await tryHost(KPXC_FALLBACK_HOST_NAME);
      }
    })();

    try {
      await this.connecting;
    } finally {
      this.connecting = null;
    }
  }

  async launchAndConnect(): Promise<void> {
    if (this.port && this.serverPublicKey) return;
    if (this.connecting) {
      await this.connecting.catch(() => {});
      if (this.port && this.serverPublicKey) return;
    }

    this.connecting = (async () => {
      this.resetSession();
      this.keyPair = generateKeyPair();
      this.clientId = randomClientId();

      const port = this.openPort(KPZ_HOST_NAME);
      this.port = port;
      const launchResp = await this.sendRaw(
        { action: "kpz-launch-app" },
        "kpz-launch-app",
        "",
        10000,
      );
      if (launchResp.launched !== true) {
        const msg =
          typeof launchResp.error === "string" && launchResp.error
            ? launchResp.error
            : "Failed to launch KeePassZ";
        throw new Error(msg);
      }

      const nonceB64 = toBase64(randomNonce());
      const expectedNonce = incrementNonce(nonceB64);
      const resp = await this.sendRaw(
        {
          action: "change-public-keys",
          publicKey: toBase64(this.keyPair.publicKey),
          nonce: nonceB64,
          clientID: this.clientId,
        },
        "change-public-keys",
        expectedNonce,
        5000,
      );
      const pk = typeof resp.publicKey === "string" ? resp.publicKey : "";
      if (!pk) throw new Error("Missing server public key");
      this.serverPublicKey = fromBase64(pk);
      this.lastError = undefined;
    })();

    try {
      await this.connecting;
    } catch (e) {
      this.resetSession(e instanceof Error ? e.message : String(e));
      throw e;
    } finally {
      this.connecting = null;
    }
  }

  private sendRaw(
    frame: Record<string, unknown>,
    action: string,
    expectedNonce: string,
    timeoutMs: number,
  ): Promise<Record<string, unknown>> {
    return new Promise((resolve, reject) => {
      if (!this.port) {
        reject(new Error("Not connected to KeePassZ"));
        return;
      }
      const timer = setTimeout(() => {
        const idx = this.pending.findIndex((p) => p.action === action && p.expectedNonce === expectedNonce);
        if (idx !== -1) this.pending.splice(idx, 1);
        reject(new Error(`Timeout waiting for ${action}`));
      }, timeoutMs);
      this.pending.push({ action, expectedNonce, resolve, reject, timer });
      try {
        this.port.postMessage(frame);
      } catch (e) {
        clearTimeout(timer);
        const idx = this.pending.findIndex((p) => p.action === action && p.expectedNonce === expectedNonce);
        if (idx !== -1) this.pending.splice(idx, 1);
        reject(e instanceof Error ? e : new Error(String(e)));
      }
    });
  }

  async sendEncrypted(
    action: string,
    payload: Record<string, unknown> = {},
    opts: { triggerUnlock?: boolean; timeoutMs?: number } = {},
  ): Promise<Record<string, unknown>> {
    await this.ensureConnected();
    if (!this.serverPublicKey) throw new Error("No NaCl session");
    const nonceB64 = toBase64(randomNonce());
    const expectedNonce = incrementNonce(nonceB64);
    const cipher = encryptBox(
      { action, ...payload },
      nonceB64,
      this.serverPublicKey,
      this.keyPair.secretKey,
    );
    const outer: Record<string, unknown> = {
      action,
      message: cipher,
      nonce: nonceB64,
      clientID: this.clientId,
    };
    if (opts.triggerUnlock) {
      outer.triggerUnlock = "true";
    }
    return this.sendRaw(outer, action, expectedNonce, opts.timeoutMs ?? 15000);
  }

  async testStoredAssociations(): Promise<AssociationKey | null> {
    const keys = await loadAssociations();
    for (const assoc of keys) {
      try {
        const resp = await this.sendEncrypted("test-associate", {
          id: assoc.id,
          key: assoc.key,
        });
        if (resp.success === "true") {
          this.associated = true;
          const hash = typeof resp.hash === "string" ? resp.hash : assoc.hash;
          if (hash && hash !== assoc.hash) {
            await upsertAssociation({ ...assoc, hash });
          }
          return { ...assoc, hash };
        }
      } catch (e) {
        const code = (e as { errorCode?: string }).errorCode;
        if (code === "1") {
          // Database locked — propagate so caller knows vault is locked rather than unassociated.
          throw e;
        }
      }
    }
    this.associated = false;
    return null;
  }

  async ensureAssociated(): Promise<AssociationKey[]> {
    const keys = await loadAssociations();
    if (this.associated && keys.length > 0) return keys;
    const ok = await this.testStoredAssociations();
    if (!ok) {
      const err = new Error("Not associated with KeePassZ") as Error & { errorCode?: string };
      err.errorCode = "8";
      throw err;
    }
    return loadAssociations();
  }

  async associate(): Promise<AssociationKey> {
    await this.ensureConnected();
    const idKeyPair = generateKeyPair();
    const idKey = toBase64(idKeyPair.publicKey);
    const resp = await this.sendEncrypted(
      "associate",
      {
        key: toBase64(this.keyPair.publicKey),
        idKey,
      },
      { triggerUnlock: true, timeoutMs: 120000 },
    );
    const id = typeof resp.id === "string" ? resp.id : "";
    const hash = typeof resp.hash === "string" ? resp.hash : undefined;
    if (!id) throw new Error("Association did not return an ID");
    this.associated = true;
    const entry: AssociationKey = { id, key: idKey, hash };
    await upsertAssociation(entry);
    return entry;
  }

  async getCapabilities(): Promise<Capabilities> {
    try {
      await this.ensureConnected();
      const resp = await this.sendEncrypted("kpz-capabilities", {}, { timeoutMs: 5000 });
      const vaultUnlocked = Boolean(resp.vaultUnlocked);
      let associated = this.associated;
      if (vaultUnlocked && !associated) {
        try {
          associated = (await this.testStoredAssociations()) !== null;
        } catch {
          associated = false;
        }
      }
      return {
        connected: true,
        associated,
        vaultUnlocked,
        vaultName: typeof resp.vaultName === "string" ? resp.vaultName : "",
        theme: resp.theme === "light" ? "light" : "dark",
        appVersion: typeof resp.appVersion === "string" ? resp.appVersion : "",
        kpzProtocolVersion:
          typeof resp.kpzProtocolVersion === "number" ? resp.kpzProtocolVersion : 1,
        features: Array.isArray(resp.features) ? (resp.features as string[]) : [],
      };
    } catch (e) {
      return {
        connected: false,
        associated: false,
        vaultUnlocked: false,
        vaultName: "",
        theme: "dark",
        appVersion: "",
        kpzProtocolVersion: 0,
        features: [],
        error: e instanceof Error ? e.message : String(e ?? this.lastError ?? "Disconnected"),
      };
    }
  }

  async requestUnlock(): Promise<boolean> {
    try {
      const resp = await this.sendEncrypted(
        "kpz-request-unlock",
        {},
        { triggerUnlock: true, timeoutMs: 120000 },
      );
      if (resp.unlocked === true || resp.success === "true") {
        await this.testStoredAssociations().catch(() => null);
        return true;
      }
      return false;
    } catch {
      return false;
    }
  }

  async lockDatabase(): Promise<void> {
    await this.sendEncrypted("lock-database");
    this.associated = false;
  }

  async searchEntries(params: {
    query?: string;
    filter?: string;
    url?: string;
    limit?: number;
    offset?: number;
  }): Promise<{ entries: EntrySummary[]; total: number; matchedCount: number }> {
    const keys = await this.ensureAssociated();
    const resp = await this.sendEncrypted("kpz-search-entries", {
      query: params.query ?? "",
      filter: params.filter ?? "suggested",
      url: params.url ?? "",
      keys: keys.map((k) => ({ id: k.id, key: k.key })),
      limit: params.limit ?? 100,
      offset: params.offset ?? 0,
    });
    return {
      entries: Array.isArray(resp.entries) ? (resp.entries as EntrySummary[]) : [],
      total: typeof resp.total === "number" ? resp.total : 0,
      matchedCount: typeof resp.matchedCount === "number" ? resp.matchedCount : 0,
    };
  }

  async getEntry(uuid: string, includeSecret = false): Promise<EntryDetail> {
    await this.ensureAssociated();
    const resp = await this.sendEncrypted("kpz-get-entry", {
      uuid,
      includeSecret,
    });
    return resp.entry as EntryDetail;
  }

  async getLogins(url: string, submitUrl = ""): Promise<Array<{
    uuid: string;
    name: string;
    login: string;
    password: string;
    group?: string;
    totp?: string;
  }>> {
    const keys = await this.ensureAssociated();
    try {
      const resp = await this.sendEncrypted("get-logins", {
        url,
        submitUrl,
        keys: keys.map((k) => ({ id: k.id, key: k.key })),
      });
      return Array.isArray(resp.entries) ? (resp.entries as never[]) : [];
    } catch (e) {
      const code = (e as { errorCode?: string }).errorCode;
      if (code === "15") return [];
      throw e;
    }
  }

  async getTotp(uuid: string): Promise<string> {
    await this.ensureAssociated();
    const resp = await this.sendEncrypted("get-totp", { uuid });
    return typeof resp.totp === "string" ? resp.totp : "";
  }

  async saveEntry(params: {
    uuid?: string;
    title: string;
    username: string;
    password: string;
    url: string;
    additionalUrls?: string[];
    notes?: string;
    groupUuid?: string;
    favorite?: boolean;
  }): Promise<{ uuid: string; saved: boolean }> {
    await this.ensureAssociated();
    const resp = await this.sendEncrypted("kpz-save-entry", params);
    return {
      uuid: typeof resp.uuid === "string" ? resp.uuid : "",
      saved: Boolean(resp.saved),
    };
  }

  async openEntry(uuid: string): Promise<void> {
    await this.ensureAssociated();
    await this.sendEncrypted("kpz-open-entry", { uuid });
  }

  async generatePassword(opts: GeneratorOptions): Promise<string> {
    try {
      const resp = await this.sendEncrypted("kpz-generate-password", { ...opts });
      if (typeof resp.password === "string" && resp.password.length > 0) {
        return resp.password;
      }
    } catch {
      // Fall back to local CSPRNG generator when disconnected/locked.
    }
    return fallbackGeneratePassword(opts);
  }

  async getIcons(iconIds: string[], customIconUuids: string[]): Promise<IconBundle> {
    const missingBuiltin = iconIds.filter((id) => id && !this.iconCache.builtin[id]);
    const missingCustom = customIconUuids.filter((u) => u && !this.iconCache.custom[u]);

    if (missingBuiltin.length > 0 || missingCustom.length > 0) {
      await this.ensureAssociated();
      const resp = await this.sendEncrypted("kpz-get-icons", {
        iconIds: missingBuiltin,
        customIconUuids: missingCustom,
      });
      const b = (resp.builtin ?? {}) as Record<string, BuiltinIconAsset>;
      const c = (resp.custom ?? {}) as Record<string, string>;
      Object.assign(this.iconCache.builtin, b);
      Object.assign(this.iconCache.custom, c);
    }

    const out: IconBundle = { builtin: {}, custom: {} };
    for (const id of iconIds) {
      if (this.iconCache.builtin[id]) out.builtin[id] = this.iconCache.builtin[id];
    }
    for (const u of customIconUuids) {
      if (this.iconCache.custom[u]) out.custom[u] = this.iconCache.custom[u];
    }
    return out;
  }

  async passkeyRegister(params: {
    publicKey: unknown;
    origin: string;
    relatedOrigins?: string[];
    groupName?: string;
    targetEntryUuid?: string;
  }): Promise<Record<string, unknown>> {
    const keys = await this.ensureAssociated();
    const resp = await this.sendEncrypted(
      "kpz-passkey-register",
      {
        publicKey: params.publicKey,
        origin: params.origin,
        relatedOrigins: params.relatedOrigins ?? [],
        groupName: params.groupName ?? "",
        targetEntryUuid: params.targetEntryUuid ?? "",
        keys: keys.map((k) => ({ id: k.id, key: k.key })),
      },
      { triggerUnlock: true, timeoutMs: 120000 },
    );
    return (resp.response as Record<string, unknown>) ?? resp;
  }

  async passkeyGet(params: {
    publicKey: unknown;
    origin: string;
    relatedOrigins?: string[];
  }): Promise<Record<string, unknown>> {
    const keys = await this.ensureAssociated();
    const resp = await this.sendEncrypted(
      "passkeys-get",
      {
        publicKey: params.publicKey,
        origin: params.origin,
        relatedOrigins: params.relatedOrigins ?? [],
        keys: keys.map((k) => ({ id: k.id, key: k.key })),
      },
      { triggerUnlock: true, timeoutMs: 120000 },
    );
    return (resp.response as Record<string, unknown>) ?? resp;
  }
}

function fallbackGeneratePassword(opts: GeneratorOptions): string {
  if (opts.mode === "pin") {
    const len = Math.max(4, Math.min(16, opts.length));
    const buf = new Uint8Array(len);
    crypto.getRandomValues(buf);
    return Array.from(buf, (b) => String(b % 10)).join("");
  }
  let charset = "";
  if (opts.upper) charset += "ABCDEFGHJKLMNPQRSTUVWXYZ";
  if (opts.lower) charset += "abcdefghijkmnopqrstuvwxyz";
  if (opts.digits) charset += "23456789";
  if (opts.symbols) charset += "!@#$%^&*()-_=+[]{}";
  if (!charset) charset = "abcdefghijkmnopqrstuvwxyz23456789";
  const len = Math.max(8, Math.min(128, opts.length));
  const buf = new Uint32Array(len);
  crypto.getRandomValues(buf);
  return Array.from(buf, (n) => charset[n % charset.length]).join("");
}
