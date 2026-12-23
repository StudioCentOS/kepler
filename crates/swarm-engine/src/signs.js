// Loaded by the OpenCode of a worker. OpenCode prints a part only when it is complete, so a model that writes
// for minutes looks like one that says nothing. This marks a file while the model is writing, once a second.
import { writeFileSync } from "node:fs"

const file = process.env.KEPLER_SIGNS_FILE

export default {
  id: "kepler-signs",
  setup(ctx) {
    if (!file) return
    const stop = new AbortController()
    let last = 0
    void (async () => {
      for await (const event of ctx.event.subscribe({ signal: stop.signal })) {
        if (!event.type.startsWith("session.") || !event.type.endsWith(".delta")) continue
        const now = Date.now()
        if (now - last < 1000) continue
        last = now
        writeFileSync(file, String(now))
      }
    })().catch(() => {})
    return () => stop.abort()
  },
}
