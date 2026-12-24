.pragma library

var EMPTY = { phase: "off", heard: "", answer: "", doing: "", question: "", detail: "", problem: "", muted: false }

// One line of `kepler-voice watch`. A broken line changes nothing.
function parse(line, before) {
  var state
  try { state = JSON.parse(line) } catch (e) { return before }
  if (state === null || typeof state !== "object" || typeof state.phase !== "string") return before
  var out = {}
  for (var key in EMPTY) out[key] = typeof state[key] === typeof EMPTY[key] ? state[key] : EMPTY[key]
  return out
}

// The card is on screen while something happens, and a little after.
function busy(state) { return state.phase !== "asleep" && state.phase !== "off" }

// The last words of a long answer: they are the ones being said.
function tail(text, most) {
  if (text.length <= most) return text
  var cut = text.slice(text.length - most)
  return "… " + cut.slice(cut.indexOf(" ") + 1)
}
