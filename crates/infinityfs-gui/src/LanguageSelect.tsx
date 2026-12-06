// Seletor de idioma da interface.

import { lang, LANGS, Lang, setLang, t } from "./i18n";

export function LanguageSelect() {
  return (
    <select className="lang" value={lang} title={t("Idioma")} aria-label={t("Idioma")} onChange={(e) => setLang(e.target.value as Lang)}>
      {LANGS.map((l) => (
        <option key={l.code} value={l.code}>
          {l.name}
        </option>
      ))}
    </select>
  );
}
