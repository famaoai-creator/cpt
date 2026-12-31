import { test } from 'node:test';
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';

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
  async function run(op) {
    request = {
      request_id: 'bbr-' + randomUUID(), request_kind: 'control_step',
      expires_at: new Date(Date.now() + 60000).toISOString(),
      payload: { origin, session_id: session, lease_id: 'lcs-' + randomUUID(), step: { op, tab_id: 1 } },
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
  assert.equal((await run('tax_payment')).status, 'failed');
  origin = 'https://eltax.f-regi.com';
  site.url = origin + '/fc/direct/fixture';
  site.active = true;
  delete site.pendingUrl;
  assert.equal((await run('select_tab')).status, 'completed');
  const scripts = [];
  chrome.scripting.executeScript = async opts => { scripts.push(opts); return [{result:true}]; };
  assert.equal((await run('tax_payment')).result.outcome.status, 'click_dispatched');
  assert.equal(scripts[0].world, 'ISOLATED');
  assert.deepEqual(scripts[0].target, {tabId:1, frameIds:[0]});
  assert.equal(scripts[0].func.name,'submitTaxPayment');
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
