import type { ReactElement } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import type { ModelRoute } from '../../../../shared/commandCenter';
import { StatePill, Surface, SurfaceRow } from '../components/Surface';

export interface ModelRoutesPanelProps {
  routes: ModelRoute[];
  onAdd: () => void;
  onTest: () => void;
  onToggle: (route: ModelRoute) => void;
  onDelete: (id: string) => void;
}

/** The models that answer come first. A route that was never connected is not called ready. */
export function ModelRoutesPanel({ routes, onAdd, onTest, onToggle, onDelete }: ModelRoutesPanelProps): ReactElement {
  const connected = routes.filter((route) => route.configured);
  const waiting = routes.filter((route) => !route.configured);
  const row = (route: ModelRoute): ReactElement => (
    <SurfaceRow key={route.id} title={route.name} note={route.configured ? `${route.provider} / ${route.modelId}` : 'No model behind it yet'}>
      <StatePill state={route.configured && route.enabled ? 'ok' : 'off'}>{!route.configured ? 'Not connected' : route.enabled ? 'On' : 'Off'}</StatePill>
      {route.configured && (
        <button type="button" className="cc-btn cc-btn-sm" onClick={() => onToggle(route)}>{route.enabled ? 'Turn off' : 'Turn on'}</button>
      )}
      <button type="button" className="cc-btn cc-btn-sm cc-btn-ghost" onClick={() => onDelete(route.id)} aria-label={`Delete route ${route.name}`} title="Delete">
        <Trash2 size={14} aria-hidden="true" />
      </button>
    </SurfaceRow>
  );
  return (
    <Surface
      title="Connected models"
      note="Models you add with your own address. The chat uses the one chosen under the message box."
      side={
        <button type="button" className="cc-btn cc-btn-primary cc-btn-sm" onClick={onAdd}>
          <Plus size={14} aria-hidden="true" /> Add a model
        </button>
      }
    >
      {connected.length > 0 ? (
        <>
          <ul className="kp-sf-rows">{connected.map(row)}</ul>
          <div className="kp-sf-row">
            <button type="button" className="cc-btn cc-btn-sm" onClick={onTest}>See which one a hard task would get</button>
          </div>
        </>
      ) : (
        <p className="kp-sf-none">None yet.</p>
      )}
      {waiting.length > 0 && (
        <details className="kp-sf-more">
          <summary>Prepared, not connected ({waiting.length})</summary>
          <ul className="kp-sf-rows">{waiting.map(row)}</ul>
        </details>
      )}
    </Surface>
  );
}
