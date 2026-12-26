// The library: every skill and prompt of this machine, to read, use, change and write from a sentence.
import { useCallback, useEffect, useMemo, useState, type ReactElement } from 'react';
import { ArrowLeft, Copy, MessageSquare, Pencil, Plus, Search, Sparkles, Trash2 } from 'lucide-react';
import type { LibraryDocument, LibraryEntry, LibraryKind } from '../../../../shared/library';
import { api, ApiError } from '../apiClient';
import { MarkdownView } from '../MarkdownView';
import { SkillTrial } from '../components/SkillTrial';
import { sinceLabel } from '../components/SwarmPanel';
import { UndoBar } from '../components/UndoBar';
import { asMessage, blankText, fileName, searchLibrary, withoutHead } from '../librarySearch';
import './plans.css';
import './library.css';

interface Props {
  /** What a skill is made from: a piece of work that went well. */
  seed: string;
  onSeedUsed: () => void;
  /** Puts the text in a new conversation. */
  onUse: (text: string) => void;
  onToast: (message: string) => void;
}

/** What is being written: a new file, or a change to one that exists. */
interface Draft {
  kind: LibraryKind;
  id: string;
  text: string;
  revision?: string;
}

const why = (cause: unknown, fallback: string): string => (cause instanceof Error ? cause.message : fallback);
const KIND = { skill: { one: 'skill', many: 'Skills' }, prompt: { one: 'prompt', many: 'Prompts' } } as const;
const key = (entry: { kind: LibraryKind; id: string }): string => `${entry.kind}:${entry.id}`;

export function LibraryView({ seed, onSeedUsed, onUse, onToast }: Props): ReactElement {
  const [entries, setEntries] = useState<LibraryEntry[] | null>(null);
  const [failed, setFailed] = useState<{ message: string; off: boolean } | null>(null);
  const [kind, setKind] = useState<LibraryKind>('skill');
  const [query, setQuery] = useState('');
  const [chosen, setChosen] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [making, setMaking] = useState(false);
  const [gone, setGone] = useState<LibraryEntry | null>(null);
  const forget = useCallback(() => setGone(null), []);

  const load = useCallback(async (): Promise<void> => {
    try {
      setEntries((await api.library()).entries);
      setFailed(null);
    } catch (cause) {
      setFailed({ message: why(cause, 'The library did not load.'), off: cause instanceof ApiError && (cause.status === 501 || cause.status === 403) });
    }
  }, []);
  useEffect(() => {
    void load();
    // The files change outside too: another tool writes in the same folder.
    window.addEventListener('focus', load);
    return () => window.removeEventListener('focus', load);
  }, [load]);
  useEffect(() => {
    if (seed) { setKind('skill'); setDraft(null); setMaking(true); }
  }, [seed]);

  const ofKind = useMemo(() => (entries ?? []).filter((entry) => entry.kind === kind), [entries, kind]);
  const shown = useMemo(() => searchLibrary(ofKind, query), [ofKind, query]);
  const current = shown.find((entry) => key(entry) === chosen) ?? shown[0];
  const writing = making || draft !== null;

  const open = (next: LibraryEntry | null): void => {
    setDraft(null);
    setMaking(false);
    onSeedUsed();
    setChosen(next && key(next));
  };
  const save = async (next: Draft): Promise<void> => {
    try {
      const saved = await api.saveLibrary(next);
      await load();
      setQuery('');
      setKind(saved.kind);
      open(saved);
      onToast(next.revision ? 'Saved.' : `${saved.name} is in the library. Every agent of this machine can use it.`);
    } catch (cause) {
      onToast(why(cause, 'It was not saved.'));
    }
  };
  const remove = async (entry: LibraryEntry): Promise<void> => {
    try {
      await api.deleteLibrary(entry.kind, entry.id);
      setChosen(null);
      setGone(entry);
    } catch (cause) {
      onToast(why(cause, 'It was not deleted.'));
    }
    await load();
  };
  const putBack = async (entry: LibraryEntry): Promise<void> => {
    setGone(null);
    try {
      await api.restoreLibrary(entry.kind, entry.id);
      setKind(entry.kind);
      setChosen(key(entry));
    } catch (cause) {
      onToast(why(cause, 'It was not put back.'));
    }
    await load();
  };

  if (failed && !entries) {
    return (
      <div className="kp-vault-state" role="alert">
        <p>{failed.message}</p>
        {!failed.off && <button type="button" className="kp-vault-btn" onClick={() => void load()}>Try again</button>}
      </div>
    );
  }
  if (!entries) return <div className="kp-vault-state" aria-busy="true">Opening the library…</div>;

  return (
    <div className={`kp-plans kp-library${chosen || writing ? ' has-open' : ''}`}>
      <aside className="kp-plans-list" aria-label="Library">
        <button type="button" className="cc-btn cc-btn-primary kp-library-new" onClick={() => { setDraft(null); setMaking(true); }}><Plus size={15} aria-hidden="true" /> New {KIND[kind].one}</button>
        <div className="kp-ag-segmented" role="tablist" aria-label="What to show">
          {(['skill', 'prompt'] as const).map((item) => (
            <button key={item} type="button" role="tab" aria-selected={kind === item} className={`kp-ag-seg-btn ${kind === item ? 'active' : ''}`} onClick={() => { setKind(item); open(null); }}>
              {KIND[item].many} <span className="cc-num">{entries.filter((entry) => entry.kind === item).length}</span>
            </button>
          ))}
        </div>
        <label className="kp-vault-search">
          <Search size={13} aria-hidden="true" />
          <input type="search" aria-label="Search the library" placeholder="Search by name or by what it does" value={query} onChange={(event) => setQuery(event.target.value)} />
        </label>
        <div>
          {shown.map((entry) => (
            <button key={key(entry)} type="button" className="kp-library-row" aria-current={(!writing && current === entry) || undefined} onClick={() => open(entry)}>
              <strong>{entry.kind === 'skill' ? entry.name : entry.id}</strong>
              {entry.description && <small>{entry.description}</small>}
            </button>
          ))}
        </div>
        {shown.length === 0 && query && <p>Nothing found.</p>}
      </aside>

      {draft ? (
        <Editor key={`${key(draft)}:${draft.revision ?? 'new'}`} draft={draft} onSave={save} onCancel={() => open(draft.revision ? { ...current, kind: draft.kind, id: draft.id } : null)} />
      ) : making ? (
        <Maker key={kind} kind={kind} seed={seed} onReady={setDraft} onCancel={() => open(null)} />
      ) : current ? (
        <Page key={key(current)} entry={current} onBack={() => setChosen(null)} onUse={onUse} onEdit={setDraft} onDelete={() => void remove(current)} onToast={onToast} />
      ) : (
        <div className="kp-plans-none">
          <h2>{query ? 'Nothing found' : `No ${KIND[kind].many.toLowerCase()} yet`}</h2>
          {!query && <p>{kind === 'skill' ? 'A skill teaches the agents a way to work. Say what it is for and Kepler writes it.' : 'A prompt is a request you make often, ready to send.'}</p>}
        </div>
      )}
      {gone && <UndoBar name={gone.name} onUndo={() => void putBack(gone)} onGone={forget} />}
    </div>
  );
}

