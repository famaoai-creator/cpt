import { CompanionDriver } from '/companion-client.mjs';
import { registerBuiltinRenderers } from '/renderers.mjs';

const STR = {
  ja: {
    gateTitle: 'アクセス鍵が必要です',
    gateDesc: '端末に表示されたアドレス（#k=...）から開くか、鍵を貼り付けてください。',
    connecting: '接続中…',
    live: 'ライブ',
    offline: '切断',
    demoSpeak: '発話・口パク確認',
    wavUpload: 'WAV 口パク再生',
    interrupt: '中断 (I)',
    queue: '判断待ち',
    works: 'レビュー待ち',
    holds: '保留',
    sessions: '実行中',
    actionsTitle: '安全な操作案内（端末で実行）',
    copy: 'コピー',
    copied: 'コピー済み',
    chatTitle: '対話',
    chatPlaceholder: 'キャラクターに話しかける…',
    send: '送信',
    deskLive: 'desk 接続',
    deskPreview: 'ローカル応答プレビュー',
    ttsSuffix: ' + TTS 音声',
    pttHold: '押している間だけ録音します（離すと文字にします）',
    pttUnconfigured: '音声入力を使うには --voice-stt を指定してください',
    pttListening: '聞いています…',
    pttWorking: '文字にしています…',
    pttEmpty: '聞き取れませんでした',
    pttTooLong: '60 秒までです',
    muteTitle: '音声出力をミュート',
    unmuteTitle: '音声出力のミュートを解除',
    heldPlaceholder: '保留中のため対話・音声は一時停止しています',
    wavTooLarge: 'WAV ファイルは 8 MiB 以下にしてください',
    replay: '音声をもう一度再生',
    clearChat: '履歴クリア',
    reloadPacks: 'キャラクターパックを再読み込み',
    authExpired: 'アクセス鍵が無効または変更されました。最新の #k=... 鍵を貼り付けてください。',
    kindTags: { animal: '動物', 'stylized-2d': '擬人化', 'vrm-3d': '3D', 'human-copy': 'AIコピー' },
    greeting: (name, comp) => `${name} が ${comp} の案内を担当しています。`,
    quickPrompts: ['今の状況を教えて', '判断待ちを整理して', 'レビュー待ちを確認'],
    vrmHint: 'VRM 3D レンダラー待機中（window.CptCompanionRenderers で拡張可）',
    phases: {
      idle: '待機中',
      listening: '聞いています',
      thinking: '処理中',
      responding: '応答準備',
      speaking: '話しています',
      checking: '確認中',
      needs_person: '確認待ち',
      alert: '要注意',
      held: '保留中（停止）',
      interrupted: '中断しました',
      ended: '終了',
    },
  },
  en: {
    gateTitle: 'Access Key Required',
    gateDesc: 'Open from the #k=... URL printed in the terminal, or paste the key below.',
    connecting: 'Connecting…',
    live: 'Live',
    offline: 'Disconnected',
    demoSpeak: 'Test Voice & Lip-Sync',
    wavUpload: 'Play WAV Lip-Sync',
    interrupt: 'Interrupt (I)',
    queue: 'Decisions',
    works: 'Reviews',
    holds: 'Holds',
    sessions: 'Sessions',
    actionsTitle: 'Safe Terminal Hints',
    copy: 'Copy',
    copied: 'Copied',
    chatTitle: 'Conversation',
    chatPlaceholder: 'Talk to your companion…',
    send: 'Send',
    deskLive: 'desk connected',
    deskPreview: 'local preview mode',
    ttsSuffix: ' + local TTS',
    pttHold: 'Hold to record (release to transcribe)',
    pttUnconfigured: 'Pass --voice-stt to enable push-to-talk transcription',
    pttListening: 'Listening…',
    pttWorking: 'Transcribing…',
    pttEmpty: 'Nothing was heard',
    pttTooLong: 'At most 60 seconds',
    muteTitle: 'Mute audio output',
    unmuteTitle: 'Unmute audio output',
    heldPlaceholder: 'Paused while compartment is held',
    wavTooLarge: 'WAV file must be at most 8 MiB',
    replay: 'Replay voice',
    clearChat: 'Clear',
    reloadPacks: 'Reload character packs',
    authExpired: 'Access key is invalid or changed. Paste the current #k=... key below.',
    kindTags: { animal: 'Animal', 'stylized-2d': '2D', 'vrm-3d': '3D', 'human-copy': 'AI Copy' },
    greeting: (name, comp) => `${name} is ready to assist in ${comp}.`,
    quickPrompts: ['Summarize current status', 'Review pending decisions', 'Check delivered work'],
    vrmHint: 'VRM 3D renderer ready (mount via window.CptCompanionRenderers)',
    phases: {
      idle: 'Idle',
      listening: 'Listening',
      thinking: 'Thinking',
      responding: 'Responding',
      speaking: 'Speaking',
      checking: 'Checking',
      needs_person: 'Waiting on you',
      alert: 'Alert',
      held: 'Held (paused)',
      interrupted: 'Interrupted',
      ended: 'Ended',
    },
  },
};

