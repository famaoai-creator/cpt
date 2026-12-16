// Companion presentation client for `cpt.companion-event/1`.
// Mirrors `projects/voice/adapters/presentation.mjs` timing & generation discipline,
// adding compartment isolation, mandatory AI disclosure (`ai_proxy === true`),
// hold precedence, and direct binding to `kyberion-ui/avatar.js` controllers.

const PHASES = new Set([
  'idle',
  'listening',
  'thinking',
  'responding',
  'speaking',
  'checking',
  'needs_person',
  'alert',
  'held',
  'interrupted',
  'ended',
]);

const EXPRESSIONS = new Set(['neutral', 'joy', 'thinking', 'listening', 'alert']);
const SOURCES = new Set(['snapshot', 'tts-wav', 'voice-live']);
const CLOCKS = new Set(['snapshot', 'wav', 'worker', 'cpal']);
const MAX_PENDING_LIVE = 64;
const MAX_PENDING_BATCH = 15000;

export function mapPhaseToAvatarState(phase) {
  switch (phase) {
    case 'listening':
    case 'interrupted':
      return 'listening';
    case 'thinking':
    case 'responding':
    case 'checking':
      return 'thinking';
    case 'speaking':
      return 'speaking';
    case 'held':
      return 'muted';
    case 'alert':
      return 'error';
    default:
      return 'idle';
  }
}

export function mapExpressionToAvatarExpression(expression) {
  if (expression === 'joy' || expression === 'thinking' || expression === 'listening') {
    return expression;
  }
  return 'neutral';
}

export class CompanionDriver {
  #origin;
  #generation = -1;
  #seq = -1;
  #compartment = null;
  #pending = [];
  #phase = 'idle';
  #expression = 'neutral';
  #phaseAt = -Infinity;
  #level = undefined;
  #caption = null;
  #closed = false;

  accept(cue, nowMs = performance.now()) {
    if (
      this.#closed ||
      !Number.isFinite(nowMs) ||
      cue?.schema !== 'cpt.companion-event/1' ||
      cue.ai_proxy !== true ||
      typeof cue.compartment !== 'string' ||
      cue.compartment.length === 0 ||
      ![cue.seq, cue.generation, cue.pts_us, cue.mouth].every(
        (n) => Number.isSafeInteger(n) && n >= 0
      ) ||
      cue.mouth > 1000 ||
      cue.seq <= this.#seq ||
      cue.generation < this.#generation ||
      !SOURCES.has(cue.source) ||
      !CLOCKS.has(cue.clock) ||
      !PHASES.has(cue.phase) ||
      !EXPRESSIONS.has(cue.expression)
    ) {
      return false;
    }

    const compartmentSwitched =
      this.#compartment !== null && cue.compartment !== this.#compartment;
    if (compartmentSwitched && cue.generation <= this.#generation) {
      return false;
    }

    const genAdvanced = cue.generation > this.#generation;
    this.#compartment = cue.compartment;
    if (genAdvanced || this.#origin === undefined) {
      this.#origin = nowMs - cue.pts_us / 1000;
    }
    this.#seq = cue.seq;

    if (genAdvanced || cue.phase === 'interrupted' || cue.phase === 'held') {
      this.#generation = cue.generation;
      this.#pending.length = 0;
      this.#level = undefined;
      this.#phaseAt = -Infinity;
    }

    if (typeof cue.caption === 'string') {
      this.#caption = cue.caption;
    }

    if (cue.phase === 'ended') {
      this.#pending.length = 0;
      this.#level = undefined;
      this.#phase = 'ended';
      this.#expression = 'neutral';
      return true;
    }

    if (cue.phase === 'held') {
      this.#phase = 'held';
      this.#expression = 'alert';
      this.#level = undefined;
      return true;
    }

    if (cue.phase === 'interrupted') {
      this.#phase = 'interrupted';
      this.#expression = 'listening';
      this.#level = undefined;
      return true;
    }

    this.#pending.push({
      at: this.#origin + cue.pts_us / 1000,
      phase: cue.phase,
      expression: cue.expression,
      mouth: cue.phase === 'speaking' ? cue.mouth / 1000 : 0,
    });
    this.#pending.sort((a, b) => a.at - b.at);
    const limit = cue.source === 'tts-wav' ? MAX_PENDING_BATCH : MAX_PENDING_LIVE;
    if (this.#pending.length > limit) {
      const idx = this.#pending.findIndex((item) => item.phase === 'speaking');
      this.#pending.splice(Math.max(0, idx), 1);
    }
    return true;
  }

  close() {
    this.#pending.length = 0;
    this.#level = undefined;
    this.#phase = 'ended';
    this.#expression = 'neutral';
    this.#closed = true;
  }

  sample(nowMs = performance.now()) {
    while (this.#pending.length && this.#pending[0].at <= nowMs) {
      const cue = this.#pending.shift();
      if (cue.phase === 'speaking') {
        if (!this.#level || cue.at >= this.#level.at) this.#level = cue;
      } else if (cue.at >= this.#phaseAt) {
        this.#phase = cue.phase;
        this.#expression = cue.expression;
        this.#phaseAt = cue.at;
        this.#level = undefined;
      }
    }

    if (this.#phase === 'held') {
      return {
        compartment: this.#compartment,
        generation: this.#generation,
        phase: 'held',
        expression: 'alert',
        mouth: 0,
        caption: this.#caption,
      };
    }

    const age = this.#level ? nowMs - this.#level.at : Infinity;
    const speaking = age >= 0 && age < 120 && this.#level.mouth > 0;
    return {
      compartment: this.#compartment,
      generation: this.#generation,
      phase: speaking ? 'speaking' : this.#phase,
      expression: speaking ? this.#level.expression : this.#expression,
      mouth: speaking ? this.#level.mouth : 0,
      caption: this.#caption,
    };
  }

  applyToAvatar(controller, nowMs = performance.now()) {
    const snap = this.sample(nowMs);
    if (controller && typeof controller.setState === 'function') {
      controller.setState(mapPhaseToAvatarState(snap.phase));
    }
    if (controller && typeof controller.setExpression === 'function') {
      controller.setExpression(mapExpressionToAvatarExpression(snap.expression));
    }
    if (controller) {
      if (typeof controller.setLevel === 'function') {
        controller.setLevel(snap.mouth);
      } else if (controller.lipsync && typeof controller.lipsync.setLevel === 'function') {
        controller.lipsync.setLevel(snap.mouth);
      }
    }
    return snap;
  }
}
