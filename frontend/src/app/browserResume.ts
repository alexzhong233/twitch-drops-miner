export function onBrowserResume(resume: (restored: boolean) => void): () => void {
  let frame: number | undefined;
  let fromCache = false;
  const schedule = () => {
    if (document.visibilityState !== 'visible' || frame !== undefined) return;
    frame = requestAnimationFrame(() => {
      frame = undefined;
      if (document.visibilityState !== 'visible') return;
      resume(fromCache);
      fromCache = false;
    });
  };
  const restored = (event: PageTransitionEvent) => {
    if (!event.persisted) return;
    fromCache = true;
    schedule();
  };
  document.addEventListener('visibilitychange', schedule);
  window.addEventListener('pageshow', restored);
  return () => {
    if (frame !== undefined) cancelAnimationFrame(frame);
    document.removeEventListener('visibilitychange', schedule);
    window.removeEventListener('pageshow', restored);
  };
}