const COMPARTMENT_PALETTE = ['#2f6fed', '#12805c', '#9a3412', '#7c3aed', '#0f766e', '#b45309'];
const MAX_CHAT_ENTRIES = 100;
const MAX_AUDIO_REPLIES = 10;
const MAX_CLIENT_WAV_BYTES = 8 << 20;

function readPref(key, fallback) {
  try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; }
}
function writePref(key, value) {
  try { localStorage.setItem(key, value); } catch { /* ignore storage restrictions */ }
}

const initialTheme = readPref(
  'cpt-companion-theme',
  window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
);
document.documentElement.setAttribute('data-theme', initialTheme);

function compartmentColor(name) {
  let h = 0;
  for (let i = 0; i < name.length; i++) h = (h * 31 + name.charCodeAt(i)) >>> 0;
  return COMPARTMENT_PALETTE[h % COMPARTMENT_PALETTE.length];
}

// Public plugin hook for Stage 3/6 custom renderers (e.g. three-vrm or video-worker canvas).
const rendererPlugins = new Map();
window.CptCompanionRenderers = Object.freeze({
  register(kind, handler) {
    if (typeof kind === 'string' && handler) rendererPlugins.set(kind, handler);
  },
  has(kind) {
    return rendererPlugins.has(kind);
  },
});

const m = /[#&]k=([0-9a-f]+)/.exec(location.hash);
if (m) {
  sessionStorage.setItem('cpt-companion-key', m[1]);
  history.replaceState(null, '', location.pathname + location.search);
}
let KEY = sessionStorage.getItem('cpt-companion-key') || '';

const el = (id) => document.getElementById(id);
const driver = new CompanionDriver();
const assetUrls = new Map();

let locale = 'ja';
let currentInfo = null;
let currentCompartment = '';
let activeAudio = null;
let audioCtx = null;
let rafId = null;
let eventsStarted = false;
let liveState = 'connecting';
let activePlugin = null;
let audioMuted = readPref('cpt-companion-muted', '0') === '1';
let isHeld = false;
let stageDirty = true;
let sayInFlight = false;
let nextReplySeq = 1;

const chatHistoryByComp = new Map();
const audioReplyCache = new Map();

let lastPhase = null;
let lastExpr = null;
let lastMouth = -1;
let lastCaption = null;
let lastRenderer = null;
let lastPackId = null;
let assetLoadToken = 0;

async function api(method, path, body, rawContentType = null) {
  const headers = { 'X-Cpt-Companion': KEY };
  let payload = undefined;
  if (rawContentType) {
    headers['Content-Type'] = rawContentType;
    payload = body;
  } else if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    payload = JSON.stringify(body);
  }
  const r = await fetch(path, { method, headers, body: payload, cache: 'no-store' });
  const j = await r.json().catch(() => ({ error: `HTTP ${r.status}` }));
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}

function stopAudio() {
  if (activeAudio) {
    try { activeAudio.stop(); } catch { /* already stopped */ }
    activeAudio = null;
  }
}

async function playWavAndSync(wavBytes, events) {
  stopAudio();
  const Ctx = window.AudioContext || window.webkitAudioContext;
  if (!audioMuted && Ctx && wavBytes) {
    audioCtx ??= new Ctx();
    if (audioCtx.state === 'suspended') await audioCtx.resume();
    const copy = wavBytes.slice().buffer;
    const decoded = await audioCtx.decodeAudioData(copy);
    const src = audioCtx.createBufferSource();
    src.buffer = decoded;
    src.connect(audioCtx.destination);
    activeAudio = src;
    src.start();
  }
  const baseMs = performance.now();
  for (const ev of events) {
    driver.accept(ev, baseMs);
  }
}

async function replayCachedAudio(replyId) {
  const wavBytes = audioReplyCache.get(replyId);
  if (!wavBytes || isHeld) return;
  try {
    const res = await api('POST', '/api/lipsync-wav', wavBytes, 'audio/wav');
    await playWavAndSync(wavBytes, res.events || []);
  } catch {
    await playWavAndSync(wavBytes, []);
  }
}

function buildChatNode(entry) {
  const div = document.createElement('div');
  div.className = `msg msg-${entry.role}`;
  if (entry.role === 'bot' && entry.replyId && audioReplyCache.has(entry.replyId)) {
    const span = document.createElement('span');
    span.textContent = entry.text;
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'msg-replay';
    btn.textContent = '🔊';
    btn.title = STR[locale].replay;
    btn.setAttribute('aria-label', STR[locale].replay);
    btn.disabled = isHeld;
    btn.addEventListener('click', () => replayCachedAudio(entry.replyId));
    div.append(span, btn);
  } else {
    div.textContent = entry.text;
  }
  return div;
}

function renderChatLog(comp) {
  const log = el('chat-log');
  log.replaceChildren();
  const list = chatHistoryByComp.get(comp) || [];
  if (list.length === 0 && currentInfo && el('char-name').textContent) {
    const greet = STR[locale].greeting(el('char-name').textContent, comp);
    const entry = { role: 'sys', text: greet, replyId: null };
    chatHistoryByComp.set(comp, [entry]);
    log.appendChild(buildChatNode(entry));
    return;
  }
  for (const entry of list) {
    log.appendChild(buildChatNode(entry));
  }
  log.scrollTop = log.scrollHeight;
}

