// One place for everything about a plugin: identity, state, what it needs, why it does not work
// yet, and every action it has. Opened from the catalog card; the catalog stays behind it.
import { useState, type FormEvent, type ReactElement } from 'react';
import {
  ArrowLeft,
  Check,
  Download,
  ExternalLink,
  KeyRound,
  Power,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react';
import type { CuratedPluginCatalogItem, InstalledPlugin } from '../../../../shared/storeCatalog';
import {
  PLUGIN_STAGE_LABELS,
  pluginDiagnostics,
  pluginKindExplanation,
  pluginRequirements,
  pluginStage,
  pluginStageTone,
  type PluginFacts,
} from '../../../../shared/pluginPresentation';
import type { Project } from '../../../../shared/commandCenter';
import { brandTile } from './brandTile';
import { PluginCheck, PROJECT_CHECKS } from './PluginCheck';
import { SideSheet } from './UiStates';

export interface PluginDetailSheetProps {
  installed: InstalledPlugin | null;
  curated: CuratedPluginCatalogItem | null;
  installedMcpSlugs: ReadonlySet<string>;
  canGovern: boolean;
  busy: boolean;
  error: string | null;
  projects: readonly Project[];
  onClose: () => void;
  onInstall: () => void;
  onToggle: () => void;
  onRemove: () => void;
  onSaveConfig: (input: { endpointUrl: string; secret: string }) => Promise<boolean>;
  onClearSecret: () => void;
}

export function PluginDetailSheet({
  installed,
  curated,
  installedMcpSlugs,
  canGovern,
  busy,
  error,
  projects,
  onClose,
  onInstall,
  onToggle,
  onRemove,
  onSaveConfig,
  onClearSecret,
}: PluginDetailSheetProps): ReactElement | null {
  const [configuring, setConfiguring] = useState(false);
  const [endpointUrl, setEndpointUrl] = useState(installed?.endpointUrl ?? '');
  const [secret, setSecret] = useState('');

  if (!installed && !curated) return null;

  const name = installed?.name ?? curated?.name ?? 'Plugin';
  const publisher = installed?.publisher ?? curated?.publisher ?? 'community';
  const version = installed?.version ?? curated?.version ?? '1.0.0';
  const category = installed?.category ?? curated?.category ?? 'language';
  const description = installed?.description ?? curated?.description ?? '';
  const capabilities = installed?.capabilities ?? curated?.capabilities ?? [];
  const docsUrl = installed?.docsUrl ?? curated?.docsUrl;
  const setupHint = installed?.setupHint ?? curated?.setupHint;

  const facts: PluginFacts = {
    builtIn: installed?.builtIn ?? curated?.builtIn,
    setupRequired: installed?.setupRequired ?? curated?.setupRequired,
    enabled: installed?.enabled ?? true,
    hasSecret: installed?.hasSecret ?? false,
    secretEnvVar: installed?.secretEnvVar ?? curated?.secretEnvVar,
    companionMcpSlug: installed?.companionMcpSlug ?? curated?.companionMcpSlug,
    endpointUrl: installed?.endpointUrl,
    notConnected: installed?.notConnected ?? curated?.notConnected,
  };
  const stage = pluginStage({ ...facts, installed: Boolean(installed) }, { installedMcpSlugs });
  const tone = pluginStageTone(stage);
  const requirements = pluginRequirements(facts, { installedMcpSlugs });
  const diagnostics = pluginDiagnostics({ ...facts, installed: Boolean(installed) }, { installedMcpSlugs });
  const tile = brandTile(`${installed?.slug ?? curated?.slug ?? name} ${category}`);
  const canConfigure = Boolean(installed && !facts.notConnected && (facts.setupRequired || facts.secretEnvVar || facts.endpointUrl));
  const mayChange = canGovern && !busy;

  const submitConfig = (event: FormEvent): void => {
    event.preventDefault();
    void onSaveConfig({ endpointUrl: endpointUrl.trim(), secret: secret.trim() }).then((saved) => {
      if (!saved) return;
      setConfiguring(false);
      setSecret('');
    });
  };

  return (
    <SideSheet open title={name} subtitle={`${publisher} · v${version}`} onClose={onClose} width="md">
      <div className="kp-plugin-detail">
        <div className="kp-plugin-identity">
          <span
            className="kp-plugin-tile"
            style={{ background: tile.bg, color: tile.fg }}
            aria-hidden="true"
          >
            {tile.icon}
          </span>
          <div className="kp-plugin-identity-text">
            <div className="kp-plugin-fullname">{name}</div>
            <div className="kp-plugin-meta cc-mono">
              {publisher} · v{version} · {category}
            </div>
          </div>
          <span className={`kp-plugin-badge kp-plugin-badge--${tone}`}>{PLUGIN_STAGE_LABELS[stage]}</span>
        </div>

        <p className="kp-plugin-kind">{pluginKindExplanation(stage)}</p>
        {facts.notConnected && <p className="kp-plugin-kind">{facts.notConnected}</p>}

        <div>
          <div className="cc-row-title">Description</div>
          <p className="cc-panel-sub">{description || 'No description declared.'}</p>
        </div>

        <div>
          <div className="cc-row-title">{facts.notConnected ? 'What it is meant to do' : 'Capabilities'}</div>
          {capabilities.length > 0 ? (
            <ul className="kp-plugin-chips">
              {capabilities.map((capability) => (
                <li key={capability} className="kp-plugin-chip cc-mono">
                  {capability}
                </li>
              ))}
            </ul>
          ) : (
            <p className="cc-panel-sub">None declared.</p>
          )}
        </div>

        <div>
          <div className="cc-row-title">Requirements</div>
          {requirements.length > 0 ? (
            <ul className="kp-plugin-requirements">
              {requirements.map((requirement) => (
                <li key={requirement.key} className="kp-plugin-requirement">
                  <span
                    className={`kp-plugin-requirement-mark ${requirement.met ? 'met' : 'missing'}`}
                    aria-hidden="true"
                  >
                    {requirement.met ? <Check size={13} /> : <X size={13} />}
                  </span>
                  <span>
                    <span className="kp-plugin-requirement-label">{requirement.label}</span>
                    <span className="kp-plugin-requirement-detail">{requirement.detail}</span>
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="cc-panel-sub">No credential or companion server is declared.</p>
          )}
          {setupHint && <p className="cc-panel-sub kp-plugin-hint">{setupHint}</p>}
        </div>

        <div>
          <div className="cc-row-title">
            <ShieldCheck size={13} aria-hidden="true" /> Permissions
          </div>
          <p className="cc-panel-sub">
            Runs with the workspace permissions of the CLI that loads it. No plugin gets a secret unless
            the workspace already stores one for it.
          </p>
        </div>

        {installed?.enabled && PROJECT_CHECKS.has(installed.slug) && <PluginCheck slug={installed.slug} projects={projects} />}

        {(diagnostics.length > 0 || error) && (
          <div className="kp-plugin-diagnostics" role="status">
            <div className="cc-row-title">Diagnostics</div>
            <ul>
              {error && <li className="kp-plugin-diagnostic--error">{error}</li>}
              {diagnostics.map((diagnostic) => (
                <li key={diagnostic}>{diagnostic}</li>
              ))}
            </ul>
          </div>
        )}

        {docsUrl && (
          <a className="kp-plugin-docs" href={docsUrl} target="_blank" rel="noreferrer">
            <ExternalLink size={13} aria-hidden="true" />
            Publisher documentation
          </a>
        )}

        {!installed && curated && !facts.notConnected && (
          <div className="kp-plugin-actions">
            {canGovern ? (
              <button type="button" className="cc-btn cc-btn-primary" disabled={busy} onClick={onInstall}>
                <Download size={13} aria-hidden="true" />
                Install
              </button>
            ) : (
              <p className="cc-panel-sub">Read-only: an owner installs plugins in this workspace.</p>
            )}
          </div>
        )}

        {installed && (
          <>
            <div className="kp-plugin-actions">
              {canConfigure && !configuring && (
                <button
                  type="button"
                  className="cc-btn"
                  disabled={!mayChange}
                  onClick={() => {
                    setEndpointUrl(installed.endpointUrl ?? '');
                    setSecret('');
                    setConfiguring(true);
                  }}
                >
                  <KeyRound size={13} aria-hidden="true" />
                  Configure
                </button>
              )}
              {canGovern && (
                <button
                  type="button"
                  className={installed.enabled ? 'cc-btn' : 'cc-btn cc-btn-primary'}
                  disabled={!mayChange}
                  onClick={onToggle}
                >
                  <Power size={13} aria-hidden="true" />
                  {installed.enabled ? 'Disable' : 'Enable'}
                </button>
              )}
              {canGovern && !facts.builtIn && (
                <button type="button" className="cc-btn cc-btn-ghost" disabled={!mayChange} onClick={onRemove}>
                  <Trash2 size={13} aria-hidden="true" />
                  Remove
                </button>
              )}
            </div>

            {configuring && (
              <form className="kp-plugin-config" onSubmit={submitConfig}>
                <div className="cc-row-title">Configure {name}</div>
                <label className="kp-plugin-field">
                  <span className="cc-panel-sub">Endpoint URL (optional)</span>
                  <input
                    className="cc-input cc-mono"
                    placeholder="https://api.service.com"
                    value={endpointUrl}
                    onChange={(event) => setEndpointUrl(event.target.value)}
                  />
                </label>
                <label className="kp-plugin-field">
                  <span className="cc-panel-sub">
                    {facts.secretEnvVar ?? 'API token / secret'}
                    {installed.hasSecret ? ' (vaulted: enter a new value to rotate it)' : ''}
                  </span>
                  <input
                    className="cc-input cc-mono"
                    type="password"
                    autoComplete="off"
                    placeholder={installed.hasSecret ? 'Enter a new value to rotate' : 'Enter the token'}
                    value={secret}
                    onChange={(event) => setSecret(event.target.value)}
                  />
                </label>
                <div className="kp-plugin-config-actions">
                  {installed.hasSecret && (
                    <button
                      type="button"
                      className="cc-btn cc-btn-sm"
                      disabled={!mayChange}
                      onClick={onClearSecret}
                    >
                      Clear secret
                    </button>
                  )}
                  <span style={{ flex: 1 }} />
                  <button
                    type="button"
                    className="cc-btn cc-btn-sm"
                    disabled={busy}
                    onClick={() => setConfiguring(false)}
                  >
                    Cancel
                  </button>
                  <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={!mayChange}>
                    {busy ? 'Saving…' : 'Save to vault'}
                  </button>
                </div>
              </form>
            )}
          </>
        )}

        <div>
          <button type="button" className="cc-btn cc-btn-ghost" onClick={onClose}>
            <ArrowLeft size={13} aria-hidden="true" />
            Back to catalog
          </button>
        </div>
      </div>
    </SideSheet>
  );
}
