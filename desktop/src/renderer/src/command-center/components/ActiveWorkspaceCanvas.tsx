import { lazy, Suspense, type ReactElement, type ReactNode } from 'react';
import type { Project } from '../../../../shared/commandCenter';
// Only the first conversation of an empty Brain needs it, so it stays out of the main bundle.
const FirstRunCard = lazy(() => import('./FirstRunCard').then((module) => ({ default: module.FirstRunCard })));
import { KeplerMark } from '../KeplerBrand';
import type { AgentRow } from '../agentStatus';
import { HomeStarters, WorkingNow, liveRows } from './HomeStarters';

export interface ActiveWorkspaceCanvasProps {
  currentProject: Project | null;
  userName?: string;
  composerElement: ReactNode;
  mcpOptionsElement?: ReactNode;
  /** Recent-project chips between the greeting and the composer. */
  projectsRow?: ReactNode;
  /** Everything that is running or waiting; the first few show above the box. */
  agentRows?: readonly AgentRow[];
  onShowWorking?: () => void;
  /** Puts a starter sentence in the composer. */
  onPickStarter?: (prompt: string) => void;
}

/** A new conversation: one question in the middle, the composer at the bottom. */
export function ActiveWorkspaceCanvas({ currentProject, userName, composerElement, mcpOptionsElement, projectsRow, agentRows = [], onShowWorking, onPickStarter }: ActiveWorkspaceCanvasProps): ReactElement {
  const name = userName?.trim().split(/\s+/)[0];
  const live = liveRows(agentRows);
  const workingCount = agentRows.filter((row) => row.state === 'working').length;
  const waitingCount = agentRows.filter((row) => row.state === 'needs_you').length;
  return (
    <div className="kp-chat-empty">
      <div className="kp-chat-hero">
        <KeplerMark size={42} className="kp-chat-hero-mark" />
        <h1>{name ? `Hey ${name}, ` : ''}what should we build today?</h1>
        {projectsRow}
      </div>
      <section className="kp-chat-dock" aria-label="Agent chat composer">
        {onShowWorking && <WorkingNow rows={live} working={workingCount} waiting={waitingCount} onOpen={onShowWorking} />}
        {composerElement}
        {mcpOptionsElement}
        {currentProject && onPickStarter && <HomeStarters onPick={onPickStarter} />}
        {currentProject && (
          <Suspense fallback={null}>
            <FirstRunCard projectId={currentProject.id} projectName={currentProject.name} />
          </Suspense>
        )}
      </section>
    </div>
  );
}