function appendChat(role, text, wavBytes = null, targetComp = null) {
  const comp = targetComp || currentCompartment || currentInfo?.compartment || '_default';
  let replyId = null;
  if (wavBytes && wavBytes.length > 0) {
    replyId = nextReplySeq++;
    audioReplyCache.set(replyId, wavBytes);
    while (audioReplyCache.size > MAX_AUDIO_REPLIES) {
      const oldest = audioReplyCache.keys().next().value;
      audioReplyCache.delete(oldest);
    }
  }
  const list = chatHistoryByComp.get(comp) || [];
  const entry = { role, text, replyId };
  list.push(entry);
  if (list.length > MAX_CHAT_ENTRIES) list.splice(0, list.length - MAX_CHAT_ENTRIES);
  chatHistoryByComp.set(comp, list);

  if (comp === currentCompartment) {
    const log = el('chat-log');
    log.appendChild(buildChatNode(entry));
    log.scrollTop = log.scrollHeight;
  }
}

function syncInteractionAvailability() {
  const L = STR[locale] || STR.ja;
  const input = el('chat-input');
  const sendBtn = el('chat-send');
  const ptt = el('ptt-btn');
  input.disabled = sayInFlight || isHeld;
  input.placeholder = isHeld ? L.heldPlaceholder : L.chatPlaceholder;
  sendBtn.disabled = sayInFlight || isHeld;
  if (ptt && currentInfo) {
    ptt.disabled = !currentInfo.voice_stt_configured || isHeld;
  }
  for (const chip of el('quick-prompts').querySelectorAll('button')) {
    chip.disabled = sayInFlight || isHeld;
  }
  for (const btn of el('chat-log').querySelectorAll('.msg-replay')) {
    btn.disabled = isHeld;
  }
}

function renderQuickPrompts() {
  const L = STR[locale] || STR.ja;
  const box = el('quick-prompts');
  box.replaceChildren();
  for (const prompt of L.quickPrompts) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'chip-btn';
    btn.textContent = prompt;
    btn.disabled = sayInFlight || isHeld;
    btn.addEventListener('click', () => submitChatText(prompt));
    box.appendChild(btn);
  }
}

function applyLocale() {
  const L = STR[locale] || STR.ja;
  el('gate-title').textContent = L.gateTitle;
  el('gate-desc').textContent = L.gateDesc;
  el('demo-speak-btn').textContent = L.demoSpeak;
  el('wav-upload-label').textContent = L.wavUpload;
  el('interrupt-btn').textContent = L.interrupt;
  el('lbl-queue').textContent = L.queue;
  el('lbl-works').textContent = L.works;
  el('lbl-holds').textContent = L.holds;
  el('lbl-sessions').textContent = L.sessions;
  el('actions-title').textContent = L.actionsTitle;
  el('chat-title').textContent = L.chatTitle;
  el('chat-send').textContent = L.send;
  el('chat-clear-btn').textContent = L.clearChat;
  const reloadBtn = el('pack-reload-btn');
  if (reloadBtn) {
    reloadBtn.title = L.reloadPacks;
    reloadBtn.setAttribute('aria-label', L.reloadPacks);
  }
  renderQuickPrompts();

  const livePill = el('live-pill');
  livePill.setAttribute('data-live', liveState);
  livePill.textContent = liveState === 'open' ? L.live : liveState === 'closed' ? L.offline : L.connecting;

  if (currentInfo) {
    const baseMode = currentInfo.desk_configured ? L.deskLive : L.deskPreview;
    el('desk-mode').textContent = currentInfo.tts_configured ? `${baseMode}${L.ttsSuffix}` : baseMode;
    const ptt = el('ptt-btn');
    const pttLabel = currentInfo.voice_stt_configured ? L.pttHold : L.pttUnconfigured;
    ptt.title = pttLabel;
    ptt.setAttribute('aria-label', pttLabel);
  }
  syncInteractionAvailability();
  if (lastPhase) {
    el('phase-label').textContent = L.phases[lastPhase] || lastPhase;
  }
  const muteBtn = el('mute-btn');
  if (muteBtn) {
    muteBtn.textContent = audioMuted ? '🔇' : '🔊';
    muteBtn.setAttribute('aria-pressed', audioMuted ? 'true' : 'false');
    const mTitle = audioMuted ? L.unmuteTitle : L.muteTitle;
    muteBtn.title = mTitle;
    muteBtn.setAttribute('aria-label', mTitle);
  }
  if (currentInfo?.renderer === 'vrm-3d' && !activePlugin) {
    const host = el('custom-renderer-host');
    if (host.firstChild) host.firstChild.textContent = L.vrmHint;
  }
}

