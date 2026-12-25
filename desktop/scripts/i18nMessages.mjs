// Reads the interface the way a screen shows it and lists its English text.
//   node scripts/i18nMessages.mjs            what each translation lacks or no longer needs; exit 1 when it lacks something
//   node scripts/i18nMessages.mjs --list     every message, as JSON
//   node scripts/i18nMessages.mjs --write    drops what is no longer on a screen and refreshes the pieces
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';
import { parse } from '@babel/parser';

const SOURCE = resolve(import.meta.dirname, '../src/renderer/src');
const CATALOGS = join(SOURCE, 'i18n');
const SHOWN = /^(title|aria-?label|ariaLabel|aria-description|aria-valuetext|placeholder|alt|label|hint|description|subtitle|tooltip|empty|emptyText|message|confirmLabel|text|detail|summary|heading|body|help|caption|name|note|copy|cta|action|blurb|reason|error|short|long)$/i;
const NEVER = /^(className|class|id|key|type|href|src|d|viewBox|fill|stroke|style|role|method|htmlFor|data-.*|variant|size|tone|kind|icon|as|rel|target|accept|autoComplete|mode|side|align|testId)$/;
const MACHINE = /^(request|querySelector.*|getElementById|includes|startsWith|endsWith|indexOf|setItem|getItem|split|join|replace|test|match|addEventListener|removeEventListener|require|createElement|has|get|set|warn|error|log|setAttribute|dispatchEvent|execCommand)$/;
const MAX_FORMS = 16;

// Fonts, whole documents and terminal codes are not words of the interface.
const MATERIAL = /\b(monospace|sans-serif)\b|^#+ |\u001b|^---\s/;
const words = (text) => /\p{L}{2}/u.test(text.replace(/\{\d+\}/g, '')) && !MATERIAL.test(text);
const squeeze = (text) => text.replace(/\s+/g, ' ').trim();

/** JSX drops the line breaks around text: the same rule React's compilers follow. */
function jsxText(value) {
  const lines = value.split(/\r\n|\n|\r/);
  return lines
    .map((line, index) => {
      let text = line.replace(/\t/g, ' ');
      if (index) text = text.replace(/^ +/, '');
      if (index < lines.length - 1) text = text.replace(/ +$/, '');
      return text;
    })
    .filter(Boolean)
    .join(' ');
}

const isElement = (node) => node.type === 'JSXElement' || node.type === 'JSXFragment';

/** The forms one child can take: `null` for nothing, a string for fixed text, `{ element }` for the rest. */
function forms(node) {
  if (isElement(node)) return [{ element: true }];
  if (node.type === 'JSXText') return [jsxText(node.value) || null];
  if (node.type === 'JSXExpressionContainer') return forms(node.expression);
  if (node.type === 'JSXEmptyExpression' || node.type === 'NullLiteral' || node.type === 'BooleanLiteral') return [null];
  if (node.type === 'StringLiteral') return [node.value || null];
  if (node.type === 'ConditionalExpression') return [...forms(node.consequent), ...forms(node.alternate)];
  if (node.type === 'LogicalExpression' && node.operator === '&&') return [null, ...forms(node.right)];
  return [{ element: false }];
}

/** Every sentence an element can hold, with `{0}` where something else goes. */
function sentences(children) {
  let all = [[]];
  for (const child of children) {
    const options = forms(child).filter((form, index, list) => list.findIndex((other) => JSON.stringify(other) === JSON.stringify(form)) === index);
    const next = all.flatMap((start) => options.map((form) => (form === null ? start : [...start, form])));
    all = next.length > MAX_FORMS ? all.map((start) => [...start, { element: false }]) : next;
  }
  return all.map((parts) => {
    const list = [...parts];
    while (list.length && list[0].element) list.shift();
    while (list.length && list.at(-1).element) list.pop();
    let hole = 0;
    return { key: squeeze(list.map((part) => (typeof part === 'string' ? part : `{${hole++}}`)).join('')), parts: list };
  });
}

function template(node) {
  return node.quasis.map((quasi, index) => quasi.value.cooked + (index < node.expressions.length ? `{${index}}` : '')).join('');
}

