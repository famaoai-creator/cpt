// One instance per cpt-voice --events stream. Display times are relative to
// the first cue. Interruptions and disconnects invalidate scheduled cues now.
const phases = new Set(['starting', 'listening', 'thinking', 'responding',
  'speaking', 'checking', 'interrupted', 'ended'])

export class Presentation {
  #origin
  #generation = -1
  #seq = -1
  #pending = []
  #phase = 'starting'
  #phaseAt = -Infinity
  #level
  #closed = false

  accept(cue, nowMs = performance.now()) {
    if (this.#closed || !Number.isFinite(nowMs) || cue?.schema !== 'cpt.voice-presentation/1' ||
        ![cue.seq, cue.generation, cue.pts_us, cue.mouth].every(n => Number.isSafeInteger(n) && n >= 0) ||
        cue.mouth > 1000 || cue.seq <= this.#seq || cue.generation < this.#generation ||
        !['worker', 'cpal'].includes(cue.clock) || !phases.has(cue.state)) return false
    this.#origin ??= nowMs - cue.pts_us / 1000
    this.#seq = cue.seq
    if (cue.generation > this.#generation || cue.state === 'interrupted') {
      this.#generation = cue.generation
      this.#pending.length = 0
      this.#level = undefined
      this.#phaseAt = -Infinity
      this.#phase = 'listening'
    }
    if (cue.state === 'ended') this.close()
    else if (cue.state === 'interrupted') this.#phase = 'interrupted'
    else {
      this.#pending.push({at: this.#origin + cue.pts_us / 1000, state: cue.state, mouth: cue.mouth / 1000})
      this.#pending.sort((a, b) => a.at - b.at)
      if (this.#pending.length > 32) {
        // Preserve phase changes when the display cannot keep up with levels.
        const level = this.#pending.findIndex(item => item.state === 'speaking')
        this.#pending.splice(Math.max(0, level), 1)
      }
    }
    return true
  }

  close() {
    this.#pending.length = 0
    this.#level = undefined
    this.#phase = 'ended'
    this.#closed = true
  }

  sample(nowMs = performance.now()) {
    while (this.#pending.length && this.#pending[0].at <= nowMs) {
      const cue = this.#pending.shift()
      if (cue.state === 'speaking') {
        if (!this.#level || cue.at >= this.#level.at) this.#level = cue
      } else if (cue.at >= this.#phaseAt) {
        this.#phase = cue.state
        this.#phaseAt = cue.at
      }
    }
    const age = this.#level ? nowMs - this.#level.at : Infinity
    const speaking = age >= 0 && age < 100 && this.#level.mouth > 0
    const phase = this.#phase === 'starting' && this.#level ? 'listening' : this.#phase
    return {state: speaking ? 'speaking' : phase, mouth: speaking ? this.#level.mouth : 0}
  }
}
