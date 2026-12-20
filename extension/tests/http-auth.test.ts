import { afterEach, expect, it, vi } from "vitest";
import { handleHttpAuthMessage, installHttpAuth } from "../src/background/http-auth";
import type { NativeClient } from "../src/background/native-client";

const site = "https://example.com/";
const account = { uuid: "first", username: "alex", matchedForUrl: true };

function setup() {
  const event = () => ({ addListener: vi.fn() });
  const onAuthRequired = event();
  const onRemoved = event();
  const create = vi.fn(async (_options: { url: string }) => ({ id: 42 }));
  vi.stubGlobal("chrome", {
    runtime: { getURL: (path: string) => `chrome-extension://test/${path}` },
    storage: { local: { get: async () => ({}) } },
    webRequest: { onAuthRequired, onCompleted: event(), onErrorOccurred: event() },
    tabs: { get: async () => ({ active: true, windowId: 1 }), onRemoved: event() },
    windows: { get: async () => ({ focused: true }), create, remove: async () => {}, onRemoved },
  });
  const searchEntries = vi.fn(async () => ({ entries: [account] }));
  const getEntry = vi.fn(async () => ({ username: account.username, password: "mock", matchesUrl: true }));
  const client = { searchEntries, getEntry, getIcons: async () => ({}), onEvent: vi.fn() } as unknown as NativeClient;
  installHttpAuth(client);
  const challenge = (scheme: string) => {
    const reply = vi.fn();
    onAuthRequired.addListener.mock.calls[0][0]({
      requestId: expect.getState().currentTestName, url: site, tabId: 7, type: "main_frame", scheme,
    }, reply);
    return reply;
  };
  async function show(scheme: string) {
    const reply = challenge(scheme);
    await vi.waitFor(() => expect(create).toHaveBeenCalled());
    const url = create.mock.calls[0][0].url;
    const id = new URL(url).searchParams.get("id");
    const sender = { url, tab: { windowId: 42 } } as chrome.runtime.MessageSender;
    const send = (action: string, data = {}) =>
      handleHttpAuthMessage(client, { type: `http-auth-${action}`, id, ...data }, sender);
    expect(await send("get")).toMatchObject({ scheme, entries: [account] });
    expect(reply).not.toHaveBeenCalled();
    expect(getEntry).not.toHaveBeenCalled();
    return { send, reply };
  }
  return { show, challenge, create, getEntry, searchEntries, close: () => onRemoved.addListener.mock.calls[0][0](42) };
}

afterEach(() => vi.unstubAllGlobals());

it.each(["basic", "digest"])("%s: waits for confirmation even for one match and never retries", async (scheme) => {
  const { show, getEntry, challenge, create } = setup();
  const { send, reply } = await show(scheme);
  await send("choose", { uuid: "other" });
  expect(getEntry).not.toHaveBeenCalled();
  await Promise.all([send("choose", account), send("choose", account)]);
  expect(getEntry).toHaveBeenCalledExactlyOnceWith(account.uuid, true, site);
  await vi.waitFor(() => expect(reply).toHaveBeenCalledTimes(1));
  expect(reply).toHaveBeenCalledWith({ authCredentials: { username: account.username, password: "mock" } });
  const retry = challenge(scheme);
  await vi.waitFor(() => expect(retry).toHaveBeenCalledWith({}));
  expect(create).toHaveBeenCalledTimes(1);
});

it.each(["manual", "cancel", "close"])("%s: only manual input hands off to the browser", async (action) => {
  const { show, getEntry, close } = setup();
  const { send, reply } = await show("basic");
  if (action === "close") close();
  else await send("dismiss", { cancel: action === "cancel" });
  await send("choose", account);
  await vi.waitFor(() => expect(reply).toHaveBeenCalledExactlyOnceWith(action === "manual" ? {} : { cancel: true }));
  expect(getEntry).not.toHaveBeenCalled();
});

it("discards the password if the picker closes during the lookup", async () => {
  const { show, getEntry, close } = setup();
  const { send, reply } = await show("basic");
  getEntry.mockImplementationOnce(async () => {
    close();
    return { username: account.username, password: "mock", matchesUrl: true };
  });
  await send("choose", account);
  await vi.waitFor(() => expect(reply).toHaveBeenCalledExactlyOnceWith({ cancel: true }));
});

it("cancels when the selected login is no longer eligible", async () => {
  const { show, getEntry, searchEntries } = setup();
  const { send, reply } = await show("basic");
  searchEntries.mockResolvedValue({ entries: [] });
  await send("choose", account);
  await vi.waitFor(() => expect(reply).toHaveBeenCalledExactlyOnceWith({ cancel: true }));
  expect(getEntry).not.toHaveBeenCalled();
});
