import { useState, type ReactElement } from 'react';
import { GitMerge, GitBranch, Trash2 } from 'lucide-react';
import { api } from '../apiClient';

/** Lines and files of a unified diff, counted the way a person reads «3 files, +40 −2». */
export function diffStats(diff: string): { files: number; added: number; removed: number } {
  let files = 0;
  let added = 0;
  let removed = 0;
  for (const line of diff.split('\n')) {
    if (line.startsWith('diff --git ')) files += 1;
    else if (line.startsWith('+') && !line.startsWith('+++')) added += 1;
    else if (line.startsWith('-') && !line.startsWith('---')) removed += 1;
  }
  return { files, added, removed };
}

type Step =
  | { kind: 'idle' }
  | { kind: 'busy'; what: string }
  | { kind: 'changes'; diff: string; commits: number; main: string }
  | { kind: 'merged'; main: string }
  | { kind: 'discarded' }
  | { kind: 'failed'; message: string };

/** The three things to do with a finished branch, in the chat where the work was asked for. */
export function ResultActions({ projectId, branch }: { projectId?: string; branch: string }): ReactElement {
  const [step, setStep] = useState<Step>({ kind: 'idle' });
  const [sure, setSure] = useState<'merge' | 'discard' | null>(null);

  async function workspace(): Promise<string> {
    const found = (await api.listWorkspaceWorktrees(projectId)).worktrees.find((tree) => tree.branch === branch);
    if (!found) throw new Error('The workspace of this branch is gone: it was merged or removed already.');
    return found.path;
  }

  async function run(what: string, work: () => Promise<Step>): Promise<void> {
    setStep({ kind: 'busy', what });
    setSure(null);
    try {
      setStep(await work());
    } catch (error) {
      setStep({ kind: 'failed', message: error instanceof Error ? error.message : 'Something went wrong.' });
    }
  }

  const busy = step.kind === 'busy';
  if (step.kind === 'merged') return <p className="kp-result-done" role="status">Merged into {step.main}.</p>;
  if (step.kind === 'discarded') return <p className="kp-result-done" role="status">Discarded. The branch and its workspace are gone.</p>;

  return (
    <div className="kp-result">
      <div className="kp-result-row">
        <span className="kp-result-branch"><GitBranch size={13} aria-hidden="true" />{branch}</span>
        <button
          type="button"
          className="kp-decision-secondary"
          disabled={busy}
          onClick={() =>
            run('Reading the changes', async () => {
              const diff = await api.getWorkspaceWorktreeDiff(await workspace(), projectId);
              return { kind: 'changes', diff: diff.diff, commits: diff.commitCount, main: diff.mainBranch };
            })
          }
        >
          See changes
        </button>
        {sure === 'merge' ? (
          <button
            type="button"
            className="kp-decision-secondary kp-result-confirm"
            disabled={busy}
            onClick={() =>
              run('Merging', async () => {
                const done = await api.mergeWorkspaceWorktree(await workspace(), undefined, projectId);
                return { kind: 'merged', main: done.mainBranch };
              })
            }
          >
            Yes, merge into the main branch
          </button>
        ) : (
          <button type="button" className="kp-decision-secondary" disabled={busy} onClick={() => setSure('merge')}>
            <GitMerge size={14} aria-hidden="true" /> Merge
          </button>
        )}
        {sure === 'discard' ? (
          <button
            type="button"
            className="kp-decision-secondary kp-result-confirm"
            disabled={busy}
            onClick={() =>
              run('Discarding', async () => {
                await api.removeWorkspaceWorktree(await workspace(), projectId);
                return { kind: 'discarded' };
              })
            }
          >
            Yes, throw this work away
          </button>
        ) : (
          <button type="button" className="kp-decision-secondary" disabled={busy} onClick={() => setSure('discard')}>
            <Trash2 size={14} aria-hidden="true" /> Discard
          </button>
        )}
        {sure && !busy && (
          <button type="button" className="kp-result-cancel" onClick={() => setSure(null)}>Cancel</button>
        )}
      </div>
      {busy && <p className="kp-result-note" role="status">{step.what}…</p>}
      {step.kind === 'failed' && <p className="kp-result-note is-error" role="alert">{step.message}</p>}
      {step.kind === 'changes' && <Changes diff={step.diff} commits={step.commits} main={step.main} />}
    </div>
  );
}

function Changes({ diff, commits, main }: { diff: string; commits: number; main: string }): ReactElement {
  const stats = diffStats(diff);
  if (!diff.trim()) return <p className="kp-result-note" role="status">No difference from {main}.</p>;
  return (
    <div className="kp-result-changes">
      <p className="kp-result-note" role="status">
        {stats.files} {stats.files === 1 ? 'file' : 'files'}, <b className="is-add">+{stats.added}</b> <b className="is-del">−{stats.removed}</b>, {commits} {commits === 1 ? 'commit' : 'commits'} ahead of {main}
      </p>
      <pre className="kp-result-diff" tabIndex={0} aria-label="Changes">{diff.length > 20000 ? `${diff.slice(0, 20000)}\n… (cut here)` : diff}</pre>
    </div>
  );
}
