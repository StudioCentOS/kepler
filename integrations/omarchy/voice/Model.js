.pragma library

var EMPTY = { phase: "off", heard: "", answer: "", doing: "", question: "", detail: "", problem: "", muted: false, speaking: false }

// One line of `kepler-voice watch`: the state, the level of the microphone, or what was said before.
// Gives back { state }, { level } or { past }; a broken line gives nothing.
function read(line) {
  var found
  try { found = JSON.parse(line) } catch (e) { return {} }
  if (found === null || typeof found !== "object") return {}
  if (typeof found.level === "number") return { level: Math.max(0, Math.min(1, found.level)) }
  if (Array.isArray(found.past)) return { past: found.past.filter(function (p) { return p && typeof p.heard === "string" && typeof p.answer === "string" }) }
  if (typeof found.phase !== "string") return {}
  var state = {}
  for (var key in EMPTY) state[key] = typeof found[key] === typeof EMPTY[key] ? found[key] : EMPTY[key]
  return { state: state }
}

function busy(state) { return state.speaking || state.phase !== "asleep" && state.phase !== "off" }

// What the strip at the bottom of the screen shows. After an answer it goes away, though a few more
// seconds of listening remain: the icon in the bar says so.
function strip(state) {
  if (state.phase === "asking") return { kind: "asking", text: state.question }
  if (state.phase === "working" || state.speaking) return { kind: state.speaking ? "speaking" : "working", text: state.heard }
  if (state.phase === "listening" && state.heard === "") return { kind: "listening", text: "" }
  return { kind: "", text: "" }
}

// The levels of the moving line, the newest last.
function pushed(levels, level, most) { return levels.concat(level).slice(-most) }

// The conversation of the console, with the request still open at the end.
function talk(past, state) {
  var last = past[past.length - 1]
  var open = state.heard !== "" && !(last && last.heard === state.heard && last.answer === state.answer)
  return open ? past.concat({ heard: state.heard, answer: state.answer }) : past
}
