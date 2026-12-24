/** A browser that receives the notifications of Kepler (`/api/v1/push/*`). */
export interface PushDevice {
  id: string;
  endpoint: string;
  userAgent: string | null;
  createdAt: string;
}

export interface PushPreferences {
  runFinished: boolean;
  runFailed: boolean;
  needsDecision: boolean;
  routineLimit: boolean;
}
