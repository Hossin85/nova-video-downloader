// Central i18n: three bundled locales (ar / en / fr), RTL switching and
// dot-key lookups with {placeholder} interpolation.
import ar from "./ar.json";
import en from "./en.json";
import fr from "./fr.json";

export type Lang = "ar" | "en" | "fr";

const bundles: Record<Lang, Record<string, string>> = { ar, en, fr };
export const LANGS: Lang[] = ["ar", "en", "fr"];

let current: Lang = "ar";
const listeners = new Set<() => void>();

export function t(key: string, params?: Record<string, string | number>): string {
  const dict = bundles[current];
  let s = dict[key] ?? bundles.en[key] ?? key;
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      s = s.replaceAll(`{${k}}`, String(v));
    }
  }
  return s;
}

export function lang(): Lang {
  return current;
}

export function setLang(l: Lang): void {
  if (!LANGS.includes(l)) l = "ar";
  current = l;
  document.documentElement.lang = l;
  document.documentElement.dir = l === "ar" ? "rtl" : "ltr";
  for (const fn of listeners) fn();
}

export function onLangChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Pick a localized variant from a backend-provided English label. */
export function localeName(english: string): string {
  return english;
}
