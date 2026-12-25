// The language of the interface: English in the code, another one when the person or their computer asks for it.
import { createTranslator, type Catalog, type Translator } from './translate';

export const LANGUAGES = [
  { id: 'system', name: '' },
  { id: 'en', name: 'English' },
  { id: 'it', name: 'Italiano' },
] as const;
export type LanguageChoice = (typeof LANGUAGES)[number]['id'];
export type Language = Exclude<LanguageChoice, 'system'>;

const KEY = 'kepler-language';
const CATALOGS: Record<Exclude<Language, 'en'>, () => Promise<{ default: Catalog }>> = {
  it: () => import('./it.json'),
};

let active: Translator | null = null;
export const translator = (): Translator | null => active;
export const translate = (value: string): string => active?.text(value) ?? value;

const isChoice = (value: unknown): value is LanguageChoice => LANGUAGES.some(({ id }) => id === value);

/** What the person chose; before they choose, what whoever installed Kepler wrote on the page. */
export function languageChoice(): LanguageChoice {
  let saved: unknown;
  try { saved = localStorage.getItem(KEY); } catch { /* a browser that keeps nothing */ }
  if (isChoice(saved)) return saved;
  const installed = typeof document === 'undefined' ? null : document.documentElement.dataset.language;
  return isChoice(installed) ? installed : 'system';
}

export function resolveLanguage(choice: LanguageChoice, preferred: readonly string[]): Language {
  if (choice !== 'system') return choice;
  const first = preferred[0]?.slice(0, 2).toLowerCase();
  return first === 'it' ? 'it' : 'en';
}

/** Saves the choice and opens the page again: every screen starts in the new language. */
export function chooseLanguage(choice: LanguageChoice): void {
  localStorage.setItem(KEY, choice);
  window.location.reload();
}

/** Dates and numbers written without a language follow the interface, not the computer. */
function writeDatesIn(language: Language): void {
  for (const [target, names] of [[Date.prototype, ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']], [Number.prototype, ['toLocaleString']]] as const) {
    for (const name of names) {
      const native = (target as unknown as Record<string, (locales?: unknown, options?: unknown) => string>)[name];
      Object.defineProperty(target, name, {
        configurable: true,
        writable: true,
        value(this: unknown, locales?: unknown, options?: unknown) {
          const unset = locales === undefined || (Array.isArray(locales) && locales.length === 0);
          return native.call(this, unset ? language : locales, options);
        },
      });
    }
  }
}

/** Before the first screen is drawn. A catalog that does not arrive leaves the interface in English. */
export async function startLanguage(): Promise<void> {
  const language = resolveLanguage(languageChoice(), navigator.languages ?? [navigator.language]);
  if (language === 'en') return;
  try {
    active = createTranslator((await CATALOGS[language]()).default);
  } catch (error) {
    console.error('The translation did not load', error);
    return;
  }
  document.documentElement.lang = language;
  writeDatesIn(language);
  const confirm = window.confirm.bind(window);
  window.confirm = (message) => confirm(translate(String(message ?? '')));
}

const NAMED = /^(projects|repositories|repos|members|organizations|workspaces)$/;

/** What an answer of the API calls by a name or a title belongs to a person, not to the interface. */
export function keepWhatPeopleWrote(answer: unknown): void {
  if (!active) return;
  const names: string[] = [];
  const sentences: string[] = [];
  const read = (value: unknown, within: string, depth: number): void => {
    if (!value || typeof value !== 'object' || depth > 6) return;
    if (Array.isArray(value)) { for (const item of value) read(item, within, depth + 1); return; }
    for (const [field, item] of Object.entries(value)) {
      if (typeof item === 'string') {
        if (field === 'name' && NAMED.test(within)) names.push(item);
        else if (/^(title|name|goal|content|subject|text)$/.test(field) && item.length < 400) sentences.push(item);
      } else read(item, Array.isArray(item) ? field : field.replace(/([^s])$/, '$1s'), depth + 1);
    }
  };
  read(answer, '', 0);
  active.keepNames(names);
  active.keepSentences(sentences);
}