function applyInfo(info) {
  currentInfo = info;
  const renderer = info.renderer || 'sprite-2d';
  el('renderer-pill').textContent = renderer;
  el('avatar-stage').setAttribute('data-renderer', renderer);

  const anchor = info.mouth_anchor || { x: 0.5, y: 0.62, width: 0.2 };
  document.documentElement.style.setProperty('--mouth-x', String(anchor.x));
  document.documentElement.style.setProperty('--mouth-y', String(anchor.y));
  document.documentElement.style.setProperty('--mouth-w', String(anchor.width));

  const consentPill = el('consent-pill');
  if (info.consent_ref) {
    consentPill.textContent = `consent: ${info.consent_ref}`;
    consentPill.hidden = false;
  } else {
    consentPill.hidden = true;
  }

  const packSel = el('pack-select');
  packSel.replaceChildren();
  const tags = STR[locale]?.kindTags || {};
  for (const p of info.packs || []) {
    const opt = document.createElement('option');
    opt.value = p.id;
    const baseName = locale === 'en' ? p.display_name_en : p.display_name_ja;
    const tag = tags[p.kind];
    opt.textContent = tag ? `[${tag}] ${baseName}` : baseName;
    if (p.id === info.active_pack) opt.selected = true;
    packSel.appendChild(opt);
  }

  const compSel = el('comp-select');
  compSel.replaceChildren();
  const comps = info.compartments?.length ? info.compartments : [info.compartment];
  for (const c of comps) {
    const opt = document.createElement('option');
    opt.value = c;
    opt.textContent = c;
    if (c === info.compartment) opt.selected = true;
    compSel.appendChild(opt);
  }

  if (lastRenderer !== renderer || lastPackId !== info.active_pack) {
    if (activePlugin && typeof activePlugin.unmount === 'function') {
      try { activePlugin.unmount(); } catch { /* ignore */ }
    }
    activePlugin = null;
    const host = el('custom-renderer-host');
    host.replaceChildren();
    host.hidden = true;
    lastRenderer = renderer;
    lastPackId = info.active_pack || null;
  }
  stageDirty = true;

  applyLocale();
}

function renderStateSnapshot(st) {
  if (!st) return;
  const compChanged = st.compartment && st.compartment !== currentCompartment;
  currentCompartment = st.compartment || currentCompartment;
  isHeld = st.phase === 'held';
  locale = st.locale === 'en' ? 'en' : 'ja';
  el('char-name').textContent = st.character.display_name;
  el('disclosure-pill').textContent = st.character.badge_text;
  el('comp-pill').textContent = st.compartment;
  document.documentElement.style.setProperty('--comp-accent', compartmentColor(st.compartment));
  applyLocale();
  if (compChanged) renderChatLog(currentCompartment);
  stageDirty = true;

  const wm = el('human-copy-watermark');
  if (st.character.kind === 'human-copy') {
    wm.textContent = st.character.badge_text;
    wm.hidden = false;
  } else {
    wm.hidden = true;
  }

  const qCount = st.counts.queue ?? 0;
  const wCount = st.counts.delivered_works ?? 0;
  const hCount = st.counts.holds ?? 0;
  const sCount = st.counts.running_sessions ?? 0;
  el('val-queue').textContent = String(qCount);
  el('val-works').textContent = String(wCount);
  el('val-holds').textContent = String(hCount);
  el('val-sessions').textContent = String(sCount);
  el('stat-queue-card').setAttribute('data-level', qCount > 0 ? 'warn' : 'idle');
  el('stat-works-card').setAttribute('data-level', wCount > 0 ? 'warn' : 'idle');
  el('stat-holds-card').setAttribute('data-level', hCount > 0 ? 'bad' : 'idle');
  el('stat-sessions-card').setAttribute('data-level', sCount > 0 ? 'active' : 'idle');
  if (st.caption && st.caption !== lastCaption) {
    lastCaption = st.caption;
    el('caption-bubble').textContent = st.caption;
  }

  const box = el('actions-box');
  const list = el('actions-list');
  list.replaceChildren();
  const actions = Array.isArray(st.actions) ? st.actions : [];
  box.hidden = actions.length === 0;
  for (const act of actions) {
    const row = document.createElement('div');
    row.className = 'action-row';
    const lbl = document.createElement('span');
    lbl.textContent = act.label;
    row.appendChild(lbl);
    if (act.hint) {
      const right = document.createElement('span');
      const code = document.createElement('code');
      code.className = 'action-cmd';
      code.textContent = act.hint;
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'btn-ghost';
      btn.textContent = STR[locale].copy;
      btn.addEventListener('click', async () => {
        try {
          await navigator.clipboard.writeText(act.hint);
          btn.textContent = STR[locale].copied;
          setTimeout(() => { btn.textContent = STR[locale].copy; }, 1800);
        } catch {
          btn.textContent = act.hint;
        }
      });
      right.append(code, document.createTextNode(' '), btn);
      row.appendChild(right);
    }
    list.appendChild(row);
  }
}

