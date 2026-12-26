// The groups of the Market: plugins, agents, skills and MCP servers, each opening in place.
import { useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { Check, ChevronDown, Loader2, MoreVertical, Plug, Plus } from 'lucide-react';
import type { AgentSkill } from '../../../../shared/commandCenter';
import type { InstalledMcpServer, InstalledPlugin } from '../../../../shared/storeCatalog';
import { api } from '../apiClient';
import { agentRemoval, agentSummary, serverRemoval } from '../installSummary';
import { isBuiltInSpecialist, useAgentStore, type AgentListing } from '../useAgentStore';
import { AgentFace } from './AgentFace';
import { useAsk, usersOf } from './InstallConfirm';
import { MarketSection } from './MarketSection';
import { SideSheet } from './UiStates';

interface Card {
  key: string;
  kind: 'integration' | 'installed_plugin' | 'marketplace_item';
  marketplaceItem?: { kind: string; source?: string };
  installedPlugin?: { ecosystem?: string };
  notConnected?: string;
}

interface Props<C extends Card> {
  scope: 'marketplace' | 'installed';
  query: string;
  cards: C[];
  renderCard: (card: C) => ReactElement;
  loading: boolean;
  skills: AgentSkill[];
  mcpServers: InstalledMcpServer[];
  installedPlugins: InstalledPlugin[];
  onRefreshStore: () => Promise<unknown>;
  onAddPlugin: () => void;
  onToast: (message: string) => void;
  canGovern: boolean;
  onManageRules: () => void;
  onManageMcp: () => void;
}

const PAGE = 24;
/** The cards of a closed group: one row on a wide page. */
const FIRST = 3;
const builtIn = (skill: AgentSkill): boolean => skill.sourceType.startsWith('builtin');

function Menu({ label, trigger, open, onOpen, className = 'kp-ag-cust-more', children }: { label: string; trigger: ReactNode; open: boolean; onOpen: (open: boolean) => void; className?: string; children: ReactNode }): ReactElement {
  return (
    <div className="kp-ag-cust-menu-wrap" onKeyDown={(e) => e.key === 'Escape' && onOpen(false)} onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && onOpen(false)}>
      <button type="button" className={className} aria-label={label} aria-haspopup="menu" aria-expanded={open} onClick={(e) => { e.currentTarget.focus(); onOpen(!open); }}>
        {trigger}
      </button>
      {open && (
        <div className="kp-ag-cust-popover" role="menu" onClick={() => onOpen(false)}>
          {children}
        </div>
      )}
    </div>
  );
}

function Item({ icon, name, description, onClick, action }: { icon: ReactNode; name: string; description: string; onClick: () => void; action: ReactNode }): ReactElement {
  return (
    <div role="listitem" className="kp-ag-cust-item">
      <div className="kp-ag-cust-icon">{icon}</div>
      <button type="button" className="kp-ag-cust-body kp-market-open" onClick={onClick}>
        <span className="kp-ag-cust-top">
          <span className="kp-ag-cust-name">{name}</span>
        </span>
        <span className="kp-ag-cust-desc">{description}</span>
      </button>
      {action}
    </div>
  );
}

