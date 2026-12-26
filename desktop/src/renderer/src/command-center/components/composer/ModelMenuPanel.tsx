// The model pill's menu, with the Orchestrator: picks who writes the answer and who it speaks as.
// Loaded when the menu is opened, so it stays out of the first bundle.
import { useState, type ReactElement, type ReactNode } from 'react';
import { Asterisk, Bot, Cpu, FileText, Gauge, KeyRound, Terminal } from 'lucide-react';
import type { ChatOptions } from '../../../../../shared/commandCenter';
import { chatCliPrefix, decodeChatModel, encodeChatModel } from '../../composerCliChoices';
import { ComposerMenu, MenuItem } from './ComposerMenu';
import { activeModel, effortLabel } from './ModelMenu';

type ChatModel = ChatOptions['models'][number];
type ChatCli = ChatOptions['clis'][number];

const WINDOW_NAMES: Record<string, string> = { five_hour: '5-hour limit', seven_day: 'Weekly limit' };
/** Lists longer than this get a filter. */
const FILTER_FROM = 8;

const modelIcon = (model: ChatModel): ReactElement =>
  model.source === 'claude' ? <Asterisk size={15} className="kp-cm-claude" /> : <Cpu size={14} />;

function FilteredList<T>({ items, name, render }: { items: T[]; name: (item: T) => string; render: (item: T) => ReactNode }): ReactElement {
  const [filter, setFilter] = useState('');
  const needle = filter.trim().toLowerCase();
  return (
    <>
      {items.length > FILTER_FROM && (
        <input
          type="search"
          className="kp-cm-filter"
          aria-label="Filter"
          placeholder="Filter"
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
          autoFocus
        />
      )}
      <div className="kp-cm-scroll">{items.filter((item) => name(item).toLowerCase().includes(needle)).map(render)}</div>
    </>
  );
}

/** The providers present in OpenCode's list, in the order the list gives them, with their menu names. */
export function openCodeProviders(models: string[]): { key: string; name: string }[] {
  const seen = new Set<string>();
  const providers: { key: string; name: string }[] = [];
  for (const model of models) {
    const key = model.includes('/') ? model.slice(0, model.indexOf('/')) : '';
    if (!key || seen.has(key)) continue;
    seen.add(key);
    providers.push({ key, name: openCodeParts(model).provider });
  }
  return providers;
}

/** OpenCode's free models: a row of provider chips narrows the list, and the text filter narrows it further. */
function OpenCodeList({ models, render }: { models: string[]; render: (name: string) => ReactNode }): ReactElement {
  const [provider, setProvider] = useState('');
  const providers = openCodeProviders(models);
  const shown = provider ? models.filter((model) => model.startsWith(`${provider}/`)) : ['', ...models];
  return (
    <>
      {providers.length > 1 && (
        <div className="kp-cm-effort kp-cm-chips" role="group" aria-label="Provider">
          <button type="button" aria-pressed={provider === ''} onClick={() => setProvider('')}>
            All
          </button>
          {providers.map((item) => (
            <button key={item.key} type="button" aria-pressed={provider === item.key} onClick={() => setProvider(item.key)}>
              {item.name}
            </button>
          ))}
        </div>
      )}
      <FilteredList items={shown} name={(name: string) => name || 'its own default'} render={render} />
    </>
  );
}

interface OrchestratorProps {
  anchor: HTMLElement;
  onClose: () => void;
  options: ChatOptions | null;
  modelId: string;
  onModel: (id: string) => void;
  onCli: (id: string) => void;
  effort: string;
  onEffort: (effort: string) => void;
  agentId: string;
  onAgent: (id: string) => void;
  onOpenModelSettings?: () => void;
}

/** Claude Code lists its families in lower case (`sonnet`); in a menu they read as names, with the version when the server knows it. */
export function cliModelLabel(cli: { id: string }, name: string, models: readonly Pick<ChatModel, 'id' | 'label'>[] = []): string {
  if (!name) return 'Its own default';
  const listed = cli.id === 'claude-code' && models.find((model) => model.id === encodeChatModel(cli.id, name));
  if (listed) return listed.label.replace(/^Claude /, '');
  if (cli.id === 'opencode') return openCodeParts(name).model;
  return cli.id === 'claude-code' ? name.charAt(0).toUpperCase() + name.slice(1) : name;
}

