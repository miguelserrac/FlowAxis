import { useMemo } from "react";
import { es } from "./es";
import { en } from "./en";
import { useApp } from "./store";

export type Lang = "es" | "en";
export type Key = keyof typeof es;
export const DICTIONARIES: Record<Lang, Record<Key, string>> = { es, en };

export function translate(lang: Lang, key: Key, params?: Record<string, string | number>): string {
  const text = DICTIONARIES[lang][key] ?? key;
  return params ? text.replace(/\{(\w+)\}/g, (m, k: string) => (k in params ? String(params[k]) : m)) : text;
}
export type Translate = (key: Key, params?: Record<string, string | number>) => string;
export function useT(): Translate {
  const lang = useApp((s) => s.prefs.lang);
  return useMemo(() => (key, params) => translate(lang, key, params), [lang]);
}
