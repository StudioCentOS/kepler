import { useRef, useState, type ReactElement } from 'react';
import type { AgentSkill, TeamAssignableAgent } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { agentSlug } from '../loadout';
import { arrivals, readTeam, writeTeam, type Arrival, type TeamFileMember } from '../teamFile';
import { downloadTextArtifact, safeDownloadFilename } from '../uiPrimitives';

interface TeamFileProps {
  title: string;
  agents: TeamAssignableAgent[];
  skills: Array<Pick<AgentSkill, 'slug'>>;
  /** The team as it is ticked on screen. */
  members: TeamFileMember[];
  onArrived: (members: Array<Arrival & { here: string }>) => Promise<void>;
}

/** Saves the ticked team as a file, or brings one in: the instructions of new agents are shown before they are added. */
export function TeamFile({ title, agents, skills, members, onArrived }: TeamFileProps): ReactElement {
  const picker = useRef<HTMLInputElement | null>(null);
  const [list, setList] = useState<Arrival[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const missing = [...new Set((list ?? []).flatMap((member) => member.skills))].filter((slug) => !skills.some((skill) => skill.slug === slug));

  async function read(file: File | undefined): Promise<void> {
    if (!file) return;
    setError('');
    setList(null);
    try {
      if (file.size > 5_000_000) throw new Error('This file is too big for a team.');
      setList(arrivals(readTeam(await file.text()), agents));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'The file could not be read.');
    }
  }

  async function add(): Promise<void> {
    if (!list) return;
    setBusy(true);
    setError('');
    try {
      const settled: Array<Arrival & { here: string }> = [];
      for (const member of list) {
        const here = member.here ?? (await api.installAgent({ name: member.name, slug: agentSlug(member.name), instructions: member.instructions })).id;
        settled.push({ ...member, here });
        // What was added stays added when a later one fails, so a second try does not add it twice.
        setList(list.map((row, index) => settled[index] ?? row));
      }
      await onArrived(settled);
      setList(null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'The team was not brought in.');
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="kp-team-file" aria-label="Team file">
      <div>
        <button type="button" disabled={members.length === 0} onClick={() => downloadTextArtifact(safeDownloadFilename(`${title} team`, 'json'), writeTeam(members), 'application/json')}>
          Save as a file
        </button>
        <button type="button" onClick={() => picker.current?.click()}>Bring in from a file</button>
        <input
          ref={picker}
          type="file"
          hidden
          accept="application/json,.json"
          aria-label="Team file to read"
          onChange={(event) => { const file = event.target.files?.[0]; event.target.value = ''; void read(file); }}
        />
      </div>
      {list && (
        <>
          <p className="kp-team-hint">Read what the new ones are told to do. The team changes only when you save it.</p>
          {list.map((member, index) => (
            <details key={index}>
              <summary>{member.name} <small>{member.role} · {member.here ? 'you have it' : 'new'}</small></summary>
              <pre>{member.instructions || 'No instructions.'}</pre>
            </details>
          ))}
          {missing.length > 0 && <p className="kp-team-hint">Not installed here, so they stay out: {missing.join(', ')}.</p>}
          <div>
            <button type="button" disabled={busy} onClick={() => void add()}>{busy ? 'Adding…' : 'Use this team'}</button>
            <button type="button" disabled={busy} onClick={() => setList(null)}>Leave it</button>
          </div>
        </>
      )}
      {error && <p className="kp-team-error" role="alert">{error}</p>}
    </section>
  );
}
