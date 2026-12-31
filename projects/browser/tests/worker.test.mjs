import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomUUID } from 'node:crypto';
import { submitCard } from '../extension/procedures/fregi-card.js';

const event = () => ({ addListener(fn) { this.receive = fn; } });

test('worker confines tab operations and keeps control values out of the panel', async (t) => {
  let origin = 'https://shop.example';
  const site = { id: 1, url: origin + '/cart?private=1#private', active: true, windowId: 1, status: 'complete' };
  const session = 'bcs-' + randomUUID();
  const state = { connected: { tabId: 7 } };
  const storage = { browserBridgeState: state };
  const writes = [];
  const replies = [];
  const onMessage = event();
  const url = 'chrome-extension://test/sidepanel.html';
  const sent = [];
  let push;
  let request;
  const intervals = [];
  const timer = globalThis.setInterval;
  t.mock.method(globalThis, 'setInterval', (...args) => {
    const id = timer(...args);
    intervals.push(id);
    return id;
  });
  t.after(() => {
    intervals.forEach(clearInterval);
    delete globalThis.chrome;
  });
  globalThis.chrome = {
    action: { onClicked: event(), setBadgeText() {}, setBadgeBackgroundColor() {} },
    alarms: { onAlarm: event(), get: () => ({}) },
    contextMenus: { onClicked: event() },
    notifications: { onClicked: event() },
    permissions: { contains: async () => true },
    scripting: { executeScript: async () => {} },
    tabs: {
      onUpdated: event(),
      get: async () => ({ ...site }),
      update: async () => {},
      query: async () => [
        { id: 2, url: 'https://unrelated.example/', title: 'private' },
        { ...site, id: 3, pendingUrl: 'https://other.example/' },
        site,
      ],
      sendMessage: async (_, msg) => {
        sent.push(msg);
        return { ok: true, piiScrubberReady: true, url: origin, candidates: [] };
      },
      captureVisibleTab: async () => {
        site.active = false;
        return 'data:image/jpeg;base64,AAAA';
      },
    },
    storage: { session: {
      get: async () => structuredClone(storage),
      set: async (v) => { writes.push(JSON.stringify(v)); Object.assign(storage, structuredClone(v)); },
    } },
    runtime: {
      onMessage, onStartup: event(), onInstalled: event(), onConnect: event(), getURL: () => url,
      connectNative: () => ({
        onMessage: event(), onDisconnect: event(), disconnect() {},
        postMessage(msg) {
          if (msg.type === 'watch_mailbox') { push = this; return; }
          if (msg.type === 'poll_requests') {
            this.onMessage.receive({ ok: true, requests: [request], sessions: [] });
          } else {
            replies.push(msg);
            this.onMessage.receive({ ok: true });
          }
        },
      }),
    },
  };
  await import('../extension/background.js');
  const token = '0a'.repeat(16);
  push.onMessage.receive({ type: 'setup_probe', token: token + 'x' });
  assert.equal(replies.length, 0);
  push.onMessage.receive({ type: 'setup_probe', token });
  assert.deepEqual(replies.pop(), { type: 'setup_ack', token });
  chrome.runtime.onStartup.receive();
  async function run(op, more = {}) {
    request = {
      request_id: 'bbr-' + randomUUID(), request_kind: 'control_step',
      expires_at: new Date(Date.now() + 60000).toISOString(),
      payload: { origin, session_id: session, lease_id: 'lcs-' + randomUUID(), step: { op, tab_id: 1, ...more } },
    };
    const response = await new Promise((resolve) => onMessage.receive({ type: 'bridge:poll-inbox' }, { url }, resolve));
    assert.equal(response.ok, true, response.error);
    assert.deepEqual(response.inbox.requests, []);
    assert.doesNotMatch(JSON.stringify(response), /lease_id|control_step/);
    assert.equal(replies.at(-1)?.request_id, request.request_id);
    return replies.at(-1);
  }
  const listed = await run('list_tabs');
  assert.deepEqual(listed.result.tabs.map((tab) => tab.id), [1]);
  assert.equal(listed.result.tabs[0].url, origin + '/cart');
  assert.doesNotMatch(JSON.stringify(listed), /private/);
  assert.equal((await run('select_tab')).status, 'completed');
  assert.equal(storage.browserBridgeState.connected.tabId, 7);
  assert.equal((await run('snapshot')).status, 'completed');
  assert.equal(sent.find((m) => m.type === 'bridge:get-ai-page-source').expectedOrigin, origin);
  assert.equal((await run('screenshot')).status, 'failed');
  assert.ok(!replies.some((r) => r.type === 'store_artifact'));
  site.pendingUrl = 'https://other.example/';
  assert.equal((await run('snapshot')).status, 'failed');
  const scripts = [];
  chrome.scripting.executeScript = async (opts) => { scripts.push(opts); return [{ result: { state: 'dispatched' } }]; };
  const sha256 = createHash('sha256').update(String(submitCard)).digest('hex');
  const step = { procedure: 'fregi-card', sha256, input: { total: 1 } };
  const procedure = async (more = {}) => (await run('run_procedure', { ...step, ...more })).result.outcome;
  assert.deepEqual(await procedure(), { state: 'not_started', reason: 'no_tab_on_the_site' });
  origin = 'https://eltax.f-regi.com';
  site.url = origin + '/fc/direct/fixture';
  site.active = true;
  delete site.pendingUrl;
  assert.equal((await run('select_tab')).status, 'completed');
  scripts.length = 0; // the content scripts that select_tab put in
  assert.deepEqual(await procedure({ sha256: '0'.repeat(64) }), { state: 'not_started', reason: 'reload_the_extension' });
  assert.deepEqual(await procedure({ procedure: 'toString' }), { state: 'not_started', reason: 'no_such_procedure' });
  assert.equal(scripts.length, 0);
  assert.deepEqual(await procedure(), { state: 'dispatched' });
  assert.equal(scripts[0].world, 'ISOLATED');
  assert.deepEqual(scripts[0].target, { tabId: 1, frameIds: [0] });
  assert.equal(scripts[0].func, submitCard);
  assert.deepEqual(scripts[0].args, [{ total: 1 }]);
  chrome.scripting.executeScript = async () => [{ result: { state: 'not_started', reason: 'page_mismatch' } }];
  assert.deepEqual(await procedure(), { state: 'not_started', reason: 'page_mismatch' });
  // The page may have been left by the click itself: an error is not "nothing happened".
  chrome.scripting.executeScript = async () => { throw new Error('frame removed'); };
  assert.deepEqual(await procedure(), { state: 'unknown' });
  assert.ok(writes.length);
  assert.doesNotMatch(writes.join(''), /lease_id|control_step/);
});

test('a replacement document rejects messages for another origin', async (t) => {
  const onMessage = event();
  globalThis.chrome = { runtime: { onMessage } };
  globalThis.location = { origin: 'https://other.example' };
  globalThis.window = globalThis.document = { addEventListener() {} };
  t.after(() => {
    for (const key of ['window', 'document', 'location', 'chrome']) delete globalThis[key];
  });
  await import('../extension/content.js');
  for (const type of ['bridge:execute-step', 'bridge:get-ai-target-candidates', 'bridge:get-ai-page-source']) {
    let reply;
    onMessage.receive({ type, expectedOrigin: 'https://shop.example' }, {}, (r) => { reply = r; });
    assert.equal(reply.ok, false);
  }
});
