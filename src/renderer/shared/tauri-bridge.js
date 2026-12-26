// Tauri bridge: defines window.popupApi with Tauri's invoke. Under Electron the
// preload has already defined it, so this file does nothing there.
(function () {
  const tauri = window.__TAURI__;
  if (!tauri || window.popupApi) return;
  const { invoke } = tauri.core;
  const report = (name) => (err) => console.error(`[tauri-bridge] ${name} failed:`, err);

  window.popupApi = {
    // The popup pulls its data once loaded, so it can't miss an early event.
    onStreamData: (callback) => invoke('popup_ready').then(callback).catch(report('popup_ready')),
    sendClickStream: (videoId, type) =>
      invoke('click_popup', { videoId: videoId ?? null, kind: type ?? null }).catch(report('click_popup')),
    sendClosePopup: () => invoke('close_popup').catch(report('close_popup')),
  };
})();
