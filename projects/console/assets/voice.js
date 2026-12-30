// cpt console: push to talk. Recording happens only while the button (or the key) is
// held. The page turns what it heard into a 16 kHz mono WAV, sends it to its own console
// (POST /api/voice), which runs the person's registered transcription program and keeps
// no audio; the text goes into the field the person was in, and is never sent by itself.
// No browser speech service is used: the audio never leaves this machine but for the
// program the person registered.

const W = {
  ja: { hold: "押している間だけ録音します（離すと文字にします）", listening: "聞いています…", working: "文字にしています…", empty: "聞き取れませんでした", denied: "マイクを使えません", heard: "聞き取った指示", insert: "入れる", tooLong: "60 秒までです", choose: "先にコンパートメントを選んでください（だれに聞かせてよいかは、コンパートメントごとに決まっています）" },
  en: { hold: "Records only while held (released, it becomes text)", listening: "Listening…", working: "Transcribing…", empty: "Nothing was heard", denied: "The microphone is not available", heard: "What was heard", insert: "Insert", tooLong: "At most 60 seconds", choose: "Choose a compartment first: who may hear it is decided for each" },
};
const RATE = 16000;
const MAX_MS = 60000;

// The text field the person was last in: the text goes there.
let lastField = null;
document.addEventListener("focusin", (e) => { if (e.target.matches("input[type=text], input:not([type]), input[type=search], textarea")) lastField = e.target; });

export function voiceButton(E) {
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  const b = E.h("button", { class: "icon mic", type: "button", "aria-label": L.hold, title: L.hold, "aria-pressed": "false" }, "🎙");
  let rec = null, where = null;
  const start = async (e) => {
    e.preventDefault();
    if (rec) return;
    // What is said is for the compartment shown when it began, wherever the page goes meanwhile.
    where = E.S.compartment || null;
    if (E.S.desc.voice_by_compartment && !where) return E.toast(L.choose, "bad");
    rec = await record(L, E).catch((err) => { E.toast(`${L.denied}: ${err.message}`, "bad"); return null; });
    if (rec) { b.setAttribute("aria-pressed", "true"); b.classList.add("on"); }
  };
  const stop = async () => {
    if (!rec) return;
    const r = rec; rec = null;
    b.setAttribute("aria-pressed", "false"); b.classList.remove("on");
    const target = lastField, c = where;
    const wav = await r.stop();
    if (!wav) return;
    const tip = E.h("div", { class: "toast", "data-tone": "info", role: "status", text: L.working });
    E.$("toasts").append(tip);
    try {
      const x = await fetch(`/api/voice${c ? `?compartment=${encodeURIComponent(c)}` : ""}`, { method: "POST", headers: { "Content-Type": "audio/wav", "X-Cpt-Console": E.key() }, body: wav });
      const v = await x.json();
      if (!x.ok) throw new Error(v.error || x.statusText);
      const text = String(v.text || "").trim();
      if (!text) return E.toast(L.empty, "bad");
      if (target && document.contains(target) && !target.disabled) return put(target, text);
      // No field: show it, to copy or put where it goes.
      const ta = E.field("ui:textarea", { label: L.heard, value: text, rows: 4 });
      const ok = await E.modalStack(L.heard, ta.el, () => ta.input?.value ?? text);
      if (ok) { try { await navigator.clipboard.writeText(ok); } catch { /* shown already */ } }
    } catch (err) { E.toast(err.message, "bad"); } finally { tip.remove(); }
  };
  b.addEventListener("pointerdown", start);
  for (const ev of ["pointerup", "pointerleave", "pointercancel"]) b.addEventListener(ev, stop);
  b.addEventListener("keydown", (e) => { if ((e.key === " " || e.key === "Enter") && !e.repeat) start(e); });
  b.addEventListener("keyup", (e) => { if (e.key === " " || e.key === "Enter") stop(); });
  return { el: b, start, stop };
}

function put(el, text) {
  const s = el.selectionStart ?? el.value.length, t = el.selectionEnd ?? el.value.length;
  const sep = s > 0 && !/\s$/.test(el.value.slice(0, s)) ? " " : "";
  el.value = el.value.slice(0, s) + sep + text + el.value.slice(t);
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.focus();
}

async function record(L, E) {
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
  const mr = new MediaRecorder(stream);
  const parts = [];
  mr.ondataavailable = (e) => { if (e.data.size) parts.push(e.data); };
  const began = Date.now();
  const limit = setTimeout(() => { if (mr.state === "recording") { E.toast(L.tooLong); mr.stop(); } }, MAX_MS);
  mr.start();
  return {
    stop: () => new Promise((resolve) => {
      clearTimeout(limit);
      const done = async () => {
        stream.getTracks().forEach((t) => t.stop());
        if (Date.now() - began < 300 || !parts.length) return resolve(null);
        try { resolve(await toWav(new Blob(parts, { type: mr.mimeType }))); } catch (e) { E.toast(e.message, "bad"); resolve(null); }
      };
      if (mr.state === "inactive") done(); else { mr.onstop = done; mr.stop(); }
    }),
  };
}

// Whatever the browser recorded, as 16 kHz mono PCM16 in a WAV.
async function toWav(blob) {
  const buf = await blob.arrayBuffer();
  const ctx = new AudioContext();
  let audio;
  try { audio = await ctx.decodeAudioData(buf); } finally { ctx.close(); }
  const secs = Math.min(audio.duration, MAX_MS / 1000);
  const off = new OfflineAudioContext(1, Math.max(1, Math.ceil(secs * RATE)), RATE);
  const src = off.createBufferSource();
  src.buffer = audio; src.connect(off.destination); src.start();
  const pcm = (await off.startRendering()).getChannelData(0);
  const out = new DataView(new ArrayBuffer(44 + pcm.length * 2));
  const str = (o, s) => [...s].forEach((c, i) => out.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF"); out.setUint32(4, 36 + pcm.length * 2, true); str(8, "WAVE");
  str(12, "fmt "); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
  out.setUint32(24, RATE, true); out.setUint32(28, RATE * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true);
  str(36, "data"); out.setUint32(40, pcm.length * 2, true);
  for (let i = 0; i < pcm.length; i++) out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, pcm[i])) * 0x7fff, true);
  return new Blob([out.buffer], { type: "audio/wav" });
}
