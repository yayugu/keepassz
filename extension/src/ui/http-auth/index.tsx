import { render } from "preact";
import { useEffect, useLayoutEffect, useState } from "preact/hooks";
import { sendBg, subscribeEffectiveTheme } from "../../shared/browser-api";
import { loadSettings } from "../../shared/storage";
import type { EntrySummary, IconBundle } from "../../shared/types";
import { EntryRow } from "../components/Entry";
import { KpzLogoMark } from "../components/Icons";

/** Picks the login for an HTTP Basic/Digest sign-in (opened by the background). */
const id = new URLSearchParams(location.search).get("id") ?? "";

interface Challenge {
  host: string;
  realm: string;
  entries: EntrySummary[];
  icons: IconBundle;
  gone?: boolean;
}

function HttpAuthApp() {
  const [dark, setDark] = useState(false);
  const [challenge, setChallenge] = useState<Challenge | null>(null);
  const [selected, setSelected] = useState(0);

  useLayoutEffect(() => {
    let unsubscribe = () => {};
    void loadSettings().then((s) => {
      unsubscribe = subscribeEffectiveTheme(s.theme, (theme) => setDark(theme === "dark"));
    });
    return () => unsubscribe();
  }, []);
  useEffect(() => {
    void sendBg<Challenge>({ type: "http-auth-get", id }).then((res) => {
      if (res.gone) window.close();
      else setChallenge(res);
    });
    // Keeps the service worker, which holds the browser's request, awake meanwhile.
    const timer = setInterval(() => void sendBg({ type: "http-auth-ping", id }).catch(() => {}), 20_000);
    return () => clearInterval(timer);
  }, []);

  const choose = (uuid: string) => void sendBg({ type: "http-auth-choose", id, uuid });
  const dismiss = (cancel = false) => void sendBg({ type: "http-auth-dismiss", id, cancel });
  const entries = challenge?.entries ?? [];

  return (
    <main class="kpz-http-auth" onKeyDown={(event) => {
      if (event.key === "Escape") dismiss();
      else if (event.key === "ArrowDown") setSelected(Math.min(entries.length - 1, selected + 1));
      else if (event.key === "ArrowUp") setSelected(Math.max(0, selected - 1));
      else if (event.key === "Enter" && entries[selected] && !(event.target instanceof HTMLButtonElement)) {
        choose(entries[selected].uuid);
      }
    }}>
      <header class="kpz-heading">
        <KpzLogoMark size={22} />
        <span class="kpz-grow">
          <span>Sign in to {challenge?.host ?? "…"}</span>
          {challenge?.realm && <span class="kpz-caption kpz-ellipsis">“{challenge.realm}”</span>}
        </span>
      </header>
      <div class="kpz-list-scroll">
        {entries.map((entry, i) => (
          <EntryRow key={entry.uuid} entry={entry} icons={challenge!.icons} dark={dark}
            selected={i === selected} onSelect={() => setSelected(i)} onFill={() => choose(entry.uuid)} />
        ))}
      </div>
      <footer class="kpz-actions">
        <button class="kpz-btn kpz-btn-ghost" onClick={() => dismiss()}>Use Browser Dialog</button>
        <button class="kpz-btn kpz-btn-primary" disabled={!entries[selected]} autoFocus
          onClick={() => entries[selected] && choose(entries[selected].uuid)}>Sign In</button>
      </footer>
    </main>
  );
}

render(<HttpAuthApp />, document.getElementById("root")!);
