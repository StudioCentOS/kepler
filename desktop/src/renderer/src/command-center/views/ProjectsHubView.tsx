import type { TaskFilter } from '../taskTree';
import type { ReactElement } from 'react';
import type {
  Agent,
  AgentRun,
  EngineeringVertical,
  KnowledgeDocument,
  Project,
  Repository,
  Task,
  UserPublic,
} from '../../../../shared/commandCenter';
import { ProjectsReposView } from './ProjectsReposView';
import { TasksView } from './TasksView';

export type ProjectsHubTab = 'projects' | 'repositories' | 'tasks';

interface ProjectsHubViewProps {
  activeTab: ProjectsHubTab;
  onTabChange: (tab: ProjectsHubTab) => void;
  projects: Project[];
  runs?: AgentRun[];
  repositories: Repository[];
  tasks: Task[];
  taskFilter?: TaskFilter;
  documents: KnowledgeDocument[];
  members: UserPublic[];
  agents: Agent[];
  verticals: EngineeringVertical[];
  currentUser: UserPublic;
  focusedProjectId?: string;
  onProjectAction: (projectId: string, action: 'mission_control' | 'workflows' | 'brain') => void;
  onRefresh: () => Promise<void>;
  onToast: (msg: string) => void;
}

export function ProjectsHubView({
  activeTab,
  onTabChange,
  projects,
  runs = [],
  repositories,
  tasks,
  documents,
  members,
  agents,
  verticals,
  currentUser,
  focusedProjectId,
  taskFilter,
  onProjectAction,
  onRefresh,
  onToast,
}: ProjectsHubViewProps): ReactElement {
  const openTasksCount = tasks.filter((t) => t.status !== 'done').length;

  return (
    <div className="kp-ag-cust-page">
      <header className="kp-ag-cust-header">
        <h1 className="kp-ag-cust-title">Projects</h1>

        <div className="kp-ag-segmented" role="tablist" aria-label="Projects sections">
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'projects'}
            className={`kp-ag-seg-btn ${activeTab === 'projects' ? 'active' : ''}`}
            onClick={() => onTabChange('projects')}
          >
            Workspaces ({projects.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'repositories'}
            className={`kp-ag-seg-btn ${activeTab === 'repositories' ? 'active' : ''}`}
            onClick={() => onTabChange('repositories')}
          >
            Repositories ({repositories.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={activeTab === 'tasks'}
            className={`kp-ag-seg-btn ${activeTab === 'tasks' ? 'active' : ''}`}
            onClick={() => onTabChange('tasks')}
          >
            Tasks ({openTasksCount})
          </button>
        </div>
      </header>

      {activeTab === 'projects' && (
        <ProjectsReposView
          key={focusedProjectId ?? 'project-space'}
          mode="projects"
          hideHeader
          projects={projects}
          focusedProjectId={focusedProjectId}
          onProjectAction={onProjectAction}
          repositories={repositories}
          tasks={tasks}
          documents={documents}
          members={members}
          verticals={verticals}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'repositories' && (
        <ProjectsReposView
          mode="repositories"
          hideHeader
          projects={projects}
          focusedProjectId={focusedProjectId}
          onProjectAction={onProjectAction}
          repositories={repositories}
          tasks={tasks}
          documents={documents}
          members={members}
          verticals={verticals}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}

      {activeTab === 'tasks' && (
        <TasksView
          hideHeader
          treeFilter={taskFilter}
          tasks={tasks}
          projects={projects}
          repositories={repositories}
          members={members}
          agents={agents}
          currentUser={currentUser}
          onRefresh={onRefresh}
          onToast={onToast}
        />
      )}
    </div>
  );
}