interface PageProps {
  entry: LibraryEntry;
  onBack: () => void;
  onUse: (text: string) => void;
  onEdit: (draft: Draft) => void;
  onDelete: () => void;
  onToast: (message: string) => void;
}

function Page({ entry, onBack, onUse, onEdit, onDelete, onToast }: PageProps): ReactElement {
  const [document, setDocument] = useState<LibraryDocument | null>(null);
  const [failed, setFailed] = useState('');
  const { kind, id, updatedAt } = entry;
  useEffect(() => {
    let live = true;
    api.libraryEntry(kind, id).then((found) => { if (live) setDocument(found); }, (cause) => { if (live) setFailed(why(cause, 'It did not open.')); });
    return () => { live = false; };
  }, [kind, id, updatedAt]);
  const copy = async (): Promise<void> => {
    try {
      await navigator.clipboard.writeText(document!.text);
      onToast('Copied.');
    } catch {
      onToast('The browser did not let Kepler copy it.');
    }
  };
  return (
    <article className="kp-plan" aria-label={entry.name}>
      <div className="kp-plan-bar">
        <button type="button" className="kp-plan-icon kp-plan-back" aria-label="All the library" onClick={onBack}><ArrowLeft size={16} aria-hidden="true" /></button>
        <span className="kp-plan-tools">
          <button type="button" disabled={!document} onClick={() => void copy()}><Copy size={14} aria-hidden="true" /> <span>Copy</span></button>
          <button type="button" disabled={!document} onClick={() => onEdit({ kind, id, text: document!.text, revision: document!.revision })}><Pencil size={14} aria-hidden="true" /> <span>Edit</span></button>
          <button type="button" className="is-danger" onClick={onDelete}><Trash2 size={14} aria-hidden="true" /> <span>Delete</span></button>
        </span>
      </div>
      <h1>{entry.name}</h1>
      <div className="kp-library-head">
        {kind === 'skill' && entry.description && <p>{entry.description}</p>}
        <div>
          <button type="button" className="cc-btn cc-btn-primary" disabled={!document} onClick={() => onUse(asMessage(kind, id, document!.text))}><MessageSquare size={14} aria-hidden="true" /> Use in chat</button>
          <small>{entry.byHand ? 'Only when you call it by name' : kind === 'skill' ? `Agents pick it up by themselves, or you type /${entry.name}` : `Type / in the chat to find it`} · changed {sinceLabel(updatedAt)} ago</small>
        </div>
      </div>
      {kind === 'skill' && document && <SkillTrial text={document.text} />}
      {failed ? <p role="alert">{failed}</p> : document ? <div className="kp-library-text"><MarkdownView markdown={withoutHead(document.text)} /></div> : <p aria-busy="true">Opening…</p>}
    </article>
  );
}

