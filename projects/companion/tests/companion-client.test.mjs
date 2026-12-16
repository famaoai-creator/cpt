import assert from 'node:assert/strict';
import test from 'node:test';
import {
  CompanionDriver,
  mapExpressionToAvatarExpression,
  mapPhaseToAvatarState,
} from '../adapters/companion-client.mjs';
import { parseGlbVrmMeta, registerBuiltinRenderers } from '../adapters/renderers.mjs';

function cue(overrides = {}) {
  return {
    schema: 'cpt.companion-event/1',
    seq: 0,
    generation: 0,
    pts_us: 0,
    compartment: 'acme',
    source: 'voice-live',
    phase: 'speaking',
    expression: 'joy',
    mouth: 500,
    clock: 'cpal',
    ai_proxy: true,
    ...overrides,
  };
}

test('drops cues without ai_proxy=true and enforces generation/compartment isolation', () => {
  const drv = new CompanionDriver();
  assert.equal(drv.accept(cue({ ai_proxy: false }), 1000), false);
  assert.equal(drv.accept(cue({ seq: 0, generation: 0, pts_us: 0, mouth: 600 }), 1000), true);

  let snap = drv.sample(1010);
  assert.equal(snap.phase, 'speaking');
  assert.equal(snap.mouth, 0.6);

  // Switching compartment without advancing generation is rejected
  assert.equal(
    drv.accept(cue({ seq: 1, generation: 0, compartment: 'beta', pts_us: 20_000 }), 1020),
    false
  );

  // Switching compartment with advanced generation resets mouth and switches cleanly
  assert.equal(
    drv.accept(
      cue({
        seq: 1,
        generation: 1,
        compartment: 'beta',
        pts_us: 0,
        phase: 'idle',
        expression: 'neutral',
        mouth: 0,
        source: 'snapshot',
        clock: 'snapshot',
      }),
      1020
    ),
    true
  );
  snap = drv.sample(1025);
  assert.equal(snap.compartment, 'beta');
  assert.equal(snap.mouth, 0);
  assert.equal(snap.phase, 'idle');

  // Stale generation from acme is dropped
  assert.equal(drv.accept(cue({ seq: 2, generation: 0, compartment: 'acme', mouth: 900 }), 1030), false);
});

test('hold forces mouth=0 and muted avatar state', () => {
  const drv = new CompanionDriver();
  assert.equal(drv.accept(cue({ seq: 0, generation: 0, mouth: 750 }), 2000), true);
  assert.equal(
    drv.accept(
      cue({
        seq: 1,
        generation: 1,
        phase: 'held',
        expression: 'alert',
        mouth: 0,
        source: 'snapshot',
        clock: 'snapshot',
      }),
      2010
    ),
    true
  );
  const calls = { state: null, expr: null, level: null };
  const controller = {
    setState: (s) => {
      calls.state = s;
    },
    setExpression: (e) => {
      calls.expr = e;
    },
    setLevel: (v) => {
      calls.level = v;
    },
  };
  const snap = drv.applyToAvatar(controller, 2020);
  assert.equal(snap.phase, 'held');
  assert.equal(snap.mouth, 0);
  assert.equal(calls.state, 'muted');
  assert.equal(calls.expr, 'neutral');
  assert.equal(calls.level, 0);
});

test('maps phases and expressions cleanly to kyberion-ui avatar vocabulary', () => {
  assert.equal(mapPhaseToAvatarState('needs_person'), 'idle');
  assert.equal(mapPhaseToAvatarState('thinking'), 'thinking');
  assert.equal(mapPhaseToAvatarState('speaking'), 'speaking');
  assert.equal(mapPhaseToAvatarState('held'), 'muted');
  assert.equal(mapPhaseToAvatarState('alert'), 'error');
  assert.equal(mapExpressionToAvatarExpression('alert'), 'neutral');
  assert.equal(mapExpressionToAvatarExpression('joy'), 'joy');
});

