import { render } from "preact";
import { useEffect, useLayoutEffect, useState } from "preact/hooks";
import { sendBg, subscribeEffectiveTheme } from "../../shared/browser-api";
import { loadSettings } from "../../shared/storage";
import type { EntrySummary, IconBundle } from "../../shared/types";
import { EntryRow } from "../components/Entry";
import { EntryBadge } from "../components/EntryBadge";
import { KpzLogoMark } from "../components/Icons";

const id = new URLSearchParams(location.search).get("id") ?? "";

interface Challenge {
  host: string;
  scheme: "basic" | "digest";
  entries: EntrySummary[];
  icons: IconBundle;
}

function dismiss(cancel: boolean) {
  void sendBg({ type: "http-auth-dismiss", id, cancel }).catch(() => window.close());
}

function HttpAuthApp() {
  const [dark, setDark] = useState(false);
  const [challenge, setChallenge] = useState<Challenge | null>(null);
  const [selected, setSelected] = useState(0);
  const [submitting, setSubmitting] = useState(false);

  useLayoutEffect(() => {
    let unsubscribe = () => {};
    void loadSettings().then((s) => {
      unsubscribe = subscribeEffectiveTheme(s.theme, (theme) => setDark(theme === "dark"));
    });
    return () => unsubscribe();
  }, []);
  useEffect(() => {
    void sendBg<Challenge>({ type: "http-auth-get", id }).then((res) => {
      if (res?.entries?.length) setChallenge(res);
      else window.close();
    }).catch(() => window.close());
    // Keep the worker holding the browser's request alive; close orphaned pickers.
    const timer = setInterval(() => {
      void sendBg<{ ok: boolean }>({ type: "http-auth-ping", id })
        .then((res) => { if (!res?.ok) window.close(); }).catch(() => window.close());
    }, 20_000);
    return () => clearInterval(timer);
  }, []);
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") dismiss(true);
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      const rows = document.querySelectorAll<HTMLButtonElement>(".kpz-entry-row");
      if (!rows.length) return;
      event.preventDefault();
      const next = Math.max(0, Math.min(rows.length - 1, selected + (event.key === "ArrowDown" ? 1 : -1)));
      setSelected(next);
      rows[next].focus();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selected]);
  useEffect(() => {
    if (!challenge) return;
    void chrome.windows.getCurrent().then((win) => {
      const content = document.querySelector("main");
      if (win.id === undefined || !win.height || !content) return;
      const height = win.height - window.innerHeight + content.offsetHeight;
      if (height !== win.height) return chrome.windows.update(win.id, { height });
    }).catch(() => {});
  }, [challenge]);

  if (!challenge) return null;
  const { host, scheme, entries, icons } = challenge;
  const entry = entries[selected];
  const signIn = () => {
    if (submitting) return;
    setSubmitting(true);
    void sendBg({ type: "http-auth-choose", id, uuid: entry.uuid }).catch(() => window.close());
  };
  return (
    <main class="kpz-http-auth">
      <header class="kpz-heading">
        <KpzLogoMark size={22} />
        <span class="kpz-grow">
          <span>Sign in to {host}</span>
          <span class="kpz-caption">{scheme === "basic" ? "Basic" : "Digest"} authentication</span>
        </span>
      </header>
      <div class="kpz-list-scroll" inert={submitting}>
        {entries.length === 1 ? (
          <div class="kpz-auth-identity">
            <EntryBadge {...entry} dark={dark} icons={icons} size={36} />
            <div class="kpz-grow">
              <div class="kpz-entry-title">{entry.title}</div>
              <div class="kpz-caption">{entry.username}</div>
            </div>
          </div>
        ) : entries.map((item, i) => (
          <EntryRow key={item.uuid} entry={item} icons={icons} dark={dark}
            selected={i === selected} onFill={() => setSelected(i)} />
        ))}
      </div>
      <footer class="kpz-actions">
        <button class="kpz-btn kpz-btn-ghost" title="Open your browser’s sign-in dialog" disabled={submitting}
          onClick={() => dismiss(false)}>Enter Manually…</button>
        <button class="kpz-btn" onClick={() => dismiss(true)}>Cancel</button>
        <button class="kpz-btn kpz-btn-primary" disabled={submitting} onClick={signIn}>Sign In</button>
      </footer>
    </main>
  );
}

render(<HttpAuthApp />, document.getElementById("root")!);
