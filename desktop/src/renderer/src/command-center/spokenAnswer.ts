/** A longer sentence is cut at a word: a voice cannot be skimmed. */
const LONGEST = 280;

/**
 * What is said of a written answer: its first two sentences. Code, tables, lists and addresses stay on the
 * page, because nobody can follow them by ear. Empty when nothing of it can be said.
 */
export function spokenAnswer(markdown: string): string {
  const prose = markdown
    .replace(/```[\s\S]*?(```|$)/g, '\n')
    .split('\n')
    .filter((line) => !/^\s*([-*+]\s|\d+[.)]\s|\||#{1,6}\s|>|---)/.test(line))
    .join(' ')
    .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/https?:\/\/\S+/g, '')
    // `name` is a word that can be said, `src/a.rs:12` is not.
    .replace(/`([^`]*)`/g, (_all, code: string) => (/^[\p{L}\p{N} -]+$/u.test(code) ? code : ''))
    .replace(/\S*[\\/]\S*[\\/.]\S*/g, '')
    .replace(/[*_~]+/g, '')
    .replace(/\s+([.,;:!?])/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();
  const said = prose
    .split(/(?<=[.!?…])\s+/)
    .slice(0, 2)
    .join(' ');
  if (!/\p{L}/u.test(said)) return '';
  return said.length > LONGEST ? `${said.slice(0, said.lastIndexOf(' ', LONGEST))}.` : said;
}
