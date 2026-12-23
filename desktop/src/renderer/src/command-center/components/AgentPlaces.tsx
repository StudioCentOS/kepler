// The agents at work on this machine and the line of those that wait, over all the projects.
import { type ReactElement } from 'react';
import { Users } from 'lucide-react';
import type { AgentPlace, AgentPlacesView } from '../apiClient';

const KIND: Record<AgentPlace['kind'], string> = { chat: 'Chat', worker: 'Worker', review: 'Review', session: 'Agent', terminal: 'Terminal' };

/** The places taken and the line, in a few words. */
export function placesLabel({ busy, limit, waiting }: AgentPlacesView): string {
  return `${busy}/${limit}${waiting.length > 0 ? ` · ${waiting.length} in line` : ''}`;
}

export function AgentPlaces({ places, projectNames }: { places: AgentPlacesView | null; projectNames: Record<string, string> }): ReactElement | null {
  if (!places) return null;
  const row = (item: AgentPlace, place?: number): ReactElement => (
    <li key={`${item.kind}-${item.reference ?? item.label}-${item.since}`}>
      <strong>{place ? `${place}. ` : ''}{projectNames[item.projectId ?? ''] ?? 'No project'}</strong>
      <span title={item.label}>{KIND[item.kind]}: {item.label}</span>
    </li>
  );
  const others = places.busy - places.working.length;
  return (
    <details className="kp-places">
      <summary className="kp-ag-nav-row" title="How many agents work together on this machine, and who waits">
        <span className="kp-ag-nav-row-left">
          <Users size={15} aria-hidden="true" />
          <span className="kp-ag-nav-row-label">
            Agents {placesLabel(places)}
          </span>
        </span>
      </summary>
      <div className="kp-places-list">
        {places.busy === 0 && <p>No agent is at work.</p>}
        {places.working.length > 0 && <ul aria-label="Agents at work">{places.working.map((item) => row(item))}</ul>}
        {others > 0 && <p>{others} of another organization</p>}
        {places.waiting.length > 0 && (
          <>
            <p>In line: each starts when one above ends</p>
            <ul aria-label="Agents in line">{places.waiting.map((item, index) => row(item, index + 1))}</ul>
          </>
        )}
      </div>
    </details>
  );
}
