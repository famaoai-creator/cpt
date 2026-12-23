import { test } from 'node:test';
import assert from 'node:assert/strict';
import '../extension/bridge-inbox.js';

const { sessionView, shouldAutoRespond } = globalThis.cptBridgeInbox;
const session = {
  origin: 'https://shop.example',
  purpose: 'check\nstock\u202e',
  session_id: 'bcs-12345678-1234-1234-1234-123456789abc',
  expires_at: new Date(60000).toISOString(),
};
const inbox = { lastPolledAt: new Date(0).toISOString(), sessions: [session] };

test('unknown, unavailable, idle and expired are distinct from an active session', () => {
  assert.match(sessionView({}, 0).summary, /確認中|確認して/);
  assert.match(sessionView({ lastPolledAt: inbox.lastPolledAt }, 0).summary, /更新/);
  assert.match(sessionView({ ...inbox, lastError: 'private error' }, 0).summary, /接続できません/);
  assert.equal(sessionView({ ...inbox, lastError: 'offline' }, 0).cards.length, 0);
  assert.equal(sessionView({ ...inbox, lastPolledAt: new Date(59000).toISOString() }, 59999).cards.length, 1);
  assert.equal(sessionView({ ...inbox, lastPolledAt: new Date(59000).toISOString() }, 60000).cards.length, 0);
  assert.match(sessionView({ ...inbox, sessionsIncomplete: true }, 0).summary, /一部/);
});

test('prioritize pauses, never echo arguments or infer a pause from page text', () => {
  const last = { tool: 'bridge_step', op: 'fill_ref', status: 'paused', value: 'private input' };
  const view = (pause_kind) => sessionView({
    ...inbox, sessions: [session, { ...session, last: { ...last, pause_kind } }],
  }, 0);
  const { cards } = view('mfa_in_progress');
  assert.match(cards[0].hint, /多要素認証/);
  assert.match(cards[0].step, /入力.*対応待ち.*bridge_step/);
  assert.equal(cards[1].hint, '');
  assert.equal(cards[1].purpose, 'check stock ');
  assert.doesNotMatch(JSON.stringify(cards), /private input/);
  assert.match(view('need_host_permission').cards[0].hint, /このタブを接続/);
  last.status = 'completed';
  assert.equal(view('mfa_in_progress').cards[1].hint, '');
});

test('local inference opt-in never auto-answers a page sharing request', () => {
  assert.equal(shouldAutoRespond({ request_kind: 'observe_tab' }, true), false);
  assert.equal(shouldAutoRespond({ request_kind: 'local_infer' }, false), false);
  assert.equal(shouldAutoRespond({ request_kind: 'local_infer' }, true), true);
});

test('stale snapshots hide previous actions and recover after a fresh poll', () => {
  const { isCurrent, pausedCount } = globalThis.cptBridgeInbox;
  const paused = { ...inbox, sessions: [{ ...session, last: { status: 'paused' } }] };
  assert.equal(isCurrent(paused, 24999), true);
  assert.equal(pausedCount(paused, 24999), 1);
  assert.equal(isCurrent(paused, 25000), false);
  assert.equal(pausedCount(paused, 25000), 0);
  assert.equal(sessionView(paused, 25000).cards.length, 0);
  assert.match(sessionView(paused, 25000).summary, /再確認/);
  assert.equal(isCurrent(paused, -1), false);
  assert.equal(isCurrent({ ...paused, lastError: true }, 0), false);
  assert.match(sessionView({ ...paused, lastPolledAt: new Date(26000).toISOString() }, 26000).summary, /対応待ち 1/);
});

test('panel and badge exclude worker-only control payloads and distinguish auto inference', () => {
  const { panelRequests, badgeCount } = globalThis.cptBridgeInbox;
  const observe = { request_kind: 'observe_tab' };
  const infer = { request_kind: 'local_infer' };
  const step = { request_kind: 'control_step', payload: { lease_id: 'private', step: { value: 'private' } } };
  const items = panelRequests([step, infer, observe]);
  assert.deepEqual(items, [infer, observe]);
  assert.equal(badgeCount(items, true), 1);
  assert.equal(badgeCount(items, false), 2);
});