export function MarketSections<C extends Card>({ scope, query, cards, renderCard, loading, skills, mcpServers, installedPlugins, onRefreshStore, onAddPlugin, onToast, canGovern, onManageRules, onManageMcp }: Props<C>): ReactElement {
  const agents = useAgentStore(onToast);
  const { ask, question } = useAsk();
  const [opened, setOpened] = useState<Record<string, boolean>>({});
  const [menu, setMenu] = useState('');
  const [shownAgents, setShownAgents] = useState(PAGE);
  const [skillFilter, setSkillFilter] = useState<'all' | 'builtin' | 'added'>('all');
  const [openSkill, setOpenSkill] = useState('');
  const [detail, setDetail] = useState<{ title: string; text: string } | null>(null);
  const [draft, setDraft] = useState<{ name: string; instructions: string } | null>(null);

  const installed = scope === 'installed';
  // A search looks inside every group.
  const open = (id: string): boolean => Boolean(query) || Boolean(opened[id]);
  const toggle = (id: string) => (): void => setOpened((all) => ({ ...all, [id]: !all[id] }));
  const words = query.split(/\s+/).filter(Boolean);
  const matches = (text: string): boolean => words.every((word) => text.toLowerCase().includes(word));

  const kindOf = (card: C): string => card.marketplaceItem?.kind ?? 'plugin';
  const ofKind = (kind: string): C[] => cards.filter((card) => kindOf(card) === kind);
  const agentRows = agents.rows.filter((row) => (!installed || row.agent) && matches(`${row.name} ${row.description}`));
  const skillRows = skills.filter((s) => (skillFilter === 'all' || (skillFilter === 'builtin') === builtIn(s)) && matches(`${s.name} ${s.description}`));
  const mcpRows = mcpServers.filter((m) => matches(`${m.name} ${m.description ?? ''}`));

  // Nothing yet is not zero.
  const counted = (found: number): number | undefined => (loading && !installed && found === 0 ? undefined : found);
  const grid = (id: string, label: string, children: ReactElement[]): ReactElement =>
    children.length === 0 ? (
      <p className="kp-market-none">{loading && !installed ? 'Reading the registries…' : query ? (installed ? 'Nothing installed matches.' : 'Nothing matches.') : 'None yet.'}</p>
    ) : (
      <div className={`kp-ag-cust-grid${open(id) || children.length <= FIRST ? '' : ' is-short'}`} role="list" aria-label={label}>
        {open(id) ? children : children.slice(0, FIRST + 1)}
      </div>
    );
  const more = (id: string, total: number): ReactNode =>
    !open(id) && total > FIRST && (
      <button type="button" className="kp-market-create-btn" onClick={toggle(id)}>Show all {total}</button>
    );

  const showAgent = (row: AgentListing): void => {
    agents
      .instructions(row)
      .then((text) => setDetail({ title: row.name, text }))
      .catch((err: unknown) => onToast(err instanceof Error ? err.message : 'Could not read the agent'));
  };

  const agentItem = (row: AgentListing): ReactElement => (
    <Item
      key={row.key}
      icon={<AgentFace id={row.agent?.slug ?? row.key} name={row.name} size={30} />}
      name={row.name}
      description={row.agent && !row.agent.enabled ? `Turned off. ${row.description}` : row.description}
      onClick={() => showAgent(row)}
      action={
        row.agent ? (
          <Menu label={`Actions for ${row.name}`} trigger={<MoreVertical size={15} aria-hidden="true" />} open={menu === row.key} onOpen={(o) => setMenu(o ? row.key : '')}>
            <button type="button" role="menuitem" onClick={() => showAgent(row)}>Instructions</button>
            {isBuiltInSpecialist(row.agent) ? (
              <button
                type="button"
                role="menuitem"
                title={row.agent.enabled ? 'Keeps it out of the teams you create' : 'Offers it again when you create a team'}
                onClick={() => void agents.setEnabled(row.agent!, !row.agent!.enabled)}
              >
                {row.agent.enabled ? 'Turn off' : 'Turn on'}
              </button>
            ) : (
              <button type="button" role="menuitem" title="It leaves every team it is on" onClick={() => ask(agentRemoval(row.name, Boolean(row.catalogId)), () => void agents.remove(row.agent!))}>Uninstall</button>
            )}
          </Menu>
        ) : (
          <button type="button" className="kp-ag-cust-more" aria-label={`Install ${row.name}`} title="Install" disabled={agents.busy !== ''} onClick={() => ask(agentSummary(row), () => void agents.install(row))}>
            {agents.busy === row.key ? <Loader2 size={16} className="kp-spin" aria-hidden="true" /> : <Plus size={16} aria-hidden="true" />}
          </button>
        )
      }
    />
  );

  const mcpAction = (work: () => Promise<unknown>): void => {
    work()
      .then(onRefreshStore)
      .catch((err: unknown) => onToast(err instanceof Error ? err.message : 'That did not work'));
  };

  const askUninstall = async (server: InstalledMcpServer): Promise<void> =>
    ask(serverRemoval(server, installedPlugins, await usersOf('assigned_mcp_server_ids', server.id)), () => mcpAction(() => api.deleteStoreMcpServer(server.id)));

  const create = (label: string, onClick: () => void): ReactNode =>
    canGovern && (
      <button type="button" className="kp-market-create-btn" onClick={onClick}>
        <Plus size={14} aria-hidden="true" /> {label}
      </button>
    );

  function saveDraft(event: FormEvent): void {
    event.preventDefault();
    if (!draft || draft.name.trim().length < 2 || !draft.instructions.trim()) return;
    void agents.create(draft.name, draft.instructions).then((ok) => ok && setDraft(null));
  }

  // A card with nothing behind it stays in view, away from the ones that work.
  const waiting = cards.filter((card) => card.notConnected);
  const works = (installed ? cards : ofKind('plugin')).filter((card) => !card.notConnected);
  const isOurs = (card: C): boolean => card.marketplaceItem?.source === 'kepler' || card.installedPlugin?.ecosystem === 'kepler';
  const ours = works.filter(isOurs);
  const plugins = works.filter((card) => !isOurs(card));
  const marketSkills = ofKind('skill');
  const marketMcp = ofKind('mcp');

  return (
    <div className="kp-market-sections">
      {ours.length > 0 && (
        <MarketSection title="Made by Kepler" count={ours.length} open={open('ours')} onToggle={toggle('ours')}>
          {grid('ours', 'Made by Kepler', ours.map(renderCard))}
          {more('ours', ours.length)}
        </MarketSection>
      )}

      <MarketSection title="Plugins" count={counted(plugins.length)} open={open('plugins')} onToggle={toggle('plugins')} action={installed && create('Create', onAddPlugin)}>
        {grid('plugins', 'Plugins', plugins.map(renderCard))}
        {more('plugins', plugins.length)}
      </MarketSection>

      <MarketSection title="Agents" count={agentRows.length} open={open('agents')} onToggle={toggle('agents')} action={create('Create', () => setDraft({ name: '', instructions: '' }))}>
        {grid('agents', 'Agents', agentRows.slice(0, shownAgents).map(agentItem))}
        {more('agents', agentRows.length)}
        {open('agents') && agentRows.length > shownAgents && (
          <button type="button" className="kp-market-create-btn" onClick={() => setShownAgents((n) => n + PAGE * 2)}>
            Show more ({agentRows.length - shownAgents})
          </button>
        )}
      </MarketSection>

      <MarketSection
        title={installed ? 'Skills & Rules' : 'Skills'}
        count={counted(installed ? skillRows.length : marketSkills.length)}
        open={open('skills')}
        onToggle={toggle('skills')}
        action={
          installed && (
            <div className="kp-market-actions">
            <button type="button" className="kp-market-create-btn" onClick={onManageRules}>Rules and hooks</button>
            <Menu label="Filter skills" className="kp-market-create-btn" trigger={<>{skillFilter === 'all' ? 'All' : skillFilter === 'builtin' ? 'Built in' : 'Added'} <ChevronDown size={14} aria-hidden="true" /></>} open={menu === 'skill-filter'} onOpen={(o) => setMenu(o ? 'skill-filter' : '')}>
              {([['all', 'All'], ['builtin', 'Built in'], ['added', 'Added']] as const).map(([id, label]) => (
                <button key={id} type="button" role="menuitemradio" aria-checked={skillFilter === id} onClick={() => setSkillFilter(id)}>
                  <span>{label}</span>
                  {skillFilter === id && <Check size={13} aria-hidden="true" />}
                </button>
              ))}
            </Menu>
            </div>
          )
        }
      >
        {installed ? (
          <ul className="kp-market-rows">
            {(open('skills') ? skillRows : skillRows.slice(0, FIRST)).map((skill) => (
              <li key={skill.id}>
                <button type="button" aria-expanded={openSkill === skill.id} onClick={() => setOpenSkill((id) => (id === skill.id ? '' : skill.id))}>
                  <strong>/{skill.slug}</strong>
                  <em>{builtIn(skill) ? 'Built In' : 'Added'}</em>
                  <span>{skill.description}</span>
                </button>
                {openSkill === skill.id && <pre>{skill.markdownBody}</pre>}
              </li>
            ))}
            {skillRows.length === 0 && <li className="kp-market-none">{query ? 'Nothing matches.' : 'None yet.'}</li>}
          </ul>
        ) : (
          grid('skills', 'Skills', marketSkills.map(renderCard))
        )}
        {more('skills', installed ? skillRows.length : marketSkills.length)}
      </MarketSection>

      <MarketSection title="MCP Servers" count={counted(installed ? mcpRows.length : marketMcp.length)} open={open('mcp')} onToggle={toggle('mcp')} action={installed && create('Add or configure', onManageMcp)}>
        {installed
          ? grid(
              'mcp',
              'MCP Servers',
              mcpRows.map((server) => (
                <Item
                  key={server.id}
                  icon={<Plug size={18} aria-hidden="true" />}
                  name={server.name}
                  description={`${server.enabled ? '' : 'Off. '}${server.description ?? ''}`}
                  onClick={() => setDetail({ title: server.name, text: [server.description, server.command, server.endpointUrl].filter(Boolean).join('\n') })}
                  action={
                    canGovern && (
                      <Menu label={`Actions for ${server.name}`} trigger={<MoreVertical size={15} aria-hidden="true" />} open={menu === server.id} onOpen={(o) => setMenu(o ? server.id : '')}>
                        <button type="button" role="menuitem" onClick={() => mcpAction(() => api.updateStoreMcpServer(server.id, { enabled: !server.enabled }))}>{server.enabled ? 'Disable' : 'Enable'}</button>
                        <button type="button" role="menuitem" onClick={() => void askUninstall(server)}>Uninstall</button>
                      </Menu>
                    )
                  }
                />
              )),
            )
          : grid('mcp', 'MCP Servers', marketMcp.map(renderCard))}
        {more('mcp', installed ? mcpRows.length : marketMcp.length)}
      </MarketSection>

      {waiting.length > 0 && (
        <MarketSection title="Not connected yet" count={waiting.length} open={open('waiting')} onToggle={toggle('waiting')}>
          {grid('waiting', 'Not connected yet', waiting.map(renderCard))}
          {more('waiting', waiting.length)}
        </MarketSection>
      )}

      {question}
      <SideSheet open={Boolean(detail)} title={detail?.title ?? ''} onClose={() => setDetail(null)}>
        <pre className="kp-market-text">{detail?.text}</pre>
      </SideSheet>
      <SideSheet open={Boolean(draft)} title="New agent" subtitle="It can join any project team." onClose={() => setDraft(null)}>
        {draft && (
          <form className="kp-market-form" onSubmit={saveDraft}>
            <label>
              Name
              <input className="cc-input" autoFocus maxLength={80} value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
            </label>
            <label>
              Instructions
              <textarea className="cc-textarea" rows={8} maxLength={30000} placeholder="What it does and how it works." value={draft.instructions} onChange={(e) => setDraft({ ...draft, instructions: e.target.value })} />
            </label>
            <button type="submit" className="kp-gold-cta" disabled={agents.busy === 'new' || draft.name.trim().length < 2 || !draft.instructions.trim()}>Create agent</button>
          </form>
        )}
      </SideSheet>
    </div>
  );
}