/** How the providers that are not simply capitalised are written. */
const PROVIDER_NAMES: Record<string, string> = {
  opencode: 'Zen',
  'opencode-go': 'Go',
  openvidia: 'OpenVidia',
  'openrouter-free': 'OpenRouter',
  tokenrouter: 'TokenRouter',
  orcarouter: 'OrcaRouter',
  locale: 'Local',
};

/** OpenCode names a model `provider/model`; the menu shows the model and says whose it is beside it. */
export function openCodeParts(name: string): { provider: string; model: string } {
  const at = name.indexOf('/');
  if (at < 0) return { provider: '', model: name };
  const provider = name.slice(0, at);
  return { provider: PROVIDER_NAMES[provider] ?? provider[0]!.toUpperCase() + provider.slice(1), model: name.slice(at + 1) };
}

export function ModelMenu(props: OrchestratorProps): ReactElement {
  const { options, modelId, onModel, onCli, effort, onEffort, agentId, onAgent, onClose, onOpenModelSettings } = props;
  const [sub, setSub] = useState<string | null>(null);
  const models = options?.models ?? [];
  const clis = options?.clis ?? [];
  const current = activeModel(options, modelId);
  const decoded = decodeChatModel(modelId);
  const currentCli = decoded ? clis.find((cli) => cli.id === decoded.cliId) : undefined;
  const efforts = currentCli?.efforts ?? (current?.source === 'claude' ? (options?.efforts ?? []) : []);
  const endpointModels = models.filter((m) => m.source === 'endpoint');
  const endpointName = options?.endpoint_name || 'Endpoint model';
  const chatClis = clis.filter((cli) => chatCliPrefix(cli.id));
  const agent = options?.agents.find((a) => a.id === agentId);

  const choose = (model: ChatModel): void => {
    onModel(model.id === options?.default_model ? 'auto' : model.id);
    onCli(decodeChatModel(model.id)?.cliId ?? '');
    onClose();
  };
  const chooseEncoded = (id: string): void => {
    onModel(id);
    onCli(decodeChatModel(id)?.cliId ?? '');
    onClose();
  };
  const cliModelRow = (cli: ChatCli, name: string): ReactElement => {
    const id = encodeChatModel(cli.id, name);
    return (
      <MenuItem
        key={id}
        icon={<Cpu size={14} />}
        label={cliModelLabel(cli, name, models)}
        hint={(id === modelId && cli.efforts.length > 0 && effortLabel(effort)) || (cli.id === 'opencode' && name ? openCodeParts(name).provider : undefined)}
        checked={id === modelId}
        onClick={() => chooseEncoded(id)}
      />
    );
  };
  const modelRow = (model: ChatModel): ReactElement => (
    <MenuItem
      key={model.id}
      icon={modelIcon(model)}
      label={model.label}
      hint={model.id === current?.id && model.source === 'claude' ? effortLabel(effort) : undefined}
      checked={model.id === current?.id}
      disabled={!model.available}
      title={model.available ? model.id : 'Claude Code is not installed on this machine'}
      onClick={() => choose(model)}
    />
  );

  const flyoutCli = sub?.startsWith('cli:') ? clis.find((cli) => `cli:${cli.id}` === sub) : undefined;
  const flyout = flyoutCli
    ? {
        title: flyoutCli.label,
        content: (
          flyoutCli.id === 'opencode' ? (
            <OpenCodeList models={flyoutCli.models} render={(name) => cliModelRow(flyoutCli, name)} />
          ) : (
            <FilteredList
              items={flyoutCli.id === 'claude-code' ? flyoutCli.models : ['', ...flyoutCli.models]}
              name={(name: string) => name || 'its own default'}
              render={(name: string) => cliModelRow(flyoutCli, name)}
            />
          )
        ),
      }
    : sub === 'endpoint'
      ? { title: `${endpointName} models`, content: <FilteredList items={endpointModels} name={(m: ChatModel) => m.id} render={modelRow} /> }
      : sub === 'usage'
        ? {
            title: 'Claude usage',
            content: options?.usage.length ? (
              <div className="kp-cm-scroll">
                {options.usage.map((window) => (
                  <div key={window.window} className="kp-cm-usage">
                    <span>{WINDOW_NAMES[window.window] ?? window.window.replaceAll('_', ' ')}</span>
                    <b className="cc-num">{Math.round(window.used * 100)}%</b>
                    <progress value={window.used} max={1} />
                    <small>Resets {new Date(window.resets_at * 1000).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' })}</small>
                  </div>
                ))}
              </div>
            ) : (
              <p className="kp-cm-empty">The figures arrive with the first answer from a Claude model.</p>
            ),
          }
        : sub === 'agents'
          ? {
              title: 'Agents',
              content: (
                <FilteredList
                  items={[{ id: '', name: 'Main Agent' }, ...[...(options?.agents ?? [])].sort((a, b) => a.name.localeCompare(b.name))]}
                  name={(item) => item.name}
                  render={(item) => (
                    <MenuItem
                      key={item.id || 'main'}
                      icon={<FileText size={14} />}
                      label={item.name}
                      checked={item.id === (agent?.id ?? '')}
                      onClick={() => {
                        onAgent(item.id);
                        onClose();
                      }}
                    />
                  )}
                />
              ),
            }
          : null;

  return (
    <ComposerMenu anchor={props.anchor} label="Model" onClose={onClose} flyout={flyout} onCloseFlyout={() => setSub(null)}>
      <div className="kp-cm-head">Model</div>
      {!options && <p className="kp-cm-empty">Reading the models…</p>}
      {options && chatClis.every((cli) => !cli.available) && endpointModels.length === 0 && (
        <p className="kp-cm-empty">No chat CLI is installed on this machine.</p>
      )}
      {chatClis
        .filter((cli) => cli.available)
        .map((cli) => (
          <MenuItem
            key={cli.id}
            icon={<Terminal size={14} />}
            label={cli.label}
            hint={currentCli?.id === cli.id ? decoded?.model || 'Default' : undefined}
            checked={currentCli?.id === cli.id}
            submenu
            open={sub === `cli:${cli.id}`}
            onClick={() => setSub(sub === `cli:${cli.id}` ? null : `cli:${cli.id}`)}
          />
        ))}
      {endpointModels.length > 0 && (
        <MenuItem icon={<Cpu size={14} />} label={endpointName} submenu open={sub === 'endpoint'} onClick={() => setSub(sub === 'endpoint' ? null : 'endpoint')} />
      )}
      {chatClis
        .filter((cli) => !cli.available)
        .map((cli) => (
          <MenuItem
            key={cli.id}
            icon={<Terminal size={14} />}
            label={cli.label}
            disabled
            detail="Not installed"
            title={`${cli.label} is not installed on this machine`}
            onClick={() => undefined}
          />
        ))}
      {clis
        .filter((cli) => !chatCliPrefix(cli.id) && cli.available)
        .map((cli) => (
          <MenuItem
            key={cli.id}
            icon={<Terminal size={14} />}
            label={cli.label}
            disabled
            detail="Direct mode only"
            title="This CLI cannot answer Orchestrator turns. Switch to Direct with the CLI to use it."
            onClick={() => undefined}
          />
        ))}
      {efforts.length > 0 && options && (
        <div className="kp-cm-effort" role="group" aria-label="Thinking effort">
          {efforts.map((level) => (
            <button key={level} type="button" aria-pressed={level === effort} onClick={() => onEffort(level)}>
              {effortLabel(level)}
            </button>
          ))}
        </div>
      )}
      <hr />
      <MenuItem icon={<Gauge size={14} />} label="View Usage" submenu open={sub === 'usage'} onClick={() => setSub(sub === 'usage' ? null : 'usage')} />
      <MenuItem icon={<Bot size={14} />} label={agent?.name ?? 'Main Agent'} submenu open={sub === 'agents'} onClick={() => setSub(sub === 'agents' ? null : 'agents')} />
      {onOpenModelSettings && (
        <>
          <hr />
          <MenuItem
            icon={<KeyRound size={14} />}
            label="Model settings"
            onClick={() => {
              onClose();
              onOpenModelSettings();
            }}
          />
        </>
      )}
    </ComposerMenu>
  );
}

