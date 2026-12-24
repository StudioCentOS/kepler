import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import test from "node:test"

const file = path => new URL(path, import.meta.url)
const Model = new Function(readFileSync(file("../Model.js"), "utf8").replace(".pragma library", "") + "; return { parse, busy, tail, EMPTY }")()

test("a broken line changes nothing and a wrong type becomes empty", () => {
  const before = { phase: "working" }
  for (const line of ["", "{", "null", "[]", '{"phase":1}']) assert.equal(Model.parse(line, before), before)
  assert.deepEqual(Model.parse('{"phase":"asking","detail":7,"muted":true,"other":1}', before), { ...Model.EMPTY, phase: "asking", muted: true })
})

test("the card is up only while something happens", () => {
  assert.deepEqual(["off", "asleep", "listening", "working", "asking"].filter(phase => Model.busy({ phase })), ["listening", "working", "asking"])
})

test("a long answer shows its last words, whole", () => {
  assert.equal(Model.tail("one two three", 20), "one two three")
  assert.equal(Model.tail("one two three", 8), "… three")
})

test("both languages have the same words", () => {
  const [it, en] = ["it", "en"].map(l => JSON.parse(readFileSync(file(`../i18n/${l}.json`))))
  assert.deepEqual(Object.keys(it), Object.keys(en))
})
