import type { Project } from '../../../shared/commandCenter';

// The dark theme's colours. The light theme sets its own, darker ones, in --kp-project-1 to 8.
const COLORS = ['#cba6f7', '#89b4fa', '#a6e3a1', '#fab387', '#f5c2e7', '#94e2d5', '#f9e2af', '#74c7ec'];

/** Every project keeps one colour: its place in the order of creation. */
export function projectColor(projects: Project[], projectId: string | undefined): string {
  const order = [...projects].sort((a, b) => (a.createdAt ?? '').localeCompare(b.createdAt ?? '') || a.id.localeCompare(b.id));
  const index = order.findIndex((project) => project.id === projectId);
  return index < 0 ? 'var(--cc-text-3)' : `var(--kp-project-${(index % COLORS.length) + 1}, ${COLORS[index % COLORS.length]!})`;
}