function updateStageVisuals(snap) {
  const renderer = currentInfo?.renderer || 'sprite-2d';
  const plugin = rendererPlugins.get(renderer);
  const host = el('custom-renderer-host');

  if (plugin && !activePlugin) {
    host.hidden = false;
    el('sprite-base').hidden = true;
    el('sprite-blink').hidden = true;
    el('sprite-mouth').hidden = true;
    el('overlay-mouth').hidden = true;
    el('fallback-badge').hidden = true;
    activePlugin = plugin;
    if (typeof plugin.mount === 'function') {
      plugin.mount(host, {
        info: currentInfo,
        driver,
        fetchAsset: async (k) => {
          const r = await fetch(`/api/pack/asset/${encodeURIComponent(k)}`, { headers: { 'X-Cpt-Companion': KEY }, cache: 'no-store' });
          if (!r.ok) throw new Error(`HTTP ${r.status}`);
          return r.arrayBuffer();
        },
      });
    }
  }
  if (activePlugin && typeof activePlugin.update === 'function') {
    activePlugin.update(snap);
    return;
  }

  const baseImg = el('sprite-base');
  const blinkImg = el('sprite-blink');
  const mouthImg = el('sprite-mouth');
  const overlayMouth = el('overlay-mouth');
  const fallback = el('fallback-badge');

  if (renderer === 'vrm-3d') {
    baseImg.hidden = true;
    blinkImg.hidden = true;
    mouthImg.hidden = true;
    overlayMouth.hidden = true;
    fallback.hidden = true;
    host.hidden = false;
    if (!host.firstChild) {
      const p = document.createElement('p');
      p.className = 'desk-mode';
      p.textContent = STR[locale].vrmHint;
      host.appendChild(p);
    }
    return;
  }

  host.hidden = true;
  const exprKey = snap.phase === 'held' ? 'alert' : snap.expression;
  const chosenUrl =
    renderer === 'video-worker'
      ? assetUrls.get('reference') || assetUrls.get(exprKey) || assetUrls.get('neutral')
      : assetUrls.get(exprKey) || assetUrls.get('neutral');

  if (chosenUrl) {
    if (baseImg.getAttribute('src') !== chosenUrl) baseImg.setAttribute('src', chosenUrl);
    baseImg.hidden = false;
    fallback.hidden = true;
  } else {
    baseImg.hidden = true;
    fallback.textContent = el('disclosure-pill').textContent || 'AI';
    fallback.hidden = false;
  }

  const blinkUrl = assetUrls.get('blink');
  if (renderer === 'sprite-2d' && blinkUrl && snap.phase !== 'held' && snap.expression !== 'joy' && snap.expression !== 'alert') {
    if (blinkImg.getAttribute('src') !== blinkUrl) blinkImg.setAttribute('src', blinkUrl);
    blinkImg.hidden = false;
  } else {
    blinkImg.hidden = true;
  }

  const mouthUrl = assetUrls.get('mouth_open');
  const mouthMode = currentInfo?.mouth_mode || 'auto';
  const speakingNow = snap.mouth > 0.01 && snap.phase === 'speaking';
  if (speakingNow && mouthUrl && mouthMode !== 'overlay') {
    if (mouthImg.getAttribute('src') !== mouthUrl) mouthImg.setAttribute('src', mouthUrl);
    mouthImg.hidden = false;
    overlayMouth.hidden = true;
  } else if (speakingNow && chosenUrl) {
    mouthImg.hidden = true;
    overlayMouth.hidden = false;
  } else {
    mouthImg.hidden = true;
    overlayMouth.hidden = true;
  }
}

function renderLoop() {
  if (document.hidden) {
    rafId = requestAnimationFrame(renderLoop);
    return;
  }
  const snap = driver.sample(performance.now());
  const stage = el('avatar-stage');
  const mouthRounded = Math.round(snap.mouth * 1000) / 1000;
  let dirty = stageDirty || Boolean(activePlugin);

  if (snap.phase !== lastPhase) {
    lastPhase = snap.phase;
    isHeld = snap.phase === 'held';
    stage.setAttribute('data-phase', snap.phase);
    const L = STR[locale] || STR.ja;
    el('phase-label').textContent = L.phases[snap.phase] || snap.phase;
    syncInteractionAvailability();
    dirty = true;
  }
  if (snap.expression !== lastExpr) {
    lastExpr = snap.expression;
    stage.setAttribute('data-expression', snap.expression);
    dirty = true;
  }
  if (mouthRounded !== lastMouth) {
    lastMouth = mouthRounded;
    document.documentElement.style.setProperty('--mouth-open', String(mouthRounded));
    dirty = true;
  }
  if (snap.caption && snap.caption !== lastCaption) {
    lastCaption = snap.caption;
    el('caption-bubble').textContent = snap.caption;
  }

  if (dirty) {
    updateStageVisuals(snap);
    stageDirty = false;
  }
  rafId = requestAnimationFrame(renderLoop);
}

async function loadAssets(assetKeys) {
  const token = ++assetLoadToken;
  for (const url of assetUrls.values()) URL.revokeObjectURL(url);
  assetUrls.clear();
  const nextUrls = new Map();
  for (const key of assetKeys) {
    try {
      const r = await fetch(`/api/pack/asset/${encodeURIComponent(key)}`, {
        headers: { 'X-Cpt-Companion': KEY },
        cache: 'no-store',
      });
      if (!r.ok) continue;
      const blob = await r.blob();
      if (token !== assetLoadToken) return;
      nextUrls.set(key, URL.createObjectURL(blob));
    } catch {
      /* fallback badge remains active */
    }
  }
  if (token !== assetLoadToken) {
    for (const url of nextUrls.values()) URL.revokeObjectURL(url);
    return;
  }
  for (const [k, u] of nextUrls) assetUrls.set(k, u);
  stageDirty = true;
}

