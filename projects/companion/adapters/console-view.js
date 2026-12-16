// Custom view script for `cpt-console` (`[[view]]` type = "companion").
// Uses only `CptConsole.h` / `CptConsole.kb` (no innerHTML, CSP `script-src 'self'` compliant).
if (typeof window !== 'undefined' && window.CptConsole && typeof window.CptConsole.registerView === 'function') {
  window.CptConsole.registerView('companion', (el, view) => {
    const { h, kb } = window.CptConsole;
    const toneMap = { held: 'danger', alert: 'danger', needs_person: 'warning', speaking: 'info', thinking: 'info' };
    const tone = toneMap[view.phase] || 'neutral';
    const wrap = h('div', { class: 'companion-console-view' });
    const header = h(
      'div',
      { style: 'display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin-bottom:10px;' },
      kb('ui:badge', { label: view.badge_text || 'AI Guide', tone }),
      view.kind === 'human-copy' ? kb('ui:badge', { label: 'human-copy', tone: 'warning' }) : '',
      kb('ui:status-pill', { status: view.phase || 'idle', domain: 'companion' }),
      view.compartment ? kb('ui:text', { variant: 'mono', text: view.compartment }) : ''
    );
    const callout = kb('ui:callout', {
      tone,
      title: view.display_name || 'Companion',
      body: view.caption || '',
    });
    wrap.append(header, callout);
    if (view.counts && typeof view.counts === 'object') {
      const countsLine = `queue: ${view.counts.queue ?? 0} | reviews: ${view.counts.delivered_works ?? 0} | holds: ${view.counts.holds ?? 0} | sessions: ${view.counts.running_sessions ?? 0}`;
      wrap.append(h('div', { style: 'margin-top:8px;' }, kb('ui:text', { variant: 'muted', text: countsLine })));
    }
    if (Array.isArray(view.actions) && view.actions.length > 0) {
      const list = h('div', { style: 'margin-top:8px;display:flex;flex-direction:column;gap:4px;' });
      for (const act of view.actions) {
        const text = act.hint ? `${act.label} — ${act.hint}` : act.label;
        list.append(kb('ui:text', { variant: 'caption', text }));
      }
      wrap.append(list);
    }
    el.append(wrap);
  });
}
