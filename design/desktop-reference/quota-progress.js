'use strict';
// Presentation only: aria and the quota contract always expose the confirmed value.
(() => {
  const bars = new Map();
  // Keep smooth rounded pill ends while filling; thick solid bars use --radius-s.
  const clip = (value, solid) => 'inset(0 ' + (100 - value) + '% 0 0 round ' + (solid ? 'var(--radius-s)' : '999px') + ')';
  function settle(bar, state) {
    state.animation?.cancel(); state.animation = null;
    state.value = state.target; state.layer.style.clipPath = clip(state.target ?? 0, state.solid);
    bar.removeAttribute('data-progress-moving');
  }
  function move(bar, state, from) {
    const current = state.animation ? getComputedStyle(state.layer).clipPath : clip(from, state.solid);
    state.animation?.cancel(); state.layer.style.clipPath = clip(state.target, state.solid);
    if (window.uiMotion.mode !== 'full' || document.hidden || from === state.target) { settle(bar, state); return; }
    // A gentle accelerating/decelerating fill. Retarget from the live clip, never zero.
    const animation = state.layer.animate([{ clipPath: current }, { clipPath: clip(state.target, state.solid) }], { duration: 820, easing: 'cubic-bezier(.42,0,.2,1)' });
    state.animation = animation; state.value = state.target; state.lastAnimatedAt = Date.now(); bar.setAttribute('data-progress-moving', '');
    animation.finished.then(() => { if (state.animation === animation) settle(bar, state); }).catch(() => {});
  }
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      const state = bars.get(entry.target);
      if (!state) continue;
      if (!entry.isIntersecting) { state.visible = false; settle(entry.target, state); continue; }
      if (state.visible) continue;
      state.visible = true;
      // Keep settled bars painted at their confirmed value when scrolling into view
      // instead of resetting already-populated bars to 0%.
      if (!state.animation) settle(entry.target, state);
    }
  }, { threshold: .5 });
  function set(bar, value) {
    if (!bar) return;
    for (const [old, state] of bars) if (!old.isConnected) { state.animation?.cancel(); observer.unobserve(old); bars.delete(old); }
    const target = Number.isFinite(value) ? Math.max(0, Math.min(100, value)) : null;
    let state = bars.get(bar);
    if (!state) { state = { layer: bar.querySelector('.quota-fill'), solid: bar.classList.contains('is-solid'), target, value: target, entered: false, visible: false, lastAnimatedAt: 0, animation: null }; bars.set(bar, state); observer.observe(bar); settle(bar, state); }
    else if (state.target !== target) { const from = state.value; state.target = target; if (target === null || !bar.getClientRects().length) settle(bar, state); else { state.entered = true; move(bar, state, from ?? 0); } }
    else if (!state.animation) state.layer.style.clipPath = clip(target ?? 0, state.solid);
  }
  function settleAll() { for (const [bar, state] of bars) settle(bar, state); }
  function release(node) { for (const [bar, state] of bars) if (node === bar || node.contains?.(bar)) { state.animation?.cancel(); observer.unobserve(bar); bars.delete(bar); } }
  window.addEventListener('ui-motion-change', settleAll);
  document.addEventListener('visibilitychange', () => { if (document.hidden) settleAll(); });
  window.addEventListener('pagehide', () => { settleAll(); observer.disconnect(); bars.clear(); });
  window.quotaProgress = Object.freeze({ set, release });
})();
