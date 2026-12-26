// The orders of a plan as plain fields: what must be true, the steps, the files and the check.
import { useState, type ReactElement } from 'react';
import { Trash2 } from 'lucide-react';
import { orderFields, rewriteOrder, type OrderFields } from '../../planOrders';

interface Props {
  orders: string[];
  onSave: (orders: string[]) => Promise<void>;
  onCancel: () => void;
}

export function PlanEditor({ orders, onSave, onCancel }: Props): ReactElement {
  const [drafts, setDrafts] = useState(() => orders.map((text, key) => ({ key, text, fields: orderFields(text), files: orderFields(text).files.join('\n') })));
  const [busy, setBusy] = useState(false);
  const change = (key: number, patch: Partial<OrderFields> & { files?: never } | { list: string }): void =>
    setDrafts((all) => all.map((draft) => {
      if (draft.key !== key) return draft;
      return 'list' in patch ? { ...draft, files: patch.list } : { ...draft, fields: { ...draft.fields, ...patch } };
    }));
  const save = async (): Promise<void> => {
    setBusy(true);
    await onSave(drafts.map((draft) => rewriteOrder(draft.text, { ...draft.fields, files: draft.files.split('\n') })));
    setBusy(false);
  };
  const missing = drafts.some((draft) => !draft.fields.goal.trim());

  return (
    <form className="kp-plan-edit" onSubmit={(event) => { event.preventDefault(); void save(); }}>
      {drafts.map((draft, index) => (
        <fieldset key={draft.key}>
          <legend>{drafts.length > 1 ? `Order ${index + 1}` : 'The order'}</legend>
          {drafts.length > 1 && (
            <button type="button" className="kp-plan-icon" aria-label={`Remove order ${index + 1}`} title="Remove this order" onClick={() => setDrafts((all) => all.filter((item) => item.key !== draft.key))}>
              <Trash2 size={14} aria-hidden="true" />
            </button>
          )}
          <label>
            What must be true at the end
            <textarea className="cc-input" rows={2} value={draft.fields.goal} onChange={(event) => change(draft.key, { goal: event.target.value })} />
          </label>
          <label>
            Steps
            <textarea className="cc-input" rows={Math.min(14, Math.max(4, draft.fields.steps.split('\n').length + 1))} value={draft.fields.steps} onChange={(event) => change(draft.key, { steps: event.target.value })} />
          </label>
          <div>
            <label>
              Files it may change, one per line
              <textarea className="cc-input is-code" rows={3} spellCheck={false} value={draft.files} onChange={(event) => change(draft.key, { list: event.target.value })} />
            </label>
            <label>
              The command that proves it
              <textarea className="cc-input is-code" rows={3} spellCheck={false} value={draft.fields.verify} onChange={(event) => change(draft.key, { verify: event.target.value })} />
            </label>
          </div>
        </fieldset>
      ))}
      <footer>
        <button type="button" className="cc-btn cc-btn-sm" onClick={onCancel}>Cancel</button>
        <button type="submit" className="cc-btn cc-btn-primary cc-btn-sm" disabled={busy || missing}>{busy ? 'Saving…' : 'Save the plan'}</button>
      </footer>
    </form>
  );
}