async function connectEvents() {
  if (eventsStarted) return;
  eventsStarted = true;
  const pill = el('live-pill');
  let backoffMs = 1000;
  while (true) {
    try {
      liveState = 'connecting';
      pill.setAttribute('data-live', liveState);
      pill.textContent = STR[locale].connecting;
      const r = await fetch('/api/events', { headers: { 'X-Cpt-Companion': KEY }, cache: 'no-store' });
      if (r.status === 401) {
        eventsStarted = false;
        liveState = 'closed';
        el('key-gate').hidden = false;
        el('app').hidden = true;
        el('gate-desc').textContent = STR[locale].authExpired;
        return;
      }
      if (!r.ok || !r.body) throw new Error(`HTTP ${r.status}`);
      backoffMs = 1000;
      liveState = 'open';
      pill.setAttribute('data-live', liveState);
      pill.textContent = STR[locale].live;
      const reader = r.body.getReader();
      const dec = new TextDecoder();
      let buf = '';
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        let idx;
        while ((idx = buf.indexOf('\n\n')) !== -1) {
          const frame = buf.slice(0, idx);
          buf = buf.slice(idx + 2);
          for (const line of frame.split('\n')) {
            if (!line.startsWith('data: ')) continue;
            try {
              const payload = JSON.parse(line.slice(6));
              if (payload.schema === 'cpt.companion-event/1') {
                driver.accept(payload, performance.now());
                if (payload.phase === 'held' || payload.phase === 'interrupted') stopAudio();
              } else if (payload.schema === 'cpt.companion-state/1') {
                renderStateSnapshot(payload);
              }
            } catch { /* ignore malformed frame */ }
          }
        }
      }
    } catch {
      liveState = 'closed';
      pill.setAttribute('data-live', liveState);
      pill.textContent = STR[locale].offline;
      await new Promise((res) => setTimeout(res, backoffMs));
      backoffMs = Math.min(15000, backoffMs * 2);
    }
  }
}

function decodeBase64(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

// ---------------------------------------------------------------------------
// Push-to-Talk (16 kHz mono PCM16 WAV -> POST /api/voice, inserts into input)
// ---------------------------------------------------------------------------
const PTT_RATE = 16000;
const PTT_MAX_MS = 60000;
let pttRec = null;
let pttTimer = null;
let pttBegan = 0;

async function startPttRecording() {
  const L = STR[locale];
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
  });
  const mr = new MediaRecorder(stream);
  const parts = [];
  mr.ondataavailable = (e) => { if (e.data.size) parts.push(e.data); };
  const began = Date.now();
  const limit = setTimeout(() => {
    if (mr.state === 'recording') {
      appendChat('sys', L.pttTooLong);
      mr.stop();
    }
  }, PTT_MAX_MS);
  mr.start();
  return {
    stop: () => new Promise((resolve) => {
      clearTimeout(limit);
      const done = async () => {
        stream.getTracks().forEach((t) => t.stop());
        if (Date.now() - began < 300 || !parts.length) return resolve(null);
        try {
          resolve(await encodeBlobToWav16k(new Blob(parts, { type: mr.mimeType })));
        } catch (err) {
          appendChat('sys', err.message);
          resolve(null);
        }
      };
      if (mr.state === 'inactive') done();
      else { mr.onstop = done; mr.stop(); }
    }),
  };
}

async function encodeBlobToWav16k(blob) {
  const buf = await blob.arrayBuffer();
  const ctx = new AudioContext();
  let audio;
  try { audio = await ctx.decodeAudioData(buf); } finally { ctx.close(); }
  const secs = Math.min(audio.duration, PTT_MAX_MS / 1000);
  const off = new OfflineAudioContext(1, Math.max(1, Math.ceil(secs * PTT_RATE)), PTT_RATE);
  const src = off.createBufferSource();
  src.buffer = audio;
  src.connect(off.destination);
  src.start();
  const pcm = (await off.startRendering()).getChannelData(0);
  const out = new DataView(new ArrayBuffer(44 + pcm.length * 2));
  const writeStr = (o, s) => [...s].forEach((c, i) => out.setUint8(o + i, c.charCodeAt(0)));
  writeStr(0, 'RIFF');
  out.setUint32(4, 36 + pcm.length * 2, true);
  writeStr(8, 'WAVE');
  writeStr(12, 'fmt ');
  out.setUint32(16, 16, true);
  out.setUint16(20, 1, true);
  out.setUint16(22, 1, true);
  out.setUint32(24, PTT_RATE, true);
  out.setUint32(28, PTT_RATE * 2, true);
  out.setUint16(32, 2, true);
  out.setUint16(34, 16, true);
  writeStr(36, 'data');
  out.setUint32(40, pcm.length * 2, true);
  for (let i = 0; i < pcm.length; i++) {
    out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, pcm[i])) * 0x7fff, true);
  }
  return new Blob([out.buffer], { type: 'audio/wav' });
}

