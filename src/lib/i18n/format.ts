export function formatters(language: string) {
  let locale: string;
  try { locale = Intl.getCanonicalLocales(language)[0]; }
  catch { locale = "zh-CN"; }
  const date = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" });
  const number = new Intl.NumberFormat(locale);
  const percent = new Intl.NumberFormat(locale, {style: "percent", maximumFractionDigits: 1});
  const list = new Intl.ListFormat(locale, { type: "unit", style: "short" });
  const plural = new Intl.PluralRules(locale);
  const collator = new Intl.Collator(locale);
  return { date, number, percent, list, plural, compare: collator.compare };
}
