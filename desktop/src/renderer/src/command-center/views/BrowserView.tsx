import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import type { BrowserLevel, BrowserPluginState } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { useAsk } from '../components/InstallConfirm';
import { removal } from '../installSummary';
import { requestPage } from '../appRequests';
import { BROWSER_PLUGIN, isPluginOn } from '../ownPlugins';
import { formatRelativeTime } from '../agentManagerHelpers';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';

const LEVELS: ReadonlyArray<{ id: BrowserLevel; name: string; note: string }> = [
  { id: 'look', name: 'Look', note: 'Agents open and read the pages. They press nothing.' },
  { id: 'ask', name: 'Ask', note: 'Before every click and every word typed, the request waits for you in the Inbox.' },
  { id: 'act', name: 'Act', note: 'Agents click and type by themselves. Passwords and cards stay yours.' },
];

const cookieCount = (count: number): string => (count === 1 ? '1 cookie' : `${count} cookies`);

export function BrowserView({ canChoose }: { canChoose: boolean }): ReactElement {
  const { ask, question } = useAsk();
  const [state, setState] = useState<BrowserPluginState | null>(null);
  const [picture, setPicture] = useState<string | null>(null);
  const [off, setOff] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [said, setSaid] = useState('');
  const [site, setSite] = useState('');

  const load = useCallback(async () => {
    try {
      const { plugins } = await api.getStorePlugins();
      const on = isPluginOn(plugins, BROWSER_PLUGIN);
      setOff(!on);
      if (!on) return;
      const now = await api.getBrowser();
      setState(now);
      setPicture(now.open ? (await api.getBrowserPicture()).jpeg ?? null : null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'Could not read the browser');
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') void load();
    }, 4000);
    return () => window.clearInterval(timer);
  }, [load]);

  async function change(work: () => Promise<string>): Promise<boolean> {
    setBusy(true);
    setError('');
    setSaid('');
    try {
      setSaid(await work());
      await load();
      return true;
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'Not saved');
      return false;
    } finally {
      setBusy(false);
    }
  }

  const save = (level: BrowserLevel, sites: string[], account = state?.account ?? null): Promise<boolean> =>
    change(async () => {
      await api.setBrowser(level, sites, account);
      return 'Saved. The browser starts again with these rules.';
    });

  async function add(event: FormEvent): Promise<void> {
    event.preventDefault();
    if (state && site.trim() && (await save(state.level, [...state.sites, site.trim()]))) setSite('');
  }

  async function bring(file: File | undefined): Promise<void> {
    if (!file) return;
    await change(async () => {
      let cookies: unknown;
      try {
        cookies = JSON.parse(await file.text());
      } catch {
        throw new Error('This file is not JSON.');
      }
      const { kept, left_out: out } = await api.setBrowserCookies(cookies);
      return `${cookieCount(kept)} kept${out > 0 ? `, ${out} of other sites left out` : ''}. Delete the file: whoever has it is signed in as you.`;
    });
  }

  const locked = busy || !canChoose;
  return (
    <div className="kp-page-scroll">
      <div className="kp-view-page">
        <header className="kp-view-header">
          <div>
            <h1 className="kp-view-title">Browser</h1>
            <p className="kp-view-subtitle">A hidden browser for the agents. You choose the sites and how far they go.</p>
          </div>
        </header>
        {error && <div className="cc-alert" role="alert">{error}</div>}
        {said && <p role="status" className="kp-view-subtitle">{said}</p>}
        {off && (
          <Surface title="The Browser plugin is off">
            <p className="kp-sf-none">It lets agents open the sites you list, with your yes when you want it. Install it to have this page in the sidebar.</p>
            <div className="kp-sf-line"><button type="button" className="cc-btn cc-btn-sm cc-btn-primary" onClick={() => requestPage('plugins', 'browser')}>Open the Market</button></div>
          </Surface>
        )}
        {!off && state && (
          <>
            <Surface title="How far agents go" note={canChoose ? undefined : 'Only an owner or an admin changes this.'}>
              <fieldset className="kp-br-levels" disabled={locked}>
                <legend className="kp-sr-only">How far agents go</legend>
                {LEVELS.map((level) => (
                  <label key={level.id} className={state.level === level.id ? 'is-on' : undefined}>
                    <input type="radio" name="browser-level" checked={state.level === level.id} onChange={() => void save(level.id, state.sites)} />
                    <span><strong>{level.name}</strong><small>{level.note}</small></span>
                  </label>
                ))}
              </fieldset>
            </Surface>

            {state.accounts.length > 0 && (
              <Surface title="Who they are" note="The er0s browser of this computer, already signed in. What pays, sends, publishes or deletes stays yours.">
                <fieldset className="kp-br-levels" disabled={locked}>
                  <legend className="kp-sr-only">Who they are</legend>
                  {[null, ...state.accounts].map((name) => (
                    <label key={name ?? ''} className={(state.account ?? null) === name ? 'is-on' : undefined}>
                      <input type="radio" name="browser-account" checked={(state.account ?? null) === name} onChange={() => void save(state.level, state.sites, name)} />
                      <span><strong>{name ?? 'Nobody'}</strong><small>{name ? 'Agents open the sites below as this account.' : 'An empty browser, signed out.'}</small></span>
                    </label>
                  ))}
                </fieldset>
              </Surface>
            )}

            <Surface title={`Sites (${state.sites.length})`} note="No other site opens. A site brings its subdomains.">
              <ul className="kp-sf-rows">
                {state.sites.map((name) => {
                  const kept = state.cookies.find((cookies) => cookies.site === name)?.count ?? 0;
                  return (
                    <SurfaceRow key={name} title={name} note={state.account ? `Opens as ${state.account}` : kept > 0 ? `Opens signed in, with ${cookieCount(kept)}` : 'Opens signed out'}>
                      <div className="kp-sf-line">
                        {kept > 0 && (
                          <button type="button" className="cc-btn cc-btn-sm" disabled={locked} onClick={() => ask(removal('Forget', `the cookies of ${name}`, 'Agents open it signed out until you bring the file again.'), () => void change(async () => { await api.forgetBrowserCookies(name); return `The cookies of ${name} are gone.`; }))}>
                            Forget cookies
                          </button>
                        )}
                        <button type="button" className="cc-btn cc-btn-sm" aria-label={`Remove ${name}`} title={`Remove ${name}`} disabled={locked} onClick={() => ask(removal('Remove', name, 'Agents can no longer open it.', ...(kept > 0 ? ['Its cookies are deleted.'] : [])), () => void save(state.level, state.sites.filter((other) => other !== name)))}>
                          <Trash2 size={13} aria-hidden="true" />
                        </button>
                      </div>
                    </SurfaceRow>
                  );
                })}
              </ul>
              <form className="kp-sf-line kp-sf-foot" onSubmit={(event) => void add(event)}>
                <input className="cc-input" aria-label="Site to add" placeholder="example.com or localhost:3000" value={site} disabled={locked} onChange={(event) => setSite(event.target.value)} />
                <button type="submit" className="cc-btn cc-btn-sm" disabled={locked || !site.trim()}>
                  <Plus size={13} aria-hidden="true" /> Add the site
                </button>
              </form>
              {state.sites.length > 0 && !state.account && (
                <div className="kp-sf-field">
                  <div>
                    <label htmlFor="browser-cookies">Open them signed in</label>
                    <p>The cookies a browser extension saves as JSON. Kepler keeps those of these sites, sealed, and never shows them.</p>
                  </div>
                  <input id="browser-cookies" type="file" accept=".json,application/json" disabled={locked} onChange={(event) => { void bring(event.target.files?.[0]); event.target.value = ''; }} />
                </div>
              )}
            </Surface>

            <Surface title={state.open ? state.title || 'Open' : 'Closed'} note={state.open ? state.url : 'It opens when an agent needs it, and closes after ten quiet minutes.'} side={<StatePill state={state.open ? 'ok' : 'off'}>{state.open ? 'Open' : 'Closed'}</StatePill>}>
              {picture && <img className="kp-br-picture" src={`data:image/jpeg;base64,${picture}`} alt="What the browser shows now" />}
              <ul className="kp-sf-rows">
                {state.steps.map((step, index) => (
                  <SurfaceRow key={`${step.at}-${index}`} title={step.what} note={formatRelativeTime(step.at)}>
                    <StatePill state={step.done ? 'ok' : 'bad'}>{step.done ? 'Done' : 'Not done'}</StatePill>
                  </SurfaceRow>
                ))}
              </ul>
            </Surface>
          </>
        )}
      </div>
      {question}
    </div>
  );
}
