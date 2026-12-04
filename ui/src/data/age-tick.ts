// One shared visibility-aware 30s clock for all mounted widgets, rails, summary cards,
// titlebar collection age, and mini-window reset clocks. Pauses automatically while hidden.
const AGE_MS = 30000;
let ageTick = 0;
let ageTimer: ReturnType<typeof setInterval> | null = null;
const ageListeners = new Set<() => void>();

const emitAgeTick = () => {
  ageTick++;
  for (const listener of ageListeners) listener();
};

const syncAgeTimer = () => {
  if (!ageListeners.size || document.hidden) {
    if (ageTimer !== null) {
      clearInterval(ageTimer);
      ageTimer = null;
    }
  } else if (ageTimer === null) {
    ageTimer = setInterval(emitAgeTick, AGE_MS);
  }
};

const onVisibilityChange = () => {
  syncAgeTimer();
  if (!document.hidden && ageListeners.size) emitAgeTick();
};

export function subscribeAgeTick(listener: () => void) {
  if (!ageListeners.size) document.addEventListener("visibilitychange", onVisibilityChange);
  ageListeners.add(listener);
  syncAgeTimer();
  return () => {
    ageListeners.delete(listener);
    syncAgeTimer();
    if (!ageListeners.size) document.removeEventListener("visibilitychange", onVisibilityChange);
  };
}

export function getAgeTick() {
  return ageTick;
}
