import { useState } from 'react';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { removal } from '../installSummary';
import { ConfirmDialog } from '../components/UiStates';
import type { OpenVsxExtension } from '../../../../shared/workspaceTools';

export function OpenVsxCatalog() {
  const bridge = window.kepler?.workspaceEditor;
  const { ask, question } = useAsk();
  const [query, setQuery] = useState('');
  const [entries, setEntries] = useState<OpenVsxExtension[]>();
  const [installed, setInstalled] = useState<string[]>();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');
  const [pendingInstall, setPendingInstall] = useState<{ id: string; version: string } | null>(null);

  async function run(task: () => Promise<void>) {
    setBusy(true);
    setMessage('');
    try { await task(); }
    catch (error) { setMessage(error instanceof Error ? error.message : String(error)); }
    finally { setBusy(false); }
  }

  async function list() {
    if (!bridge) return;
    setInstalled((await bridge.compatibleEditor({ action: 'list' })).split('\n')
      .map((item) => item.trim()).filter((item) => /^[\w.-]+@[\w.-]+$/.test(item)));
  }

  return (
    <section className="cc-panel" aria-labelledby="vdo-openvsx">
      <div className="cc-panel-head">
        <div>
          <h2 id="vdo-openvsx" className="cc-panel-title">Open VSX Extensions</h2>
          <span className="cc-panel-sub">Extensions run in an isolated VSCodium window with a Kepler profile.</span>
        </div>
      </div>
      <div className="cc-panel-body cc-stack-md">
        <form onSubmit={(event) => {
          event.preventDefault();
          void run(async () => setEntries((await api.searchOpenVsx(query)).entries));
        }}>
          <label className="cc-label" htmlFor="vdo-openvsx-query">Find an extension</label>
          <div className="vdo-workspace-actions">
            <input
              id="vdo-openvsx-query"
              className="cc-input"
              minLength={2}
              maxLength={100}
              required
              placeholder="e.g. eslint, prettier, rust-analyzer"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <button className="cc-btn cc-btn-primary kp-touch-btn" disabled={busy || query.trim().length < 2}>
              Search Open VSX
            </button>
          </div>
        </form>
        <div className="vdo-workspace-actions">
          <button type="button" className="cc-btn kp-touch-btn" disabled={busy || !bridge} onClick={() => void run(list)}>
            List installed extensions
          </button>
          <button
            type="button"
            className="cc-btn kp-touch-btn"
            disabled={busy || !bridge}
            onClick={() => void run(async () => {
              if (!bridge || !await bridge.currentFolder()) throw new Error('Open a project folder in Kepler first.');
              await bridge.compatibleEditor({ action: 'open' });
            })}
          >
            Open project in VSCodium
          </button>
        </div>
        {(message || busy || entries?.length === 0) && (
          <p className="cc-row-meta" role="status">
            {message || (busy ? 'Working…' : 'No extension matched.')}
          </p>
        )}
        {installed && (
          <ul className="vdo-workspace-items" aria-label="Installed extensions">
            {installed.map((entry) => (
              <li key={entry}>
                <span className="cc-mono">{entry}</span>
                <button
                  type="button"
                  className="cc-btn cc-btn-sm"
                  disabled={busy || !bridge}
                  onClick={() => ask(removal('Remove', entry.split('@')[0]!, 'It leaves the VSCodium profile of Kepler. You can install it again from here.'), () => void run(async () => {
                    await bridge?.compatibleEditor({ action: 'remove', id: entry.split('@')[0] });
                    await list();
                  }))}
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
        {entries && entries.length > 0 && (
          <ul className="vdo-workspace-items">
            {entries.map(({ namespace, name, version, title, description }) => {
              const id = `${namespace}.${name}`;
              return (
                <li key={id}>
                  <div>
                    <a href={`https://open-vsx.org/extension/${namespace}/${name}`} target="_blank" rel="noreferrer">{title}</a>
                    <div className="cc-row-meta cc-mono">{id} · {version}</div>
                    <p className="cc-row-meta">{description}</p>
                  </div>
                  <button
                    type="button"
                    className="cc-btn kp-touch-btn"
                    disabled={busy || !bridge}
                    onClick={() => setPendingInstall({ id, version })}
                  >
                    Install in VSCodium
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      <ConfirmDialog
        open={Boolean(pendingInstall)}
        title="Install VSCodium Extension"
        description={
          pendingInstall
            ? `Install ${pendingInstall.id} (${pendingInstall.version}) into the Kepler VSCodium profile? Extensions execute with your local user permissions.`
            : ''
        }
        confirmLabel="Install Extension"
        busy={busy}
        onCancel={() => setPendingInstall(null)}
        onConfirm={async () => {
          const target = pendingInstall;
          if (!target) return;
          setPendingInstall(null);
          await run(async () => {
            await bridge?.compatibleEditor({ action: 'install', id: target.id, version: target.version });
            await list();
          });
        }}
      />
      {question}
    </section>
  );
}
