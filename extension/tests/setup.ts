// jsdom has no layout, so no `ResizeObserver`; every supported browser has one.
// Components that observe sizes get an observer that never fires.
if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
}
