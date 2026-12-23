export const COMMAND_CENTER_API_PREFIX = '/api/v1';

/**
 * The one endpoint that answers as a stream. A plain `requestCommandCenter` call would buffer the whole
 * answer, so the main process forwards its chunks on this channel while the invoke is still running.
 */
export const COMMAND_CENTER_STREAM_CHANNEL = 'command-center:stream';
/** Main → renderer, one chunk of the stream; `id` is the caller's, since two windows may stream at once. */
export const COMMAND_CENTER_STREAM_EVENT = 'command-center:stream:event';
/** Renderer → main: stop the stream with this id (the window closed, the user pressed stop, a new session). */
export const COMMAND_CENTER_STREAM_CANCEL = 'command-center:stream:cancel';