export function messagesOf(source, file) {
  const found = new Map();
  const pieces = new Set();
  const add = (text, line) => {
    const key = squeeze(text);
    if (words(key) && !found.has(key)) found.set(key, `${file}:${line}`);
  };
  const program = parse(source, { sourceType: 'module', plugins: ['typescript', ...(file.endsWith('x') ? ['jsx'] : [])] }).program;
  const visit = (node, shown, skip) => {
    if (!node || typeof node.type !== 'string') return;
    if (/^(ImportDeclaration|TSLiteralType|TSTypeAliasDeclaration|TSInterfaceDeclaration)$/.test(node.type)) return;
    const line = node.loc.start.line;
    if (isElement(node)) {
      for (const { key, parts } of sentences(node.children)) {
        if (!words(key)) continue;
        add(key, line);
        if (parts.length > 1) for (const part of parts) if (typeof part === 'string' && part.trim()) pieces.add(part.trim());
      }
    } else if (node.type === 'StringLiteral' && !skip) {
      const prose = /[a-z],? [a-z(“]/i.test(node.value) && !/[{}<>;=]|--|\/\/|^[a-z]+-[a-z-]+ |^\.|\bkp-/.test(node.value);
      if (shown || prose) add(node.value, line);
    } else if (node.type === 'TemplateLiteral' && node.expressions.length && !skip) {
      const text = template(node);
      if (/[a-z]{2,} |^[A-Z][a-z]+|^ [a-z]{3,}$/.test(text.replace(/\{\d+\}/g, '')) && !/[<>;\n]|--|https?:|\/api\/|\bkp-/.test(text)) add(text, line);
    }
    for (const field in node) {
      if (/^(loc|leadingComments|trailingComments|innerComments|typeAnnotation|typeParameters|typeArguments)$/.test(field)) continue;
      let show = shown;
      let pass = skip;
      if (node.type === 'JSXAttribute' && field === 'value') {
        const name = node.name.name?.name ?? node.name.name;
        pass = NEVER.test(name);
        show = !pass && SHOWN.test(name);
      } else if (node.type === 'JSXExpressionContainer') {
        if (!pass) show = shown;
      } else if (isElement(node) && field === 'children') {
        show = true;
        pass = false;
      } else if (node.type === 'ObjectProperty') {
        if (field === 'key' && !node.computed) continue;
        const name = String(node.key.name ?? node.key.value ?? '');
        pass = skip || NEVER.test(name);
        show = !pass && SHOWN.test(name);
      } else if (node.type === 'BinaryExpression' && /^[!=]==?$/.test(node.operator)) pass = true;
      else if ((node.type === 'SwitchCase' && field === 'test') || (node.type === 'MemberExpression' && field === 'property')) pass = true;
      else if (node.type === 'ConditionalExpression' && field === 'test') show = false;
      else if (node.type === 'CallExpression') {
        show = false;
        if (field === 'arguments' && MACHINE.test(node.callee.property?.name ?? node.callee.name ?? '')) pass = true;
      } else if (/Function/.test(node.type) && node.body?.type === 'BlockStatement') show = false;
      const value = node[field];
      if (Array.isArray(value)) value.forEach((item) => visit(item, show, pass));
      else if (value && typeof value === 'object') visit(value, show, pass);
    }
  };
  visit(program, false, false);
  return { found, pieces };
}

function sources(folder) {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return entry.name === 'i18n' ? [] : sources(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\.|\.d\.ts$/.test(entry.name) ? [path] : [];
  });
}

export function interfaceMessages() {
  const found = new Map();
  const pieces = new Set();
  for (const path of sources(SOURCE)) {
    const one = messagesOf(readFileSync(path, 'utf8'), relative(SOURCE, path));
    for (const [key, at] of one.found) if (!found.has(key)) found.set(key, at);
    for (const piece of one.pieces) pieces.add(piece);
  }
  return { found, pieces: [...pieces].sort() };
}

export function catalogs() {
  return readdirSync(CATALOGS).filter((name) => /^[a-z]{2}\.json$/.test(name)).map((name) => ({ name, path: join(CATALOGS, name), ...JSON.parse(readFileSync(join(CATALOGS, name), 'utf8')) }));
}

if (import.meta.main) {
  const { found, pieces } = interfaceMessages();
  if (process.argv[2] === '--list') {
    console.log(JSON.stringify([...found].map(([text, at]) => ({ text, at }))));
  } else {
    let failed = false;
    for (const { name, path, messages } of catalogs()) {
      const missing = [...found].filter(([key]) => !(key in messages));
      const unused = Object.keys(messages).filter((key) => !found.has(key));
      if (process.argv[2] === '--write') {
        const kept = Object.fromEntries(Object.entries(messages).filter(([key]) => found.has(key)).sort(([a], [b]) => (a < b ? -1 : 1)));
        writeFileSync(path, `${JSON.stringify({ pieces, messages: kept }, null, 1)}\n`);
      }
      failed ||= missing.length > 0;
      console.log(`${name}: ${found.size} messages, ${missing.length} missing, ${unused.length} no longer used`);
      for (const [key, at] of missing.slice(0, 20)) console.log(`  ${at}  ${key}`);
    }
    process.exit(failed ? 1 : 0);
  }
}
