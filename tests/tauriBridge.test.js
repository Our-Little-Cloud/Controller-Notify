const { describe, it } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = (file) => fs.readFileSync(path.join(__dirname, '..', file), 'utf8');
const bridgeSource = read('src/renderer/shared/tauri-bridge.js');
const settle = () => new Promise((resolve) => setImmediate(resolve));

// [method, command, argument name], from the table in docs/phase2_contract.md
const REQUESTS = [
  ['getSettings', 'get_settings'],
  ['saveSettings', 'save_settings', 'settings'],
  ['testApi', 'test_api', 'params'],
  ['resolveChannelId', 'resolve_channel_id', 'params'],
  ['getHistory', 'get_history'],
  ['clearHistory', 'clear_history'],
  ['deleteHistoryItem', 'delete_history_item', 'item'],
  ['markHistoryClicked', 'mark_history_clicked', 'videoId'],
  ['getLiveStatus', 'get_live_status'],
  ['checkLiveNow', 'check_live_now'],
  ['getChannels', 'get_channels'],
  ['addChannel', 'add_channel', 'channelInput'],
  ['removeChannel', 'remove_channel', 'channelId'],
  ['toggleChannel', 'toggle_channel', 'params'],
  ['importSubscriptionsCsv', 'import_subscriptions_csv', 'csvContent'],
  ['testNotification', 'test_notification', 'params'],
  ['getFootballState', 'get_football_state'],
  ['getFootballSchedule', 'get_football_schedule'],
  ['searchFootballTeams', 'search_football_teams', 'params'],
  ['addFavoriteTeam', 'add_favorite_team', 'team'],
  ['removeFavoriteTeam', 'remove_favorite_team', 'teamId'],
  ['togglePinFixture', 'toggle_pin_fixture', 'fixture'],
  ['setFootballLeagues', 'set_football_leagues', 'leagues'],
  ['setFootballEnabled', 'set_football_enabled', 'enabled'],
  ['checkFootballNow', 'check_football_now'],
  ['testFootballNotification', 'test_football_notification'],
  ['musicNow', 'music_now'],
  ['musicControl', 'music_control', 'action'],
];

// [method, arguments passed in, expected invoke arguments]
const SENDS = [
  ['closeSettings', [], ['close_settings']],
  ['minimizeSettings', [], ['minimize_settings']],
  ['sendClickStream', ['abc', 'live'], ['click_popup', { videoId: 'abc', kind: 'live' }]],
  ['sendClickStream', [], ['click_popup', { videoId: null, kind: null }]],
  ['sendClosePopup', [], ['close_popup']],
  ['openStreamUrl', ['abc'], ['open_stream_url', { videoId: 'abc' }]],
  ['openExternalUrl', ['https://example.com'], ['open_external_url', { url: 'https://example.com' }]],
];

const LISTENERS = [
  ['onStreamData', 'stream-data'],
  ['onClosePopup', 'close-popup'],
  ['onNotificationSettingChanged', 'notification-setting-changed'],
  ['onLiveStatusUpdated', 'live-status-updated'],
  ['onFootballStatusUpdated', 'football-status-updated'],
  ['onSelectTab', 'select-tab'],
  ['onMusicTrack', 'music-track'],
];

// Electron gets no new features, so its preloads lack these.
const TAURI_ONLY = ['musicNow', 'musicControl', 'onMusicTrack'];
const withoutTauriOnly = (keys) => keys.filter((k) => !TAURI_ONLY.includes(k)).sort();

function load({ invoke, listen, window = {}, tauri = true } = {}) {
  const calls = [];
  const listeners = [];
  const errors = [];
  if (tauri) {
    window.__TAURI__ = {
      core: {
        invoke: (...args) => {
          // Spread into this realm so deepEqual can compare the vm's objects.
          calls.push(args.map((a) => (typeof a === 'object' ? { ...a } : a)));
          return invoke ? invoke(...args) : Promise.resolve();
        },
      },
      event: {
        listen: (event, handler) => {
          listeners.push({ event, handler });
          return listen ? listen() : Promise.resolve(() => {});
        },
      },
    };
  }
  vm.runInNewContext(bridgeSource, { window, console: { error: (...args) => errors.push(args) } });
  return { window, calls, listeners, errors };
}

function preloadKeys(file) {
  let keys;
  const electron = {
    contextBridge: { exposeInMainWorld: (_name, api) => { keys = Object.keys(api); } },
    ipcRenderer: {},
  };
  vm.runInNewContext(read(file), { require: () => electron });
  return keys.sort();
}

