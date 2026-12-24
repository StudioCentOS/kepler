/**
 * The page asked on the command line: `kepler-desktop '#board'`, `kepler-desktop '#project=my%20app'`.
 * Only letters, digits, `=`, `%`, `.`, `_` and `-`, so an argument cannot carry anything but an address.
 */
export function addressIn(argv: string[]): string {
  return argv.slice(1).find((word) => /^#[\w=%.-]{1,200}$/.test(word)) ?? '';
}
