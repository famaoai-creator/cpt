import assert from 'node:assert/strict'
import {Presentation} from '../projects/voice/adapters/presentation.mjs'

const display = new Presentation()
let seq = 0
const emit = (state, generation, ms, mouth = 0) =>
  display.accept({schema:'cpt.voice-presentation/1', seq:seq++, state, generation, pts_us:ms*1000, mouth}, 0)
emit('listening', 0, 0)
emit('thinking', 0, 80)
emit('speaking', 0, 150, 700)
assert.equal(display.sample(149).state, 'thinking')
assert.deepEqual(display.sample(150), {state:'speaking', mouth:0.7})
emit('speaking', 0, 220, 800)
emit('interrupted', 1, 180)
assert.equal(emit('speaking', 0, 240, 950), false)
assert.deepEqual(display.sample(250), {state:'interrupted', mouth:0})
emit('listening', 1, 270)
emit('speaking', 1, 300, 500)
assert.equal(display.sample(300).mouth, 0.5)
assert.deepEqual(display.sample(400), {state:'listening', mouth:0})
display.close()
assert.equal(emit('speaking', 2, 500, 900), false)
assert.equal(display.sample(500).state, 'ended')
