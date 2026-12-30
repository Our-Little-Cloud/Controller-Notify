// Tauri bridge: defines window.api, window.popupApi and window.batteryApi on top of Tauri's invoke
// and events. Without window.__TAURI__ (a page opened outside the app) it does nothing.
(function () {
  const tauri = window.__TAURI__;
  if (!tauri) return;
  const { invoke } = tauri.core;
  const { listen } = tauri.event;
  const report = (name) => (err) => console.error(`[tauri-bridge] ${name} failed:`, err);

  // For commands nobody awaits: log the rejection here or it is lost.
  const send = (command, args) => {
    (args ? invoke(command, args) : invoke(command)).catch(report(command));
  };
  const sendClickStream = (videoId, kind) =>
    send('click_popup', { videoId: videoId ?? null, kind: kind ?? null });
  const sendClosePopup = () => send('close_popup');
  const subscribe = (event, handler) => {
    listen(event, handler).catch(report(`listen ${event}`));
  };

  if (!window.popupApi) {
    window.popupApi = {
      // The popup pulls its data once loaded, so it can't miss an early event.
      onStreamData: (callback) => {
        invoke('popup_ready').then(callback).catch(report('popup_ready'));
        // A newer song for an open song popup arrives in place.
        subscribe('popup-update', (e) => callback(e.payload));
      },
      sendClickStream,
      sendClosePopup,
      // Tauri only, like the music methods of window.api.
      musicControl: (action) => send('music_control', { action }),
    };
  }

  window.batteryApi = {
    // Like the popup: pull once loaded, then follow the updates.
    onLevels: (callback) => {
      invoke('battery_ready').then(callback).catch(report('battery_ready'));
      subscribe('battery-update', (e) => callback(e.payload));
    },
  };

  if (window.api) return;

  // Each returns the invoke promise as is, so rejections reach the caller.
  const request = (command) => () => invoke(command);
  const requestWith = (command, argName) => (value) => invoke(command, { [argName]: value });
  const on = (event) => (callback) => subscribe(event, (e) => callback(e.payload));

  window.api = {
    getSettings: request('get_settings'),
    saveSettings: requestWith('save_settings', 'settings'),
    closeSettings: () => send('close_settings'),
    minimizeSettings: () => send('minimize_settings'),
    sendClickStream,
    sendClosePopup,
    getHistory: request('get_history'),
    clearHistory: request('clear_history'),
    deleteHistoryItem: requestWith('delete_history_item', 'item'),
    markHistoryClicked: requestWith('mark_history_clicked', 'videoId'),
    getLiveStatus: request('get_live_status'),
    checkLiveNow: request('check_live_now'),
    openStreamUrl: (videoId) => send('open_stream_url', { videoId }),
    openExternalUrl: (url) => send('open_external_url', { url }),
    getChannels: request('get_channels'),
    addChannel: requestWith('add_channel', 'channelInput'),
    removeChannel: requestWith('remove_channel', 'channelId'),
    toggleChannel: requestWith('toggle_channel', 'params'),
    toggleChannelVideos: requestWith('toggle_channel_videos', 'params'),
    importSubscriptionsCsv: requestWith('import_subscriptions_csv', 'csvContent'),
    testNotification: requestWith('test_notification', 'params'),
    getFootballState: request('get_football_state'),
    getFootballSchedule: request('get_football_schedule'),
    searchFootballTeams: requestWith('search_football_teams', 'params'),
    addFavoriteTeam: requestWith('add_favorite_team', 'team'),
    removeFavoriteTeam: requestWith('remove_favorite_team', 'teamId'),
    togglePinFixture: requestWith('toggle_pin_fixture', 'fixture'),
    setFootballLeagues: requestWith('set_football_leagues', 'leagues'),
    setFootballEnabled: requestWith('set_football_enabled', 'enabled'),
    checkFootballNow: request('check_football_now'),
    testFootballNotification: request('test_football_notification'),
    musicNow: request('music_now'),
    musicControl: requestWith('music_control', 'action'),
    getNewVideos: request('get_new_videos'),
    markNewVideosSeen: request('mark_new_videos_seen'),
    clearNewVideos: request('clear_new_videos'),
    onNewVideosUpdated: on('new-videos-updated'),
    onMusicTrack: on('music-track'),
    onStreamData: on('stream-data'),
    onClosePopup: (callback) => subscribe('close-popup', () => callback()),
    onNotificationSettingChanged: on('notification-setting-changed'),
    onLiveStatusUpdated: on('live-status-updated'),
    onFootballStatusUpdated: on('football-status-updated'),
    onSelectTab: on('select-tab'),
  };
})();
