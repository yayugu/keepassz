import { type FormControl, getLabelTextForInput } from "./dom";

/** Split camelCase and punctuation so `cardNumber`, `card[number]` and `card-number` read alike. */
export function normalizeSignalText(raw: string): string {
  return raw
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2")
    .replace(/[_\-./[\]]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** Everything a field says about itself: name, id, placeholder, ARIA label, label text. */
export function fieldSignalsText(input: FormControl): string {
  const attrs = [
    input.getAttribute("name") ?? "",
    input.getAttribute("id") ?? "",
    input.getAttribute("placeholder") ?? "",
    input.getAttribute("aria-label") ?? "",
    input.getAttribute("data-testid") ?? "",
    input.getAttribute("title") ?? "",
    getLabelTextForInput(input),
  ];
  return normalizeSignalText(attrs.join(" "));
}

export function autocompleteTokens(input: FormControl): string[] {
  return (input.getAttribute("autocomplete") ?? "").toLowerCase().split(/\s+/).filter(Boolean);
}

export function inputType(input: HTMLInputElement): string {
  return (input.getAttribute("type") ?? input.type ?? "text").toLowerCase();
}
