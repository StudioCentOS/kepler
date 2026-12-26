import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const file = path => new URL(path, import.meta.url)
const Model = new Function(readFileSync(file("../Model.js"), "utf8").replace(".pragma library", "") + "; return { read, busy, strip, pushed, talk, EMPTY }")()
const state = changes => ({ ...Model.EMPTY, phase: "asleep", ...changes })

test("a broken line gives nothing and a wrong type becomes empty", () => {
  for (const line of ["", "{", "null", "[]", '{"phase":1}', '{"past":7}']) assert.deepEqual(Model.read(line), {})
  assert.deepEqual(Model.read('{"phase":"asking","detail":7,"muted":true,"other":1}').state, { ...Model.EMPTY, phase: "asking", muted: true })
  assert.deepEqual(Model.read('{"level":3}'), { level: 1 })
  assert.deepEqual(Model.read('{"past":[{"heard":"a","answer":"b"},{"heard":1},null]}'), { past: [{ heard: "a", answer: "b" }] })
})

test("the strip hears, understands, asks, and leaves when the answer was said", () => {
  const kinds = [{ phase: "off" }, {}, { phase: "listening" }, { phase: "working", heard: "x" }, { phase: "listening", heard: "x", speaking: true },
    { phase: "listening", heard: "x" }, { phase: "asking", question: "Delete?", speaking: true }].map(s => Model.strip(state(s)))
  assert.deepEqual(kinds.map(k => k.kind), ["", "", "listening", "working", "speaking", "", "asking"])
  assert.equal(kinds[3].text, "x")
  assert.equal(kinds[6].text, "Delete?")
})

test("the moving line keeps the newest levels", () => {
  assert.deepEqual(Model.pushed([1, 2, 3], 4, 3), [2, 3, 4])
})

test("the console adds the open request once", () => {
  const past = [{ heard: "a", answer: "b" }]
  assert.equal(Model.talk(past, state({ heard: "a", answer: "b" })).length, 1)
  assert.deepEqual(Model.talk(past, state({ heard: "c", answer: "" })).at(-1), { heard: "c", answer: "" })
  assert.equal(Model.talk([], state()).length, 0)
})

test("both languages have the same words", () => {
  const [it, en] = ["it", "en"].map(l => JSON.parse(readFileSync(file(`../i18n/${l}.json`))))
  assert.deepEqual(Object.keys(it), Object.keys(en))
})