test('sequential utterances with advancing generation reset origin and animate mouth each time', () => {
  const drv = new CompanionDriver();
  assert.equal(
    drv.accept(
      cue({
        seq: 0,
        generation: 0,
        pts_us: 0,
        source: 'snapshot',
        clock: 'snapshot',
        phase: 'idle',
        expression: 'neutral',
        mouth: 0,
      }),
      100
    ),
    true
  );

  // Utterance 1 at t=1000ms (generation 1, pts_us 0..80ms)
  assert.equal(drv.accept(cue({ seq: 1, generation: 1, pts_us: 0, source: 'tts-wav', clock: 'wav', mouth: 600 }), 1000), true);
  assert.equal(drv.accept(cue({ seq: 2, generation: 1, pts_us: 40_000, source: 'tts-wav', clock: 'wav', mouth: 800 }), 1000), true);
  assert.equal(drv.accept(cue({ seq: 3, generation: 1, pts_us: 80_000, source: 'tts-wav', clock: 'wav', phase: 'idle', expression: 'neutral', mouth: 0 }), 1000), true);
  assert.equal(drv.sample(1045).mouth, 0.8);
  assert.equal(drv.sample(1090).mouth, 0);

  // Utterance 2 at t=6000ms (generation 2, pts_us 0..80ms)
  assert.equal(drv.accept(cue({ seq: 4, generation: 2, pts_us: 0, source: 'tts-wav', clock: 'wav', mouth: 500 }), 6000), true);
  assert.equal(drv.accept(cue({ seq: 5, generation: 2, pts_us: 40_000, source: 'tts-wav', clock: 'wav', mouth: 700 }), 6000), true);
  assert.equal(drv.accept(cue({ seq: 6, generation: 2, pts_us: 80_000, source: 'tts-wav', clock: 'wav', phase: 'idle', expression: 'neutral', mouth: 0 }), 6000), true);
  assert.equal(drv.sample(6045).mouth, 0.7);
  assert.equal(drv.sample(6090).mouth, 0);
});

test('multi-second tts-wav batch retains all frames beyond 32 cues', () => {
  const drv = new CompanionDriver();
  const baseMs = 10_000;
  // 125 speaking frames (0..4960ms) + 1 closing idle frame at 5000ms
  for (let i = 0; i < 125; i++) {
    const mouth = 100 + ((i * 7) % 800);
    assert.equal(
      drv.accept(
        cue({
          seq: i,
          generation: 1,
          pts_us: i * 40_000,
          source: 'tts-wav',
          clock: 'wav',
          phase: 'speaking',
          expression: 'joy',
          mouth,
        }),
        baseMs
      ),
      true
    );
  }
  assert.equal(
    drv.accept(
      cue({
        seq: 125,
        generation: 1,
        pts_us: 125 * 40_000,
        source: 'tts-wav',
        clock: 'wav',
        phase: 'idle',
        expression: 'neutral',
        mouth: 0,
      }),
      baseMs
    ),
    true
  );

  // Frame 3 (t = 120ms): mouth = (100 + 21) / 1000 = 0.121
  const early = drv.sample(baseMs + 125);
  assert.equal(early.phase, 'speaking');
  assert.equal(early.mouth, 0.121);

  // Frame 62 (t = 2480ms): mouth = (100 + ((62*7)%800)) / 1000 = 0.534
  const mid = drv.sample(baseMs + 2500);
  assert.equal(mid.phase, 'speaking');
  assert.equal(mid.mouth, 0.534);

  // Closing frame at 5000ms resets phase to idle and mouth to 0
  const end = drv.sample(baseMs + 5010);
  assert.equal(end.phase, 'idle');
  assert.equal(end.mouth, 0);
});

test('ended phase rests cleanly without locking out future utterances, while close() locks', () => {
  const drv = new CompanionDriver();
  assert.equal(
    drv.accept(cue({ seq: 0, generation: 0, pts_us: 0, mouth: 650 }), 1000),
    true
  );
  assert.equal(drv.sample(1010).mouth, 0.65);

  assert.equal(
    drv.accept(
      cue({
        seq: 1,
        generation: 1,
        pts_us: 0,
        source: 'voice-live',
        clock: 'worker',
        phase: 'ended',
        expression: 'neutral',
        mouth: 0,
      }),
      1100
    ),
    true
  );
  assert.equal(drv.sample(1110).phase, 'ended');
  assert.equal(drv.sample(1110).mouth, 0);

  // Subsequent utterance on generation 2 must animate normally
  assert.equal(
    drv.accept(cue({ seq: 2, generation: 2, pts_us: 0, source: 'tts-wav', clock: 'wav', mouth: 820 }), 2000),
    true
  );
  assert.equal(drv.sample(2010).phase, 'speaking');
  assert.equal(drv.sample(2010).mouth, 0.82);

  // Explicit close() permanently rejects future cues
  drv.close();
  assert.equal(drv.accept(cue({ seq: 3, generation: 3, pts_us: 0, mouth: 500 }), 3000), false);
});

