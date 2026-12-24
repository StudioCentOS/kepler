// A note that is read and written in the same place, as in Obsidian: CodeMirror shows the formatting
// while you type and gives back the marks where the cursor is. Typing [[ offers the notes to link.
import { useEffect, useRef, type ReactElement } from 'react';
import { autocompletion, type CompletionContext, type CompletionResult } from '@codemirror/autocomplete';
import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
import { Compartment, EditorState } from '@codemirror/state';
import { placeholder } from '@codemirror/view';
import { EditorView, minimalSetup } from 'codemirror';
import { livePreview, notesChanged, titleFacet, wikiFacet, type Wiki } from './livePreview';

const SAVE_AFTER_MS = 900;

interface Props {
  content: string;
  /** Note names offered after [[. */
  names: string[];
  wiki: Wiki;
  /** The note's name, shown above: a first heading that only repeats it is not drawn twice. */
  title: string;
  /** Plain source instead of the formatted page. */
  source: boolean;
  /** A line to bring into view; `at` tells a repeated request from the last one. */
  jump?: { line: number; at: number } | null;
  onSave: (content: string) => void;
}

export function NoteEditor({ content, names, wiki, source, title, jump, onSave }: Props): ReactElement {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const mode = useRef(new Compartment());
  // The editor is built once; what changes later is read through these.
  const latest = useRef({ names, wiki, title, onSave });
  latest.current = { names, wiki, title, onSave };
  const kept = useRef(content);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const save = (): void => {
      clearTimeout(timer);
      const text = view.current?.state.doc.toString();
      if (text === undefined || text === kept.current) return;
      kept.current = text;
      latest.current.onSave(text);
    };

    const notes = (context: CompletionContext): CompletionResult | null => {
      const open = context.matchBefore(/\[\[[^\]\n]*/);
      if (!open) return null;
      return {
        from: open.from + 2,
        validFor: /^[^\]\n]*$/,
        options: latest.current.names.map((name) => ({
          label: name,
          apply: (editor: EditorView, _: unknown, from: number, to: number) => {
            const closed = editor.state.sliceDoc(to, to + 2) === ']]';
            editor.dispatch({ changes: { from, to: closed ? to + 2 : to, insert: `${name}]]` }, selection: { anchor: from + name.length + 2 } });
          },
        })),
      };
    };

    const editor = new EditorView({
      parent: host.current!,
      doc: kept.current,
      extensions: [
        minimalSetup,
        markdown({ base: markdownLanguage }),
        EditorView.lineWrapping,
        EditorState.tabSize.of(4),
        placeholder('Write here'),
        autocompletion({ override: [notes], icons: false }),
        wikiFacet.of(() => latest.current.wiki),
        titleFacet.of(() => latest.current.title),
        mode.current.of(source ? [] : livePreview),
        EditorView.contentAttributes.of({ 'aria-label': 'Note text', spellcheck: 'true' }),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            clearTimeout(timer);
            timer = setTimeout(save, SAVE_AFTER_MS);
          }
          if (update.focusChanged && !update.view.hasFocus) save();
        }),
      ],
    });
    view.current = editor;
    return () => {
      save();
      editor.destroy();
      view.current = null;
    };
    // `source` is reconfigured below, keeping the text and its undo history.
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    view.current?.dispatch({ effects: mode.current.reconfigure(source ? [] : livePreview) });
  }, [source]);

  useEffect(() => {
    view.current?.dispatch({ effects: notesChanged.of(null) });
  }, [names, wiki, title]);

  // A change from outside, such as a renamed link, replaces the page unless it is being written.
  useEffect(() => {
    const editor = view.current;
    if (!editor || content === kept.current || editor.hasFocus) return;
    kept.current = content;
    editor.dispatch({ changes: { from: 0, to: editor.state.doc.length, insert: content } });
  }, [content]);

  useEffect(() => {
    const editor = view.current;
    if (!editor || !jump || jump.line > editor.state.doc.lines) return;
    editor.dispatch({ effects: EditorView.scrollIntoView(editor.state.doc.line(jump.line).from, { y: 'start', yMargin: 12 }) });
  }, [jump]);

  return <div ref={host} className={`kp-md${source ? ' is-source' : ''}`} />;
}
