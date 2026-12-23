import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './apiClient';
import { spokenAnswer } from './spokenAnswer';

export interface ReadAloud {
  /** Whether the machine Kepler runs on has a voice. */
  available: boolean;
  speaking: boolean;
  say: (answer: string) => void;
  hush: () => void;
}

/** One voice for the whole page: a new answer, or `hush`, ends what is being said. */
export function useReadAloud(onError: (message: string) => void): ReadAloud {
  const [available, setAvailable] = useState(false);
  const [speaking, setSpeaking] = useState(false);
  const sound = useRef<{ audio: HTMLAudioElement; url: string } | null>(null);
  const turn = useRef(0);

  useEffect(() => {
    api.getSpeech().then((status) => setAvailable(status.available)).catch(() => setAvailable(false));
  }, []);

  const hush = useCallback(() => {
    turn.current += 1;
    if (sound.current) {
      sound.current.audio.pause();
      URL.revokeObjectURL(sound.current.url);
      sound.current = null;
    }
    setSpeaking(false);
  }, []);
  useEffect(() => hush, [hush]);

  const say = useCallback(
    (answer: string) => {
      hush();
      const text = spokenAnswer(answer);
      if (!text) return;
      const mine = turn.current;
      api
        .speak(text)
        .then(async ({ wav }) => {
          if (mine !== turn.current) return;
          const bytes = Uint8Array.from(atob(wav), (letter) => letter.charCodeAt(0));
          const url = URL.createObjectURL(new Blob([bytes], { type: 'audio/wav' }));
          const audio = new Audio(url);
          sound.current = { audio, url };
          const ended = (): void => {
            if (mine === turn.current) hush();
          };
          audio.onended = ended;
          audio.onerror = ended;
          setSpeaking(true);
          await audio.play();
        })
        .catch((cause: unknown) => {
          if (mine !== turn.current) return;
          hush();
          onError(cause instanceof Error ? cause.message : 'The voice did not answer.');
        });
    },
    [hush, onError],
  );

  return { available, speaking, say, hush };
}