const pttBtn = el('ptt-btn');
const clearPttFeedback = () => {
  if (pttTimer) {
    clearInterval(pttTimer);
    pttTimer = null;
  }
  el('avatar-stage').setAttribute('data-phase', lastPhase || 'idle');
  el('phase-label').textContent = STR[locale].phases[lastPhase || 'idle'] || (lastPhase || 'idle');
};
const beginPtt = async (e) => {
  e.preventDefault();
  if (pttBtn.disabled || pttRec) return;
  try {
    pttRec = await startPttRecording();
    pttBegan = Date.now();
    pttBtn.setAttribute('aria-pressed', 'true');
    el('avatar-stage').setAttribute('data-phase', 'listening');
    el('phase-label').textContent = STR[locale].phases.listening;
    el('caption-bubble').textContent = `${STR[locale].pttListening} (0s)`;
    pttTimer = setInterval(() => {
      const secs = Math.floor((Date.now() - pttBegan) / 1000);
      el('caption-bubble').textContent = `${STR[locale].pttListening} (${secs}s)`;
    }, 500);
  } catch (err) {
    clearPttFeedback();
    appendChat('sys', err.message);
    pttRec = null;
  }
};
const endPtt = async () => {
  if (!pttRec) return;
  const r = pttRec;
  pttRec = null;
  pttBtn.setAttribute('aria-pressed', 'false');
  clearPttFeedback();
  const wav = await r.stop();
  if (!wav) return;
  el('caption-bubble').textContent = STR[locale].pttWorking;
  try {
    const res = await api('POST', '/api/voice', wav, 'audio/wav');
    const txt = String(res.text || '').trim();
    if (!txt) {
      appendChat('sys', STR[locale].pttEmpty);
      return;
    }
    const input = el('chat-input');
    input.value = input.value ? `${input.value} ${txt}` : txt;
    input.focus();
  } catch (err) {
    appendChat('sys', err.message);
  }
};
pttBtn.addEventListener('pointerdown', beginPtt);
for (const ev of ['pointerup', 'pointerleave', 'pointercancel']) pttBtn.addEventListener(ev, endPtt);
pttBtn.addEventListener('keydown', (e) => { if ((e.key === ' ' || e.key === 'Enter') && !e.repeat) beginPtt(e); });
pttBtn.addEventListener('keyup', (e) => { if (e.key === ' ' || e.key === 'Enter') endPtt(); });

// ---------------------------------------------------------------------------
// Boot & Event Handlers
// ---------------------------------------------------------------------------
async function boot() {
  if (!KEY) {
    el('key-gate').hidden = false;
    el('app').hidden = true;
    return;
  }
  try {
    const info = await api('GET', '/api/info');
    if (info.renderer_plugin_configured) {
      try {
        await import('/renderer-plugin.mjs');
      } catch (pluginErr) {
        appendChat('sys', `renderer-plugin: ${pluginErr.message}`, null, info.compartment);
      }
    }
    registerBuiltinRenderers(window.CptCompanionRenderers);

    el('key-gate').hidden = true;
    el('app').hidden = false;
    applyInfo(info);

    await loadAssets(info.asset_keys || []);
    const st = await api('GET', '/api/state');
    renderStateSnapshot(st);
    const initEv = await api('GET', '/api/snapshot-event');
    driver.accept(initEv, performance.now());

    if (!rafId) rafId = requestAnimationFrame(renderLoop);
    connectEvents();
  } catch (err) {
    el('key-gate').hidden = false;
    el('app').hidden = true;
    el('gate-desc').textContent = err.message;
  }
}

