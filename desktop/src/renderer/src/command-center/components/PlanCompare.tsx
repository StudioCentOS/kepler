import { useState, type ReactElement } from 'react';
import { Columns2 } from 'lucide-react';
import { api } from '../apiClient';
import type { LaunchedTask } from './AntigravityThreadView';
import { freeOrderModels, orderModel, pickPair, shortModel, withModel } from './compare';

/**
 * The same plan, run by two free models at once, each on its own branch. The person looks at both
 * and keeps one. Nothing is merged here: the cards that follow carry Merge and Discard.
 */
export function PlanCompare({
  projectId,
  goal,
  orders,
  onLaunched,
  onToast,
}: {
  projectId?: string;
  goal: string;
  orders: string[];
  onLaunched: (tasks: LaunchedTask[]) => void;
  onToast: (message: string) => void;
}): ReactElement {
  const [busy, setBusy] = useState(false);

  async function compare(): Promise<void> {
    if (!projectId) {
      onToast('Choose a project before launching workers.');
      return;
    }
    setBusy(true);
    try {
      const pair = pickPair(freeOrderModels(await api.chatOptions()), orderModel(orders[0] ?? ''));
      if (!pair) {
        onToast('Comparing needs two free models, and this server offers fewer.');
        return;
      }
      // One that fails to start must not hide the one that did: that run is already working.
      const settled = await Promise.allSettled(
        pair.map(async (model) => ({ model, res: await api.launchPlan({ projectId, goal, orders: orders.map((order) => withModel(order, model)) }) })),
      );
      const started = settled.flatMap((result) => (result.status === 'fulfilled' ? [result.value] : []));
      const failed = settled.flatMap((result, index) => (result.status === 'rejected' ? [`${shortModel(pair[index]!)}: ${result.reason instanceof Error ? result.reason.message : 'did not start'}`] : []));
      if (failed.length > 0) onToast(`Could not start ${failed.join('; ')}`);
      if (started.length > 0) {
        onLaunched(
          started.flatMap(({ model, res }) =>
            res.tasks.map((task) => ({ taskId: task.taskId, title: task.title, status: 'running', runId: res.runId, model: shortModel(model) })),
          ),
        );
      }
    } catch (error) {
      onToast(error instanceof Error ? error.message : 'Failed to launch the comparison');
    } finally {
      setBusy(false);
    }
  }

  return (
    <button
      type="button"
      className="kp-ag-mini-btn kp-ag-launch kp-touch-btn"
      disabled={busy}
      onClick={() => void compare()}
      title="Run this plan with two free models at once and keep the better result"
    >
      <Columns2 size={12} aria-hidden="true" />
      <span>{busy ? 'Starting both…' : 'Compare 2 models'}</span>
    </button>
  );
}
