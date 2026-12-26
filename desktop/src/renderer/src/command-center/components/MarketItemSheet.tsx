// A server or a skill of the Market read whole: what it does, who made it and where it is explained.
import type { ReactElement } from 'react';
import { Check, ExternalLink } from 'lucide-react';
import { SideSheet } from './UiStates';

interface Props {
  item: { name: string; publisher: string; kind: string; description: string; docsUrl?: string } | null;
  installed: boolean;
  onClose: () => void;
}

export function MarketItemSheet({ item, installed, onClose }: Props): ReactElement | null {
  if (!item) return null;
  return (
    <SideSheet open title={item.name} subtitle={`${item.publisher} · ${item.kind === 'skill' ? 'Skill' : 'MCP server'}`} onClose={onClose} width="md">
      <div className="kp-plugin-detail">
        <p>{item.description || 'No description declared.'}</p>
        <p className="cc-panel-sub">{installed ? <><Check size={13} aria-hidden="true" /> Installed in this workspace.</> : 'An owner installs it in this workspace.'}</p>
        {item.docsUrl && (
          <a className="kp-plugin-docs" href={item.docsUrl} target="_blank" rel="noreferrer">
            <ExternalLink size={13} aria-hidden="true" />
            Publisher documentation
          </a>
        )}
      </div>
    </SideSheet>
  );
}
