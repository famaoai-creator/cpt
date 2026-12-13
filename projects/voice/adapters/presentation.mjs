// One instance per local cpt-voice --events stream. Call sample on a render tick.
// A future cue must not prevent an immediate interruption from reaching the viewer.
export class Presentation {
  #origin
  #generation = -1
  #seq = -1
  #pending = []
  #phase = 'starting'
  #level
  #closed = false

  accept(cue, nowMs = performance.now()) {
    if (this.#closed || cue.schema !== 'cpt.voice-presentation/1' ||
        ![cue.seq, cue.generation, cue.pts_us, cue.mouth].every(n => Number.isSafeInteger(n) && n >= 0) ||
        cue.mouth > 1000 || cue.seq <= this.#seq || cue.generation < this.#generation ||
        !['starting', 'listening', 'thinking', 'responding', 'speaking', 'checking', 'interrupted', 'ended'].includes(cue.state)) return false
    this.#origin ??= nowMs - cue.pts_us / 1000
    this.#seq = cue.seq
    if (cue.generation > this.#generation) {
      this.#generation = cue.generation
      this.#pending.length = 0
      this.#level = undefined
      this.#phase = 'listening'
    }
    if (cue.state === 'ended') this.close()
    else if (cue.state === 'speaking') {
      this.#pending.push({at: this.#origin + cue.pts_us / 1000, mouth: cue.mouth / 1000})
      this.#pending.sort((a, b) => a.at - b.at)
      if (this.#pending.length > 32) this.#pending.shift()
    } else {
      this.#phase = cue.state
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
    while (this.#pending.length && this.#pending[0].at <= nowMs) this.#level = this.#pending.shift()
    const age = this.#level ? nowMs - this.#level.at : Infinity
    const speaking = age < 100 && this.#level.mouth > 0
    const phase = this.#phase === 'starting' && this.#level ? 'listening' : this.#phase
    return {state: speaking ? 'speaking' : phase, mouth: speaking ? this.#level.mouth : 0}
  }
}
