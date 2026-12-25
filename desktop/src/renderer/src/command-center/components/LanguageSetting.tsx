import type { ReactElement } from 'react';
import { chooseLanguage, languageChoice, LANGUAGES, type LanguageChoice } from '../../i18n/language';
import { Surface } from './Surface';

/** The language of menus and pages. What people and agents write is never translated. */
export function LanguageSetting(): ReactElement {
  return (
    <Surface
      title="Language"
      note="Menus and pages. The page opens again in the language you choose."
      side={(
        <select className="cc-select kp-language" aria-label="Language" value={languageChoice()} onChange={(event) => chooseLanguage(event.target.value as LanguageChoice)}>
          {LANGUAGES.map(({ id, name }) => <option key={id} value={id}>{name || 'Same as the computer'}</option>)}
        </select>
      )}
    />
  );
}
