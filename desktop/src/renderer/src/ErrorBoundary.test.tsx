import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { CrashScreen, describeError, ErrorBoundary } from './ErrorBoundary';

describe('the crash screen', () => {
  it('shows one readable line, never a stack', () => {
    const error = new Error('Cannot read properties of undefined\n    at Board (/app/Board.tsx:10:5)');
    expect(describeError(error)).toBe('Cannot read properties of undefined');
    expect(describeError('plain text')).toBe('plain text');
    expect(describeError(undefined)).toBe('Unknown error');
    expect(describeError(new Error('x'.repeat(500))).length).toBe(200);
  });

  it('offers both ways out and announces itself as an alert', () => {
    const html = renderToStaticMarkup(<CrashScreen error={new Error('boom')} onRetry={() => {}} onReload={() => {}} />);
    expect(html).toContain('role="alert"');
    expect(html).toContain('boom');
    expect(html).toContain('Try again');
    expect(html).toContain('Reload Kepler');
    expect(html).not.toContain('Board.tsx');
  });

  it('passes children through while nothing has failed', () => {
    const html = renderToStaticMarkup(
      <ErrorBoundary>
        <p>fine</p>
      </ErrorBoundary>,
    );
    expect(html).toBe('<p>fine</p>');
  });

  it('turns a render error into the crash screen', () => {
    expect(ErrorBoundary.getDerivedStateFromError(new Error('boom'))).toMatchObject({ failed: true });
  });
});