describe('tauri-bridge', () => {
  it('exposes the same methods as the Electron preloads', () => {
    const { window } = load();
    assert.equal(Object.keys(window.api).length, 41);
    assert.deepEqual(withoutTauriOnly(Object.keys(window.api)), preloadKeys('src/main/preload.js'));
    assert.deepEqual(withoutTauriOnly(Object.keys(window.popupApi)), preloadKeys('src/main/preload-popup.js'));
  });

  it('covers every window.api method in the tables below', () => {
    const covered = new Set([...REQUESTS, ...SENDS, ...LISTENERS].map(([method]) => method));
    assert.deepEqual([...covered].sort(), Object.keys(load().window.api).sort());
  });

  for (const [method, command, argName] of REQUESTS) {
    it(`${method} invokes ${command} and passes the result and rejection through`, async () => {
      const result = Promise.resolve({ success: true });
      const ok = load({ invoke: () => result });
      const value = { id: 1 };
      assert.equal(ok.window.api[method](value), result);
      assert.equal(ok.calls.length, 1);
      assert.equal(ok.calls[0][0], command);
      if (argName) assert.deepEqual(ok.calls[0][1], { [argName]: value });
      else assert.equal(ok.calls[0].length, 1);

      const failure = new Error('boom');
      const bad = load({ invoke: () => Promise.reject(failure) });
      await assert.rejects(bad.window.api[method](value), (err) => err === failure);
    });
  }

  for (const [method, input, expected] of SENDS) {
    it(`${method}(${input.join(', ')}) sends ${expected[0]} and logs a rejection`, async () => {
      const { window, calls, errors } = load({ invoke: () => Promise.reject(new Error('boom')) });
      assert.equal(window.api[method](...input), undefined);
      await settle();
      assert.deepEqual(calls, [expected]);
      assert.equal(errors.length, 1);
      assert.match(errors[0][0], new RegExp(expected[0]));
    });
  }

  for (const [method, event] of LISTENERS) {
    it(`${method} listens to ${event} and forwards the payload`, () => {
      const { window, listeners } = load();
      const received = [];
      window.api[method]((...args) => received.push(args));
      assert.deepEqual(listeners.map((l) => l.event), [event]);
      listeners[0].handler({ event, payload: 'data' });
      assert.deepEqual(received, [method === 'onClosePopup' ? [] : ['data']]);
    });
  }

  it('logs a failed listen', async () => {
    const { window, errors } = load({ listen: () => Promise.reject(new Error('denied')) });
    window.api.onSelectTab(() => {});
    await settle();
    assert.equal(errors.length, 1);
  });

  it('popupApi.onStreamData pulls the data with popup_ready', async () => {
    const data = { title: 'Live' };
    const { window, calls } = load({ invoke: () => Promise.resolve(data) });
    let received;
    window.popupApi.onStreamData((value) => { received = value; });
    await settle();
    assert.deepEqual(calls, [['popup_ready']]);
    assert.equal(received, data);
  });

  it('popupApi.onStreamData takes in-place updates and musicControl sends music_control', async () => {
    const { window, calls, listeners } = load();
    const received = [];
    window.popupApi.onStreamData((value) => received.push(value));
    window.popupApi.musicControl('next');
    await settle();
    assert.deepEqual(listeners.map((l) => l.event), ['popup-update']);
    listeners[0].handler({ payload: { title: 'Next song' } });
    assert.deepEqual(calls, [['popup_ready'], ['music_control', { action: 'next' }]]);
    assert.deepEqual(received.map((v) => v && v.title), [undefined, 'Next song']);
  });

  it('popupApi sends click_popup and close_popup and logs rejections', async () => {
    const { window, calls, errors } = load({ invoke: () => Promise.reject(new Error('boom')) });
    window.popupApi.sendClickStream('abc', 'football');
    window.popupApi.sendClosePopup();
    window.popupApi.onStreamData(() => assert.fail('no data on failure'));
    await settle();
    assert.deepEqual(calls, [
      ['click_popup', { videoId: 'abc', kind: 'football' }],
      ['close_popup'],
      ['popup_ready'],
    ]);
    assert.equal(errors.length, 3);
  });

  it('defines nothing without __TAURI__', () => {
    const { window } = load({ tauri: false });
    assert.deepEqual(Object.keys(window), []);
  });

  it('does not overwrite an existing api or popupApi', () => {
    const api = {};
    const popupApi = {};
    const both = load({ window: { api, popupApi } });
    assert.equal(both.window.api, api);
    assert.equal(both.window.popupApi, popupApi);

    const onlyPopup = load({ window: { popupApi } });
    assert.equal(onlyPopup.window.popupApi, popupApi);
    assert.equal(typeof onlyPopup.window.api.getSettings, 'function');
  });
});