function buildSyntheticGlb(jsonObj) {
  const jsonBytes = new TextEncoder().encode(JSON.stringify(jsonObj));
  const paddedLen = Math.ceil(jsonBytes.length / 4) * 4;
  const buf = new ArrayBuffer(20 + paddedLen);
  const view = new DataView(buf);
  view.setUint32(0, 0x46546c67, true); // glTF
  view.setUint32(4, 2, true);
  view.setUint32(8, buf.byteLength, true);
  view.setUint32(12, paddedLen, true);
  view.setUint32(16, 0x4e4f534a, true); // JSON
  const out = new Uint8Array(buf, 20, paddedLen);
  out.fill(0x20);
  out.set(jsonBytes);
  return buf;
}

test('parseGlbVrmMeta extracts VRM 0.x / 1.0 metadata safely and handles malformed input', () => {
  const vrm1 = buildSyntheticGlb({
    asset: { version: '2.0' },
    meshes: [{}, {}],
    extensions: {
      VRMC_vrm: {
        meta: { name: 'Haru3D', authors: ['Studio A'] },
        expressions: { preset: { happy: {}, sad: {}, aa: {} } },
      },
    },
  });
  const m1 = parseGlbVrmMeta(vrm1);
  assert.equal(m1.valid, true);
  assert.equal(m1.version, 'VRM 1.0');
  assert.equal(m1.title, 'Haru3D');
  assert.equal(m1.author, 'Studio A');
  assert.equal(m1.expressions, 3);
  assert.equal(m1.meshes, 2);

  const vrm0 = buildSyntheticGlb({
    asset: { version: '2.0' },
    meshes: [{}],
    extensions: {
      VRM: {
        meta: { title: 'Kitsune0', author: 'Creator B' },
        blendShapeMaster: { blendShapeGroups: [{}, {}] },
      },
    },
  });
  const m0 = parseGlbVrmMeta(vrm0);
  assert.equal(m0.valid, true);
  assert.equal(m0.version, 'VRM 0.x');
  assert.equal(m0.title, 'Kitsune0');
  assert.equal(m0.expressions, 2);

  assert.equal(parseGlbVrmMeta(new ArrayBuffer(4)).valid, false);
  assert.equal(parseGlbVrmMeta(null).valid, false);

  // Built-in renderer registration preserves operator-pre-registered overrides
  const map = new Map([['vrm-3d', { custom: true }]]);
  const reg = { register: (k, v) => map.set(k, v), has: (k) => map.has(k) };
  registerBuiltinRenderers(reg);
  assert.equal(map.get('vrm-3d').custom, true);
  assert.equal(typeof map.get('video-worker').mount, 'function');
});

test('vrm-3d renderer ignores delayed fetchAsset completion after unmount', async () => {
  const prevDoc = globalThis.document;
  try {
    globalThis.document = {
      createElement: () => ({
        width: 0,
        height: 0,
        className: '',
        getContext: () => ({ clearRect() {}, fillRect() {} }),
      }),
    };
    const map = new Map();
    const reg = { register: (k, v) => map.set(k, v), has: (k) => map.has(k) };
    registerBuiltinRenderers(reg);
    const vrm = map.get('vrm-3d');

    let resolveFetch;
    const delayed = new Promise((r) => { resolveFetch = r; });
    const host = { replaceChildren() {} };
    vrm.mount(host, { fetchAsset: () => delayed });
    vrm.unmount();

    resolveFetch(buildSyntheticGlb({ asset: { version: '2.0' } }));
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(vrm._meta, null);
    assert.equal(vrm._ctx, null);
  } finally {
    globalThis.document = prevDoc;
  }
});