/** A sentence in, a whole file out. */
function Maker({ kind, seed, onReady, onCancel }: { kind: LibraryKind; seed: string; onReady: (draft: Draft) => void; onCancel: () => void }): ReactElement {
  const [ask, setAsk] = useState(seed);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState('');
  useEffect(() => { if (seed) setAsk(seed); }, [seed]);
  const write = async (): Promise<void> => {
    setBusy(true);
    setFailed('');
    try {
      onReady({ kind, ...(await api.draftLibrary(kind, ask)) });
    } catch (cause) {
      setFailed(why(cause, 'It was not written.'));
      setBusy(false);
    }
  };
  return (
    <form className="kp-plan kp-library-maker" onSubmit={(event) => { event.preventDefault(); void write(); }}>
      <h1>{kind === 'skill' ? 'What should the agents learn to do?' : 'What do you ask for often?'}</h1>
      <p>{kind === 'skill' ? 'Say it as you would to a person: what to do, when, and what must never happen.' : 'Say what you want to get and for whom. The parts that change each time become blanks to fill.'}</p>
      <textarea className="cc-input" autoFocus rows={7} aria-label="What it is for" value={ask} disabled={busy} placeholder={kind === 'skill' ? 'Before a release, read the notes of the last one, run every test, and stop if one is red' : 'A short post that explains one thing we learned today'} onChange={(event) => setAsk(event.target.value)} />
      {failed && <p role="alert">{failed}</p>}
      <footer>
        <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || !ask.trim()}><Sparkles size={15} aria-hidden="true" /> {busy ? 'Writing it…' : 'Write it for me'}</button>
        <button type="button" className="cc-btn" disabled={busy} onClick={() => onReady({ kind, id: '', text: blankText(kind) })}>Write it myself</button>
        <button type="button" className="cc-btn" onClick={onCancel}>Cancel</button>
      </footer>
      {busy && <p aria-live="polite">It can take a minute. You read it before it is saved. What you write goes to the model set for this Kepler.</p>}
    </form>
  );
}

function Editor({ draft, onSave, onCancel }: { draft: Draft; onSave: (draft: Draft) => Promise<void>; onCancel: () => void }): ReactElement {
  const [name, setName] = useState(draft.id);
  const [text, setText] = useState(draft.text);
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const fresh = !draft.revision;
  const id = fresh ? fileName(name) : draft.id;
  const save = async (): Promise<void> => {
    setBusy(true);
    await onSave({ ...draft, id, text });
    setBusy(false);
  };
  return (
    <form className="kp-plan kp-plan-edit kp-library-edit" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      <h1>{fresh ? `New ${KIND[draft.kind].one}` : `Edit ${draft.id}`}</h1>
      {fresh && <label>Name<input className="cc-input" value={name} autoFocus={!name} placeholder={draft.kind === 'prompt' ? 'video/launch' : 'release-check'} onChange={(event) => setName(event.target.value)} /></label>}
      <div className="kp-ag-segmented kp-plan-tabs" role="tablist" aria-label="Text">
        <button type="button" role="tab" aria-selected={!preview} className={`kp-ag-seg-btn ${preview ? '' : 'active'}`} onClick={() => setPreview(false)}>Write</button>
        <button type="button" role="tab" aria-selected={preview} className={`kp-ag-seg-btn ${preview ? 'active' : ''}`} onClick={() => setPreview(true)}>Read</button>
      </div>
      {preview ? <div className="kp-library-text"><MarkdownView markdown={withoutHead(text)} /></div> : <textarea className="cc-input is-code" aria-label="Text" rows={24} value={text} spellCheck={false} onChange={(event) => setText(event.target.value)} />}
      {draft.kind === 'skill' && <SkillTrial text={text} />}
      <footer>
        <button type="button" className="cc-btn" onClick={onCancel}>Cancel</button>
        <button type="submit" className="cc-btn cc-btn-primary" disabled={busy || !id || !text.trim() || (!fresh && text === draft.text)}>{busy ? 'Saving…' : fresh ? 'Add to the library' : 'Save'}</button>
      </footer>
    </form>
  );
}
