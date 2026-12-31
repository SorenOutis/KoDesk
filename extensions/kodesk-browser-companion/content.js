(() => {
  let activeVideo = null;

  function unlockVideo(video) {
    if (!(video instanceof HTMLVideoElement)) return;
    if (video.hasAttribute('disablePictureInPicture')) {
      video.removeAttribute('disablePictureInPicture');
    }
    video.disablePictureInPicture = false;
  }

  function registerAutoPipHandler() {
    if (!('mediaSession' in navigator) || !navigator.mediaSession.setActionHandler) {
      return;
    }
    try {
      navigator.mediaSession.setActionHandler('enterpictureinpicture', async () => {
        const candidate =
          activeVideo && activeVideo.isConnected && activeVideo.readyState >= 2
            ? activeVideo
            : Array.from(document.querySelectorAll('video')).find(
                (v) => v.readyState >= 2 && !v.paused && !v.ended,
              );
        if (!candidate) return;
        unlockVideo(candidate);
        try {
          if (!document.pictureInPictureElement) {
            await candidate.requestPictureInPicture();
          }
        } catch {
          // Browser policy may restrict auto-PiP without site permission.
        }
      });
    } catch {
      // Unsupported action handler in older browsers.
    }
  }

  document.addEventListener(
    'play',
    (event) => {
      const target = event.target;
      if (target instanceof HTMLVideoElement) {
        unlockVideo(target);
        activeVideo = target;
        registerAutoPipHandler();
      }
    },
    true,
  );

  // Unlock videos already present on page load.
  for (const v of document.querySelectorAll('video')) {
    unlockVideo(v);
    if (!v.paused && !v.ended) {
      activeVideo = v;
    }
  }
  registerAutoPipHandler();
})();
