(async () => {
  function showToast(message) {
    const existing = document.getElementById('kodesk-pip-toast');
    if (existing) existing.remove();

    const el = document.createElement('div');
    el.id = 'kodesk-pip-toast';
    el.textContent = message;
    Object.assign(el.style, {
      position: 'fixed',
      top: '18px',
      right: '18px',
      zIndex: '2147483647',
      padding: '8px 14px',
      borderRadius: '10px',
      background: 'rgba(24, 24, 28, 0.88)',
      color: '#f5f5f7',
      border: '0.5px solid rgba(255, 255, 255, 0.18)',
      boxShadow: '0 10px 28px rgba(0, 0, 0, 0.38)',
      backdropFilter: 'blur(18px)',
      fontFamily: '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif',
      fontSize: '12px',
      fontWeight: '500',
      pointerEvents: 'none',
      transition: 'opacity 180ms ease',
    });
    document.body.appendChild(el);
    setTimeout(() => {
      el.style.opacity = '0';
      setTimeout(() => el.remove(), 200);
    }, 2200);
  }

  function collectVideos(root = document, out = []) {
    const list = root.querySelectorAll('video');
    for (const v of list) out.push(v);

    const all = root.querySelectorAll('*');
    for (const node of all) {
      if (node.shadowRoot) {
        collectVideos(node.shadowRoot, out);
      }
    }
    return out;
  }

  try {
    if (document.pictureInPictureElement) {
      await document.exitPictureInPicture();
      return;
    }

    const videos = collectVideos()
      .filter((v) => v.readyState >= 2)
      .map((v) => {
        const rect = v.getBoundingClientRect();
        const area = Math.max(0, rect.width) * Math.max(0, rect.height);
        const playingBoost = !v.paused && !v.ended ? 1_000_000_000 : 0;
        return { v, score: playingBoost + area };
      })
      .sort((a, b) => b.score - a.score);

    if (!videos.length) {
      showToast('KoDesk: No ready video found on this page');
      return;
    }

    const target = videos[0].v;
    if (target.hasAttribute('disablePictureInPicture')) {
      target.removeAttribute('disablePictureInPicture');
    }
    target.disablePictureInPicture = false;

    await target.requestPictureInPicture();
  } catch (err) {
    showToast(`KoDesk PiP unavailable: ${err && err.message ? err.message : err}`);
  }
})();
