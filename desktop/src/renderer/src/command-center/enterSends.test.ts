import { describe, expect, it } from 'vitest';
import { enterSends } from './enterSends';

const press = (over: object = {}) => ({ key: 'Enter', shiftKey: false, metaKey: false, ctrlKey: false, nativeEvent: { isComposing: false }, ...over });

describe('enterSends', () => {
  it('sends on Enter and breaks the line on Shift+Enter', () => {
    expect(enterSends(press(), false)).toBe(true);
    expect(enterSends(press({ shiftKey: true }), false)).toBe(false);
    expect(enterSends(press({ key: 'a' }), false)).toBe(false);
  });
  it('breaks the line on a touch keyboard, where the button sends', () => {
    expect(enterSends(press(), true)).toBe(false);
    expect(enterSends(press({ ctrlKey: true }), true)).toBe(true);
  });
  it('does not send while a word is being composed', () => {
    expect(enterSends(press({ nativeEvent: { isComposing: true } }), false)).toBe(false);
  });
});