el('key-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const raw = el('key-input').value.trim();
  const match = /[#&]?k=([0-9a-f]+)/i.exec(raw);
  KEY = (match ? match[1] : raw).toLowerCase();
  sessionStorage.setItem('cpt-companion-key', KEY);
  el('chat-clear-btn').addEventListener('click', () => {
  const comp = currentCompartment || currentInfo?.compartment;
  if (!comp) return;
  chatHistoryByComp.delete(comp);
  renderChatLog(comp);
});

document.addEventListener('visibilitychange', () => {
  if (!document.hidden) stageDirty = true;
});

el('stat-queue-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[1]));
el('stat-works-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[2]));
el('stat-sessions-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[0]));
el('stat-holds-card').addEventListener('click', async () => {
  try { await navigator.clipboard.writeText('cpt hold list'); } catch { /* ignore */ }
  appendChat('sys', 'cpt hold list');
});

boot();
});

el('pack-select').addEventListener('change', async (e) => {
  stopAudio();
  try {
    const res = await api('POST', '/api/pack', { pack_id: e.target.value });
    applyInfo(res.info);
    await loadAssets(res.info.asset_keys || []);
    renderStateSnapshot(res.state);
    if (res.event) driver.accept(res.event, performance.now());
  } catch (err) {
    appendChat('sys', err.message);
  }
});

el('pack-reload-btn').addEventListener('click', async () => {
  const btn = el('pack-reload-btn');
  if (btn.disabled) return;
  stopAudio();
  btn.disabled = true;
  try {
    const res = await api('POST', '/api/packs/reload', {});
    applyInfo(res.info);
    await loadAssets(res.info.asset_keys || []);
    renderStateSnapshot(res.state);
    if (res.event) driver.accept(res.event, performance.now());
  } catch (err) {
    appendChat('sys', err.message);
  } finally {
    btn.disabled = false;
  }
});

el('comp-select').addEventListener('change', async (e) => {
  stopAudio();
  const prevPack = currentInfo?.active_pack;
  const prevComp = currentInfo?.compartment;
  try {
    const res = await api('POST', '/api/compartment', { compartment: e.target.value });
    if (res.info) {
      applyInfo(res.info);
      if (res.info.active_pack !== prevPack) {
        await loadAssets(res.info.asset_keys || []);
      }
    }
    renderStateSnapshot(res.state);
    if (res.event) driver.accept(res.event, performance.now());
  } catch (err) {
    appendChat('sys', err.message);
    if (prevComp) e.target.value = prevComp;
  }
});

el('mute-btn').addEventListener('click', () => {
  audioMuted = !audioMuted;
  writePref('cpt-companion-muted', audioMuted ? '1' : '0');
  if (audioMuted) stopAudio();
  applyLocale();
});

el('locale-btn').addEventListener('click', async () => {
  const prevLocale = locale;
  const nextLocale = locale === 'ja' ? 'en' : 'ja';
  try {
    const st = await api('POST', '/api/locale', { locale: nextLocale });
    locale = nextLocale;
    if (currentInfo) applyInfo(currentInfo);
    renderStateSnapshot(st);
  } catch (err) {
    locale = prevLocale;
    appendChat('sys', err.message);
  }
});

el('theme-btn').addEventListener('click', () => {
  const cur = document.documentElement.getAttribute('data-theme');
  const next = cur === 'dark' ? 'light' : 'dark';
  document.documentElement.setAttribute('data-theme', next);
  writePref('cpt-companion-theme', next);
});

el('demo-speak-btn').addEventListener('click', async () => {
  const btn = el('demo-speak-btn');
  if (btn.disabled) return;
  btn.disabled = true;
  try {
    const res = await api('POST', '/api/demo-speak', {});
    await playWavAndSync(decodeBase64(res.wav_base64), res.events);
  } catch (err) {
    appendChat('sys', err.message);
  } finally {
    btn.disabled = false;
  }
});

el('wav-file').addEventListener('change', async (e) => {
  const f = e.target.files?.[0];
  if (!f) return;
  try {
    if (f.size > MAX_CLIENT_WAV_BYTES) {
      throw new Error(STR[locale].wavTooLarge);
    }
    const bytes = new Uint8Array(await f.arrayBuffer());
    const res = await api('POST', '/api/lipsync-wav', bytes, 'audio/wav');
    await playWavAndSync(bytes, res.events);
  } catch (err) {
    appendChat('sys', err.message);
  } finally {
    e.target.value = '';
  }
});

el('interrupt-btn').addEventListener('click', async () => {
  stopAudio();
  try {
    const ev = await api('POST', '/api/interrupt', {});
    driver.accept(ev, performance.now());
  } catch (err) {
    appendChat('sys', err.message);
  }
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    el('interrupt-btn').click();
    return;
  }
  if (e.key.toLowerCase() === 'i' && !['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)) {
    el('interrupt-btn').click();
  }
});

async function submitChatText(rawText) {
  const input = el('chat-input');
  const text = String(rawText || '').trim();
  if (!text || sayInFlight || isHeld) return;
  const targetComp = currentCompartment || currentInfo?.compartment || '_default';
  sayInFlight = true;
  syncInteractionAvailability();
  appendChat('user', text, null, targetComp);
  try {
    const res = await api('POST', '/api/say', { text });
    const wavBytes = res.wav_base64 ? decodeBase64(res.wav_base64) : null;
    if (res.reply) appendChat('bot', res.reply, wavBytes, targetComp);
    if (res.tts_warning) appendChat('sys', res.tts_warning, null, targetComp);
    if (currentCompartment === targetComp) {
      if (wavBytes && res.events) {
        await playWavAndSync(wavBytes, res.events);
      } else if (res.events) {
        const baseMs = performance.now();
        for (const ev of res.events) driver.accept(ev, baseMs);
      }
    }
  } catch (err) {
    appendChat('sys', err.message, null, targetComp);
  } finally {
    sayInFlight = false;
    syncInteractionAvailability();
    if (!isHeld) input.focus();
  }
}

el('chat-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const input = el('chat-input');
  const text = input.value.trim();
  if (!text || sayInFlight || isHeld) return;
  input.value = '';
  await submitChatText(text);
});

el('chat-clear-btn').addEventListener('click', () => {
  const comp = currentCompartment || currentInfo?.compartment;
  if (!comp) return;
  chatHistoryByComp.delete(comp);
  renderChatLog(comp);
});

document.addEventListener('visibilitychange', () => {
  if (!document.hidden) stageDirty = true;
});

el('stat-queue-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[1]));
el('stat-works-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[2]));
el('stat-sessions-card').addEventListener('click', () => submitChatText(STR[locale].quickPrompts[0]));
el('stat-holds-card').addEventListener('click', async () => {
  try { await navigator.clipboard.writeText('cpt hold list'); } catch { /* ignore */ }
  appendChat('sys', 'cpt hold list');
});

boot();
