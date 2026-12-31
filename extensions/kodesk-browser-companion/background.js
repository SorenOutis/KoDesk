async function togglePipInTab(tabId) {
  if (!tabId) return;
  try {
    await chrome.scripting.executeScript({
      target: { tabId },
      files: ['pip.js'],
    });
  } catch (err) {
    console.warn('KoDesk Browser Companion cannot inject into this page:', err);
  }
}

chrome.action.onClicked.addListener((tab) => {
  togglePipInTab(tab.id);
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== 'toggle-video-pip') return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab && tab.id) {
    await togglePipInTab(tab.id);
  }
});
