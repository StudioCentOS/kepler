// Loaded by the OpenCode of a worker. It writes in a file whether a request to a model is open. OpenCode prints
// a part only when it is complete, so while the model writes the output alone looks like a dead worker.
import { writeFileSync } from "node:fs"

const file = process.env.KEPLER_SIGNS_FILE
const OPENS = ["session.execution.started", "session.step.started", "session.step.ended"]
const CLOSES = [
  "session.step.streamed",
  "session.step.failed",
  "session.execution.succeeded",
  "session.execution.failed",
  "session.execution.interrupted",
]

export default {
  id: "kepler-signs",
  setup(ctx) {
    if (!file) return
    const stop = new AbortController()
    // A worker can have helpers, each in a session of its own.
    const open = new Set()
    let last = ""
    void (async () => {
      for await (const event of ctx.event.subscribe({ signal: stop.signal })) {
        if (OPENS.includes(event.type)) open.add(event.data.sessionID)
        else if (CLOSES.includes(event.type)) open.delete(event.data.sessionID)
        else continue
        const now = open.size > 0 ? "open" : "closed"
        // The next request of a model starts the time again, even when the one before never looked closed.
        if (now === last && event.type !== "session.step.ended") continue
        last = now
        writeFileSync(file, now)
      }
    })().catch(() => {})
    return () => stop.abort()
  },
}
