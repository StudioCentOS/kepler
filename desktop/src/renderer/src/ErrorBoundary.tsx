import { Component, type ErrorInfo, type ReactElement, type ReactNode } from 'react';
import { forgetTab } from './command-center/tabMemory';
import './errorBoundary.css';

/** One line a person can read and paste into a report: the message, never the stack or a path. */
export function describeError(error: unknown): string {
  const raw = error instanceof Error ? error.message : typeof error === 'string' ? error : '';
  const line = raw.split('\n')[0]?.trim() ?? '';
  return line.length > 200 ? `${line.slice(0, 197)}...` : line || 'Unknown error';
}

export function CrashScreen({ error, onRetry, onReload }: { error: unknown; onRetry: () => void; onReload: () => void }): ReactElement {
  return (
    <main className="crash" role="alert">
      <h1 className="crash__title">Something went wrong</h1>
      <p className="crash__text">Kepler hit an error and stopped drawing this screen. Your work on the server is safe.</p>
      <p className="crash__detail">{describeError(error)}</p>
      <div className="crash__actions">
        <button type="button" className="crash__button crash__button--primary" onClick={onRetry}>
          Try again
        </button>
        <button type="button" className="crash__button" onClick={onReload}>
          Reload Kepler
        </button>
      </div>
    </main>
  );
}

interface State {
  error: unknown;
  failed: boolean;
}

/** A render error in any view would blank the whole window. This keeps a way out on screen. */
export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  state: State = { error: null, failed: false };

  static getDerivedStateFromError(error: unknown): State {
    return { error, failed: true };
  }

  componentDidCatch(error: unknown, info: ErrorInfo): void {
    console.error('Kepler render error', error, info.componentStack);
  }

  render(): ReactNode {
    if (!this.state.failed) return this.props.children;
    return (
      <CrashScreen
        error={this.state.error}
        onRetry={() => this.setState({ error: null, failed: false })}
        onReload={() => {
          forgetTab(); // The view that failed must not be the first one drawn again.
          window.location.reload();
        }}
      />
    );
  }
}
