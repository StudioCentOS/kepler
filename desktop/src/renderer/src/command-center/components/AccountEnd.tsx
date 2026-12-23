import { useState, type FormEvent, type ReactElement } from 'react';
import { api } from '../apiClient';
import { downloadTextArtifact } from '../uiPrimitives';
import { Surface } from './Surface';
import './accountEnd.css';

/** The person takes their data with them, or deletes the account by writing its address. */
export function AccountEnd({ email, onGone }: { email: string; onGone: () => void }): ReactElement {
  const [asked, setAsked] = useState(false);
  const [typed, setTyped] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function attempt(work: () => Promise<void>): Promise<void> {
    setBusy(true);
    setError('');
    try {
      await work();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'It did not work. Try again.');
    } finally {
      setBusy(false);
    }
  }

  const download = () => attempt(async () => {
    downloadTextArtifact('kepler-account.json', JSON.stringify(await api.exportAccount(), null, 2), 'application/json');
  });

  const remove = (event: FormEvent) => {
    event.preventDefault();
    void attempt(async () => {
      await api.deleteAccount(typed.trim());
      onGone();
    });
  };

  return (
    <Surface
      title="Your data"
      note="Download what Kepler holds about you, or delete the account."
      side={
        <div className="kp-account-end-foot">
          <button type="button" className="cc-btn cc-btn-sm" disabled={busy} onClick={() => void download()}>Download</button>
          {!asked && (
            <button type="button" className="cc-btn cc-btn-sm cc-btn-danger" onClick={() => setAsked(true)}>Delete account</button>
          )}
        </div>
      }
    >
      {asked && (
        <form className="kp-account-end" onSubmit={remove}>
          <p>
            This cannot be undone. A workspace only you are in is deleted with all its projects. In a workspace you
            share, the work stays and your name leaves it.
          </p>
          <label htmlFor="kp-account-end-email">Write {email} to delete the account</label>
          <input
            id="kp-account-end-email"
            className="cc-input"
            type="email"
            autoComplete="off"
            autoFocus
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
          />
          <div className="kp-account-end-foot">
            <button type="button" className="cc-btn kp-touch-btn" disabled={busy} onClick={() => { setAsked(false); setTyped(''); setError(''); }}>
              Cancel
            </button>
            <button
              type="submit"
              className="cc-btn cc-btn-danger kp-touch-btn"
              disabled={busy || typed.trim().toLowerCase() !== email.toLowerCase()}
            >
              {busy ? 'Deleting…' : 'Delete account'}
            </button>
          </div>
        </form>
      )}
      {error && <p className="kp-account-end-error" role="alert">{error}</p>}
    </Surface>
  );
}
