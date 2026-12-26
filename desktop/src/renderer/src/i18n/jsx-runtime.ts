// React's JSX runtime with one step more: text on its way to the page passes through the chosen language.
// Components keep the English they were written with; only what the browser draws changes.
import { createElement as reactCreateElement } from 'react';
import { Fragment, jsx as reactJsx, jsxs as reactJsxs } from 'react/jsx-runtime';
import type { ElementType, Key, ReactElement, ReactNode } from 'react';
import { translator } from './language';

export { Fragment };
type Props = Record<string, unknown>;

const SPOKEN = ['title', 'aria-label', 'placeholder', 'alt', 'label', 'aria-description', 'aria-valuetext', 'aria-roledescription'];
// What a person or a machine wrote, to be read as it is.
const VERBATIM = new Set(['code', 'pre', 'kbd', 'samp', 'textarea', 'script', 'style']);

export function translated(type: ElementType, props: Props): Props {
  const now = translator();
  if (!now || (typeof type !== 'string' && type !== Fragment) || props.translate === 'no') return props;
  let out = props;
  const set = (name: string, value: unknown): void => {
    if (value === props[name]) return;
    if (out === props) out = { ...props };
    out[name] = value;
  };
  for (const name of SPOKEN) if (typeof props[name] === 'string') set(name, now.text(props[name]));
  // The style sheets find a control by its English name, which the person no longer reads.
  if (typeof type === 'string' && out['aria-label'] !== props['aria-label']) set('data-name', props['aria-label']);
  if (props.children !== undefined && !VERBATIM.has(type as string)) {
    // An option without a value sends its text: the program goes on receiving the English one.
    if (type === 'option' && props.value === undefined && typeof props.children === 'string') set('value', props.children);
    set('children', now.children(props.children as ReactNode));
  }
  return out;
}

export const jsx = (type: ElementType, props: Props, key?: Key): ReactElement => reactJsx(type, translated(type, props), key);
export const jsxs = (type: ElementType, props: Props, key?: Key): ReactElement => reactJsxs(type, translated(type, props), key);

/** For a screen written without JSX: React's own `createElement` would skip the chosen language. */
export function createElement(type: ElementType, props: Props | null, ...children: ReactNode[]): ReactElement {
  if (!children.length) return reactCreateElement(type, translated(type, props ?? {}));
  const { children: said, ...rest } = translated(type, { ...props, children: children.length > 1 ? children : children[0] });
  return reactCreateElement(type, rest, ...(children.length > 1 && Array.isArray(said) ? said : [said as ReactNode]));
}
