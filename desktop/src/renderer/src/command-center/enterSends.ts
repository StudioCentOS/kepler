interface Press {
  key: string;
  shiftKey: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  nativeEvent: { isComposing: boolean };
}

/**
 * Enter sends the message and Shift+Enter breaks the line. A touch keyboard has no Shift+Enter, so there
 * Enter breaks the line and the button sends. An Enter that ends a composed word (Japanese, Chinese) is
 * not a send.
 */
export function enterSends(press: Press, touch: boolean): boolean {
  if (press.key !== 'Enter' || press.nativeEvent.isComposing) return false;
  if (press.metaKey || press.ctrlKey) return true;
  return !press.shiftKey && !touch;
}
