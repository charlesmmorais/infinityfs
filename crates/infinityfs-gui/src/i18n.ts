// Tradução da interface. O texto em português é a própria chave: `t("Abrir")`
// devolve a tradução do idioma atual ou, se faltar, o original. Variáveis vão
// entre chaves: `t("{n} arquivo(s)", { n: 3 })`.

import { createElement, Fragment, ReactNode } from "react";
import de from "./locales/de";
import en from "./locales/en";
import es from "./locales/es";
import fr from "./locales/fr";
import it from "./locales/it";
import ja from "./locales/ja";
import ru from "./locales/ru";
import zh from "./locales/zh";

export type Lang = "pt" | "en" | "es" | "fr" | "it" | "de" | "ru" | "ja" | "zh";

/** Idiomas disponíveis, cada um com o próprio nome. */
export const LANGS: { code: Lang; name: string; locale: string }[] = [
  { code: "pt", name: "Português", locale: "pt-BR" },
  { code: "en", name: "English", locale: "en" },
  { code: "es", name: "Español", locale: "es" },
  { code: "fr", name: "Français", locale: "fr" },
  { code: "it", name: "Italiano", locale: "it" },
  { code: "de", name: "Deutsch", locale: "de" },
  { code: "ru", name: "Русский", locale: "ru" },
  { code: "ja", name: "日本語", locale: "ja" },
  { code: "zh", name: "中文", locale: "zh-CN" },
];

const DICTS: Partial<Record<Lang, Record<string, string>>> = { en, es, fr, it, de, ru, ja, zh };
const KEY = "infinityfs.lang";

function detect(): Lang {
  const saved = localStorage.getItem(KEY);
  if (saved && LANGS.some((l) => l.code === saved)) return saved as Lang;
  for (const tag of navigator.languages ?? [navigator.language]) {
    const base = tag.toLowerCase().split("-")[0];
    const hit = LANGS.find((l) => l.code === base);
    if (hit) return hit.code;
  }
  return "en";
}

/** Idioma em uso (fixo até recarregar a janela). */
export const lang: Lang = detect();
/** Locale para datas e números. */
export const locale = LANGS.find((l) => l.code === lang)!.locale;
document.documentElement.lang = locale;

const dict = DICTS[lang];

/** Troca o idioma e recarrega a interface. */
export function setLang(code: Lang) {
  localStorage.setItem(KEY, code);
  location.reload();
}

/** Traduz `s` e preenche as variáveis `{nome}`. */
export function t(s: string, vars?: Record<string, string | number>): string {
  const out = dict?.[s] ?? s;
  return vars ? out.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? String(vars[k]) : m)) : out;
}

/** Como `t`, mas as variáveis podem ser elementos (ex.: `<strong>`). */
export function tx(s: string, vars: Record<string, ReactNode>): ReactNode {
  const parts = (dict?.[s] ?? s).split(/\{(\w+)\}/);
  return createElement(
    Fragment,
    null,
    ...parts.map((p, i) => (i % 2 === 1 ? createElement(Fragment, { key: i }, p in vars ? vars[p] : `{${p}}`) : p)),
  );
}
