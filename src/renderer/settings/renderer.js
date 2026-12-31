const themePicker = document.getElementById('themePicker');
const popupCornerSelect = document.getElementById('popupCorner');
const autoHideDurationInput = document.getElementById('autoHideDuration');
const controllerImageInput = document.getElementById('controllerImage');
const showNotificationsCheckbox = document.getElementById('showNotifications');
const openInBrowserCheckbox = document.getElementById('openInBrowser');
const launchAtStartupCheckbox = document.getElementById('launchAtStartup');
const footballEnabledCheckbox = document.getElementById('footballEnabled');
const closeBtn = document.getElementById('closeBtn');
const minimizeBtn = document.getElementById('minimizeBtn');
const saveStatus = document.getElementById('saveStatus');
const buddyMotionSelect = document.getElementById('buddyMotion');
const footballPopupInputs = {
  reminder: document.getElementById('fbPopupReminder'),
  kickoff: document.getElementById('fbPopupKickoff'),
  goal: document.getElementById('fbPopupGoal'),
  fulltime: document.getElementById('fbPopupFulltime'),
};

const tabBtns = document.querySelectorAll('.tab-btn');
const tabPanels = document.querySelectorAll('.tab-panel');
const historyList = document.getElementById('historyList');
const clearHistoryBtn = document.getElementById('clearHistoryBtn');
const liveStatusContainer = document.getElementById('liveStatusContainer');
const refreshLiveBtn = document.getElementById('refreshLiveBtn');

// Channels tab elements
const addChannelForm = document.getElementById('addChannelForm');
const newChannelInput = document.getElementById('newChannelInput');
const addChannelBtn = document.getElementById('addChannelBtn');
const addChannelResult = document.getElementById('addChannelResult');
const csvDropZone = document.getElementById('csvDropZone');
const csvFileInput = document.getElementById('csvFileInput');
const importResult = document.getElementById('importResult');
const channelsList = document.getElementById('channelsList');
const channelCount = document.getElementById('channelCount');

const icon = (code) => `<span class="icon" aria-hidden="true">&#x${code};</span>`;

let saveStatusTimer = null;

// Every setting saves as soon as it changes; the header says how it went.
async function save(patch) {
  clearTimeout(saveStatusTimer);
  try {
    await window.api.saveSettings(patch);
    saveStatus.textContent = 'Saved';
    saveStatusTimer = setTimeout(() => { saveStatus.textContent = ''; }, 2000);
  } catch (error) {
    console.error('Failed to save settings:', error);
    saveStatus.textContent = "Couldn't save";
  }
}

function applyTheme(theme) {
  document.getElementById('themeName').textContent = themePicker.querySelector(`[data-card="${theme}"]`)?.title ?? '';
  const currentTheme = theme || 'pink';
  document.documentElement.setAttribute('data-theme', currentTheme);
  localStorage.setItem('appTheme', currentTheme);
}

async function loadSettings() {
  try {
    const settings = await window.api.getSettings();
    
    const themeInput = [...themePicker.querySelectorAll('input')].find(i => i.value === (settings.theme || 'pink'));
    if (themeInput) themeInput.checked = true;
    applyTheme(settings.theme || 'pink');
    buddyMotionSelect.value = ['always', 'off'].includes(settings.buddyMotion) ? settings.buddyMotion : 'windows';
    setBuddyMotion(buddyMotionSelect.value);
    for (const [kind, input] of Object.entries(footballPopupInputs)) input.checked = settings.footballPopups?.[kind] !== false;
    popupCornerSelect.value = settings.popupCorner || 'bottom-right';
    autoHideDurationInput.value = (settings.autoHideDuration || 10000) / 1000;
    controllerImageInput.value = settings.controllerImage || '';
    showNotificationsCheckbox.checked = settings.showNotifications !== false;
    openInBrowserCheckbox.checked = settings.openInBrowser !== false;
    launchAtStartupCheckbox.checked = settings.launchAtStartup || false;
    footballEnabledCheckbox.checked = settings.footballEnabled !== false;
    applyFootballVisibility(settings.footballEnabled !== false);
  } catch (error) {
    console.error('Failed to load settings:', error);
  }
}

document.getElementById('testPopupBtn').addEventListener('click', async () => {
  // Saved first, so the test shows an image typed just now.
  await save({ controllerImage: controllerImageInput.value.trim() });
  window.api.testNotification({
    videoId: '0muHFBSiybw',
    title: 'lofi hip hop radio 📚 - beats to relax/study to',
    channelTitle: 'Lofi Girl',
    thumbnail: 'https://i.ytimg.com/vi/0muHFBSiybw/hqdefault.jpg'
  }).catch((error) => console.error('Failed to test the popup:', error));
});

themePicker.addEventListener('change', (e) => {
  applyTheme(e.target.value);
  save({ theme: e.target.value });
});
buddyMotionSelect.addEventListener('change', () => {
  setBuddyMotion(buddyMotionSelect.value);
  save({ buddyMotion: buddyMotionSelect.value });
});
Object.values(footballPopupInputs).forEach((input) => input.addEventListener('change', () => {
  save({ footballPopups: Object.fromEntries(Object.entries(footballPopupInputs).map(([kind, i]) => [kind, i.checked])) });
}));
// Made-up data: shows the popup even while its switch is off.
document.getElementById('testGoalPopupBtn').addEventListener('click', () => {
  window.api.testNotification({
    type: 'football',
    eventType: 'goal',
    minute: "67'",
    homeName: 'Arsenal',
    awayName: 'Chelsea',
    scoreHome: 2,
    scoreAway: 1,
    competitionCode: 'PL',
  }).catch((error) => console.error('Failed to test the goal popup:', error));
});
popupCornerSelect.addEventListener('change', () => save({ popupCorner: popupCornerSelect.value }));
autoHideDurationInput.addEventListener('change', () => {
  const seconds = Math.min(60, Math.max(5, parseInt(autoHideDurationInput.value, 10) || 10));
  autoHideDurationInput.value = seconds;
  save({ autoHideDuration: seconds * 1000 });
});
controllerImageInput.addEventListener('change', () => save({ controllerImage: controllerImageInput.value.trim() }));
showNotificationsCheckbox.addEventListener('change', () => save({ showNotifications: showNotificationsCheckbox.checked }));
openInBrowserCheckbox.addEventListener('change', () => save({ openInBrowser: openInBrowserCheckbox.checked }));
launchAtStartupCheckbox.addEventListener('change', () => save({ launchAtStartup: launchAtStartupCheckbox.checked }));
footballEnabledCheckbox.addEventListener('change', async () => {
  const enabled = footballEnabledCheckbox.checked;
  applyFootballVisibility(enabled);
  // Its own command also updates the tray.
  try {
    await window.api.setFootballEnabled(enabled);
  } catch (error) {
    console.error('Failed to turn football on or off:', error);
  }
  await save({ footballEnabled: enabled });
});
document.getElementById('settingsForm').addEventListener('submit', (e) => e.preventDefault());

// Listen for notification setting changed from tray menu
if (window.api.onNotificationSettingChanged) {
  window.api.onNotificationSettingChanged((checked) => {
    showNotificationsCheckbox.checked = checked;
  });
}

// Listen for live status broadcast
if (window.api.onLiveStatusUpdated) {
  window.api.onLiveStatusUpdated((statusData) => {
    renderLiveStatus(statusData);
    loadChannels();
  });
}

// -------------------------------------------------------------
// -------------------------------------------------------------
// CHANNELS TAB LOGIC & SEARCH/FILTER
// -------------------------------------------------------------

let allChannels = [];
let searchQuery = '';
let activeFilter = 'all';

const channelSearchInput = document.getElementById('channelSearchInput');
const clearSearchBtn = document.getElementById('clearSearchBtn');
const filterPills = document.querySelectorAll('.filter-pill');
const filterStatusText = document.getElementById('filterStatusText');
const subTabBtns = document.querySelectorAll('.sub-tab-btn');

// Sub-Tab Switching Logic
subTabBtns.forEach(btn => {
  btn.addEventListener('click', () => {
    const targetSubtab = btn.dataset.subtab;
    // Only this tab's: Channels and Football each keep their own open sub-tab.
    const tabPanel = btn.closest('.tab-panel');
    tabPanel.querySelectorAll('.sub-tab-btn').forEach(b => {
      b.classList.remove('active');
      b.setAttribute('aria-selected', 'false');
    });
    tabPanel.querySelectorAll('.sub-tab-panel').forEach(p => {
      p.classList.remove('active');
      p.style.display = 'none';
    });

    btn.classList.add('active');
    btn.setAttribute('aria-selected', 'true');
    const targetPanel = document.getElementById(`subtab-${targetSubtab}`);
    if (targetPanel) {
      targetPanel.classList.add('active');
      targetPanel.style.display = 'block';
      if (targetSubtab === 'new-videos') {
        openNewVideos();
      }
      if (targetSubtab === 'add-import') {
        const newChannelInput = document.getElementById('newChannelInput');
        if (newChannelInput) {
          setTimeout(() => newChannelInput.focus(), 50);
        }
      }
    }
  });
});

function switchToMonitoredSubTab() {
  const monitoredBtn = document.querySelector('.sub-tab-btn[data-subtab="monitored"]');
  if (monitoredBtn) {
    monitoredBtn.click();
  }
}

// Search and Filter Listeners
if (channelSearchInput) {
  channelSearchInput.addEventListener('input', (e) => {
    searchQuery = e.target.value.trim();
    if (clearSearchBtn) {
      clearSearchBtn.style.display = searchQuery ? 'block' : 'none';
    }
    filterAndRenderChannels();
  });
}

if (clearSearchBtn) {
  clearSearchBtn.addEventListener('click', () => {
    searchQuery = '';
    channelSearchInput.value = '';
    clearSearchBtn.style.display = 'none';
    filterAndRenderChannels();
  });
}

const refreshChannelsBtn = document.getElementById('refreshChannelsBtn');
if (refreshChannelsBtn) {
  refreshChannelsBtn.addEventListener('click', async () => {
    refreshChannelsBtn.disabled = true;
    refreshChannelsBtn.textContent = 'Checking...';
    try {
      if (window.api && typeof window.api.checkLiveNow === 'function') {
        await window.api.checkLiveNow();
      }
      await loadChannels();
    } catch (err) {
      console.error('Failed to refresh channels status:', err);
    } finally {
      refreshChannelsBtn.disabled = false;
      refreshChannelsBtn.textContent = 'Refresh status';
    }
  });
}

filterPills.forEach(pill => {
  pill.addEventListener('click', () => {
    filterPills.forEach(p => p.classList.remove('active'));
    pill.classList.add('active');
    activeFilter = pill.dataset.filter || 'all';
    filterAndRenderChannels();
  });
});

async function loadChannels() {
  if (!channelsList) return;
  try {
    if (!window.api || typeof window.api.getChannels !== 'function') {
      channelsList.innerHTML = '<div class="channels-empty">Please restart the app to load channels.</div>';
      return;
    }
    allChannels = (await window.api.getChannels()) || [];
    filterAndRenderChannels();
  } catch (error) {
    console.error('Failed to load channels:', error);
    channelsList.innerHTML = `<div class="channels-empty">Error loading channels: ${escapeHtml(error.message)}<br><small>Please restart Controller Notify</small></div>`;
  }
}

function filterAndRenderChannels() {
  if (!channelsList) return;
  if (!allChannels) allChannels = [];

  if (channelCount) {
    channelCount.textContent = allChannels.length;
  }

  const filtered = allChannels.filter(c => {
    // 1. Text Search Filter
    if (searchQuery) {
      const q = searchQuery.toLowerCase();
      const titleMatch = (c.title || '').toLowerCase().includes(q);
      const handleMatch = (c.handle || '').toLowerCase().includes(q);
      const idMatch = (c.id || '').toLowerCase().includes(q);
      const urlMatch = (c.url || '').toLowerCase().includes(q);
      if (!titleMatch && !handleMatch && !idMatch && !urlMatch) {
        return false;
      }
    }

    // 2. Status Filter Pills
    if (activeFilter === 'live') return c.isLive;
    if (activeFilter === 'offline') return !c.isLive;
    if (activeFilter === 'enabled') return c.enabled !== false;
    if (activeFilter === 'muted') return c.enabled === false;
    if (activeFilter === 'videos') return c.videos === true;

    return true; // 'all'
  });

  // Update status summary text
  if (filterStatusText) {
    if (searchQuery || activeFilter !== 'all') {
      filterStatusText.style.display = 'block';
      filterStatusText.textContent = `Showing ${filtered.length} of ${allChannels.length} channel(s)`;
    } else {
      filterStatusText.style.display = 'none';
    }
  }

  renderChannelsList(filtered);
}

function formatChannelUrl(c) {
  if (!c) return 'https://www.youtube.com';
  const url = (c.url || '').trim();
  const handle = (c.handle || '').trim();
  const id = (c.id || '').trim();

  if (url && (url.startsWith('https://') || url.startsWith('http://'))) {
    return url;
  }
  if (url && url.startsWith('@')) {
    return `https://www.youtube.com/${url}`;
  }
  if (url && (url.startsWith('youtube.com') || url.startsWith('www.youtube.com'))) {
    return `https://${url}`;
  }
  if (handle) {
    return `https://www.youtube.com/${handle.startsWith('@') ? handle : '@' + handle}`;
  }
  if (id && id.startsWith('UC') && id.length === 24) {
    return `https://www.youtube.com/channel/${id}`;
  }
  if (id) {
    return `https://www.youtube.com/${id.startsWith('@') ? id : '@' + id}`;
  }
  return 'https://www.youtube.com';
}

function renderChannelsList(channels) {
  if (!channelsList) return;

  if (!allChannels || allChannels.length === 0) {
    channelsList.innerHTML = `
      <div class="channels-empty">
        No channels added yet.<br>
        Add a streamer handle or import a Google Takeout CSV!
      </div>
    `;
    return;
  }

  if (!channels || channels.length === 0) {
    channelsList.innerHTML = `
      <div class="channels-empty">
        No channels match your search or status filter.
      </div>
    `;
    return;
  }

  channelsList.innerHTML = channels.map(c => {
    const channelUrl = formatChannelUrl(c);
    return `
    <div class="channel-card ${c.enabled === false ? 'disabled' : ''}" data-channel-id="${escapeHtml(c.id)}" data-channel-url="${escapeHtml(channelUrl)}" title="Click to open channel in browser">
      <div class="channel-card-left" data-action="open-url" data-url="${escapeHtml(channelUrl)}">
        <div class="channel-icon-badge">${icon(c.isLive ? 'E93E' : 'E77B')}</div>
        <div class="channel-card-info">
          <div class="channel-card-name">
            ${escapeHtml(c.title || c.handle || c.id)}
            ${c.isLive ? '<span class="badge-live-mini">LIVE</span>' : '<span class="badge-offline-mini">Offline</span>'}
          </div>
          <div class="channel-card-handle">${escapeHtml(c.handle || c.url || c.id)}</div>
        </div>
      </div>
      <div class="channel-card-actions">
        <button type="button" class="icon-btn open-url" title="Open Channel in Web Browser" data-action="open-url" data-url="${escapeHtml(channelUrl)}">
          ${icon('E8A7')}
        </button>
        <button type="button" class="icon-btn ${c.videos === true ? 'active-bell' : 'videos-off'}" title="${c.videos === true ? 'New videos on' : 'New videos off'}" aria-pressed="${c.videos === true}" data-action="videos">
          ${icon('E714')}
        </button>
        <button type="button" class="icon-btn ${c.enabled !== false ? 'active-bell' : ''}" title="${c.enabled !== false ? 'Notifications Enabled' : 'Notifications Muted'}" data-action="toggle">
          ${icon(c.enabled !== false ? 'EA8F' : 'E7ED')}
        </button>
        <button type="button" class="icon-btn delete" title="Remove Channel" data-action="delete">
          ${icon('E74D')}
        </button>
      </div>
    </div>
  `;
  }).join('');

  // Attach action listeners
  channelsList.querySelectorAll('.channel-card').forEach(card => {
    const id = card.dataset.channelId;
    const url = card.dataset.channelUrl;

    // Card click & chain icon click: open in browser
    card.addEventListener('click', (e) => {
      // If clicked toggle or delete buttons, don't open URL
      if (e.target.closest('[data-action="toggle"]') || e.target.closest('[data-action="videos"]') || e.target.closest('[data-action="delete"]')) {
        return;
      }
      if (url && window.api && typeof window.api.openExternalUrl === 'function') {
        window.api.openExternalUrl(url);
      }
    });

    const toggleBtn = card.querySelector('[data-action="toggle"]');
    if (toggleBtn) {
      toggleBtn.addEventListener('click', async (e) => {
        e.stopPropagation();
        try {
          const channel = allChannels.find(c => String(c.id) === String(id));
          const newEnabled = channel ? !channel.enabled : false;
          await window.api.toggleChannel({ channelId: id, enabled: newEnabled });
        } catch (err) {
          console.error('Failed to toggle channel:', err);
        } finally {
          loadChannels();
        }
      });
    }

    const videosBtn = card.querySelector('[data-action="videos"]');
    if (videosBtn) {
      videosBtn.addEventListener('click', async (e) => {
        e.stopPropagation();
        try {
          const channel = allChannels.find(c => String(c.id) === String(id));
          await window.api.toggleChannelVideos({ channelId: id, videos: !(channel && channel.videos === true) });
        } catch (err) {
          console.error('Failed to toggle new videos:', err);
        } finally {
          loadChannels();
        }
      });
    }

    const deleteBtn = card.querySelector('[data-action="delete"]');
    const name = card.querySelector('.channel-card-handle').textContent;
    if (deleteBtn) {
      deleteBtn.addEventListener('click', async (e) => {
        e.stopPropagation();
        if (confirm(`Remove ${name} from the watchlist?`)) {
          try {
            await window.api.removeChannel(id);
          } catch (err) {
            console.error('Failed to remove channel:', err);
          } finally {
            loadChannels();
          }
        }
      });
    }
  });
}

if (addChannelForm) {
  addChannelForm.addEventListener('submit', async (e) => {
    e.preventDefault();
    const input = newChannelInput.value.trim();
    if (!input) return;

    addChannelBtn.disabled = true;
    addChannelBtn.textContent = 'Adding...';
    addChannelResult.style.display = 'none';

    try {
      const res = await window.api.addChannel(input);
      if (res.success) {
        // The new channel is the one not in the list we had before adding.
        const added = (res.channels || []).find(c => !allChannels.some(p => p.id === c.id));
        const name = added ? (added.title || added.handle || added.id) : input;
        newChannelInput.value = '';
        addChannelResult.textContent = `${name} added`;
        addChannelResult.className = 'test-result success';
        addChannelResult.style.display = 'block';
        setTimeout(() => { addChannelResult.style.display = 'none'; }, 3000);
        // Stay on the Add tab so several channels can be added in a row.
        await loadChannels();
      } else {
        addChannelResult.textContent = `${res.error || 'Failed to add channel'}`;
        addChannelResult.className = 'test-result error';
        addChannelResult.style.display = 'block';
      }
    } catch (err) {
      addChannelResult.textContent = `${err.message}`;
      addChannelResult.className = 'test-result error';
      addChannelResult.style.display = 'block';
    } finally {
      addChannelBtn.disabled = false;
      addChannelBtn.textContent = 'Add';
    }
  });
}

// CSV Drag and Drop & File Upload
if (csvDropZone && csvFileInput) {
  csvDropZone.addEventListener('click', () => csvFileInput.click());

  csvFileInput.addEventListener('change', (e) => {
    const file = e.target.files[0];
    if (file) processCsvFile(file);
  });

  csvDropZone.addEventListener('dragover', (e) => {
    e.preventDefault();
    csvDropZone.classList.add('dragover');
  });

  csvDropZone.addEventListener('dragleave', () => {
    csvDropZone.classList.remove('dragover');
  });

  csvDropZone.addEventListener('drop', (e) => {
    e.preventDefault();
    csvDropZone.classList.remove('dragover');
    const file = e.dataTransfer.files[0];
    if (file) processCsvFile(file);
  });
}

function processCsvFile(file) {
  if (!file.name.endsWith('.csv')) {
    importResult.textContent = 'Please select a valid .csv file from Google Takeout';
    importResult.className = 'test-result error';
    importResult.style.display = 'block';
    return;
  }

  const reader = new FileReader();
  reader.onload = async (e) => {
    const csvContent = e.target.result;
    try {
      const res = await window.api.importSubscriptionsCsv(csvContent);
      if (res.success) {
        importResult.textContent = `Imported ${res.count} channel(s)`;
        importResult.className = 'test-result success';
        importResult.style.display = 'block';
        await loadChannels();
        switchToMonitoredSubTab();
      } else {
        importResult.textContent = `${res.error || 'Failed to import CSV'}`;
        importResult.className = 'test-result error';
        importResult.style.display = 'block';
      }
    } catch (err) {
      importResult.textContent = `Import failed: ${err.message}`;
      importResult.className = 'test-result error';
      importResult.style.display = 'block';
    }
  };
  reader.readAsText(file);
}

// -------------------------------------------------------------
// LIVE NOW TAB LOGIC (MULTI-CHANNEL HUB)
// -------------------------------------------------------------

async function loadLiveStatus(forceRefresh = false) {
  if (!liveStatusContainer) return;
  
  if (forceRefresh) {
    refreshLiveBtn.disabled = true;
    refreshLiveBtn.textContent = 'Checking...';
  }
  
  try {
    const statusData = forceRefresh ? await window.api.checkLiveNow() : await window.api.getLiveStatus();
    renderLiveStatus(statusData);
  } catch (error) {
    console.error('Failed to load live status:', error);
    liveStatusContainer.innerHTML = `
      <div class="offline-card">
        <div class="offline-icon">${icon('E7BA')}</div>
        <div class="offline-title">Error Loading Status</div>
        <div class="offline-subtitle">${escapeHtml(error.message)}</div>
        <button type="button" class="btn btn-secondary" id="retryLiveStatusBtn">Retry</button>
      </div>
    `;
    document.getElementById('retryLiveStatusBtn').addEventListener('click', () => loadLiveStatus(true));
  } finally {
    if (forceRefresh) {
      refreshLiveBtn.disabled = false;
      refreshLiveBtn.textContent = 'Refresh';
    }
  }
}

function renderLiveStatus(data) {
  if (!liveStatusContainer) return;
  
  const channels = data.channels || [];
  const liveChannels = channels.filter(c => c.isLive && c.currentStream);
  const singleStream = data.streamData;

  // Case 1: No channels configured
  if (channels.length === 0 && !data.channelUrl && !data.channelId) {
    liveStatusContainer.innerHTML = `
      <div class="offline-card">
        <span class="buddy sleepy offline-buddy" aria-hidden="true"></span>
        <div class="offline-title">No Channels Monitored</div>
        <div class="offline-subtitle">Add a channel by its handle, or import your YouTube subscriptions.</div>
        <button type="button" class="btn btn-primary" id="goToChannelsBtn">Add channels</button>
      </div>
    `;
    const goToChannelsBtn = document.getElementById('goToChannelsBtn');
    if (goToChannelsBtn) {
      goToChannelsBtn.addEventListener('click', () => {
        document.querySelector('.tab-btn[data-tab="channels"]')?.click();
      });
    }
    return;
  }
  
  // Case 2: One or more channels are LIVE
  if (liveChannels.length > 0 || (data.isLive && singleStream)) {
    const activeStreams = liveChannels.length > 0 ? liveChannels.map(c => c.currentStream) : [singleStream];
    const offlineChannels = channels.filter(c => !c.isLive);

    liveStatusContainer.innerHTML = `
      <div class="live-grid">
        ${activeStreams.map(stream => {
          const startTimeStr = stream.publishedAt ? formatTime(new Date(stream.publishedAt).getTime()) : 'Recently';
          return `
            <div class="live-card is-live">
              <div class="live-header-badge live">LIVE</div>
              
              ${stream.thumbnail ? `
                <div class="live-thumbnail-wrapper" data-video-id="${escapeHtml(stream.videoId)}">
                  <img src="${escapeHtml(stream.thumbnail)}" alt="${escapeHtml(stream.title)}">
                  <div class="live-play-overlay">
                    <div class="live-play-icon">${icon('E768')}</div>
                  </div>
                </div>
              ` : ''}
              
              <div class="live-stream-title">${escapeHtml(stream.title)}</div>
              <div class="live-channel-info">
                <span class="live-channel-name">${escapeHtml(stream.channelTitle || 'Streamer')}</span>
                <span class="live-time-meta">Started: ${startTimeStr}</span>
              </div>
              
              <button type="button" class="btn btn-secondary live-action-btn" data-video-id="${escapeHtml(stream.videoId)}">
                Watch stream
              </button>
            </div>
          `;
        }).join('')}

        ${offlineChannels.length > 0 ? `
          <div class="offline-streamers-summary">
            <div class="offline-streamers-title">Offline channels (${offlineChannels.length})</div>
            <div class="offline-streamers-tags">
              ${offlineChannels.map(c => `<span class="streamer-tag">${escapeHtml(c.title || c.handle || c.id)}</span>`).join('')}
            </div>
          </div>
        ` : ''}
      </div>
    `;
    
    // Attach click listeners to watch buttons and thumbnail overlays
    liveStatusContainer.querySelectorAll('[data-video-id]').forEach(el => {
      el.addEventListener('click', () => {
        const vid = el.dataset.videoId;
        window.api.openStreamUrl(vid);
      });
    });
    return;
  }
  
  // Case 3: All channels are offline
  const lastCheckStr = data.lastChecked ? formatTime(data.lastChecked) : 'Just now';
  const totalCount = channels.length || 1;
  
  liveStatusContainer.innerHTML = `
    <div class="offline-card">
      <span class="buddy sleepy offline-buddy" aria-hidden="true"></span>
      <div class="offline-title">All channels are offline</div>
      <div class="offline-subtitle">
        Monitoring <strong>${totalCount} channel(s)</strong>.<br>
        None of your watched streamers are live right now.
      </div>
      <div class="filter-status-text">
        Last checked: ${lastCheckStr}
      </div>
      <div class="offline-actions">
        <button type="button" class="btn btn-primary" id="offlineRefreshBtn">Check now</button>
        <button type="button" class="btn btn-secondary" id="manageChannelsBtn">Manage channels</button>
      </div>

      ${channels.length > 0 ? `
        <div class="offline-streamers-summary" style="text-align: left;">
          <div class="offline-streamers-title">Watched Streamers:</div>
          <div class="offline-streamers-tags">
            ${channels.map(c => `<span class="streamer-tag">${escapeHtml(c.title || c.handle || c.id)}</span>`).join('')}
          </div>
        </div>
      ` : ''}
    </div>
  `;
  
  const offlineRefreshBtn = document.getElementById('offlineRefreshBtn');
  if (offlineRefreshBtn) {
    offlineRefreshBtn.addEventListener('click', () => loadLiveStatus(true));
  }

  const manageChannelsBtn = document.getElementById('manageChannelsBtn');
  if (manageChannelsBtn) {
    manageChannelsBtn.addEventListener('click', () => {
      document.querySelector('.tab-btn[data-tab="channels"]')?.click();
    });
  }
}

if (refreshLiveBtn) {
  refreshLiveBtn.addEventListener('click', () => {
    loadLiveStatus(true);
  });
}

closeBtn.addEventListener('click', () => {
  window.api.closeSettings();
});

minimizeBtn.addEventListener('click', () => {
  window.api.minimizeSettings();
});

// Tab switching
tabBtns.forEach(btn => {
  btn.addEventListener('click', () => {
    const tab = btn.dataset.tab;
    tabBtns.forEach(b => {
      b.classList.remove('active');
      b.setAttribute('aria-selected', 'false');
    });
    tabPanels.forEach(p => p.classList.remove('active'));
    
    btn.classList.add('active');
    btn.setAttribute('aria-selected', 'true');
    const targetPanel = document.getElementById(`tab-${tab}`);
    if (targetPanel) {
      targetPanel.classList.add('active');
    }
    
    if (tab === 'history') {
      loadHistory();
    } else if (tab === 'live') {
      loadLiveStatus();
    } else if (tab === 'channels') {
      loadChannels();
      document.querySelector('.sub-tab-btn[data-subtab="new-videos"]')?.click();
    } else if (tab === 'football') {
      loadFootballTab();
    } else if (tab === 'music') {
      loadMusicTab();
    }
  });
});

// Horizontal scroll wheel navigation for tabs
const tabsBar = document.getElementById('tabsBar');
if (tabsBar) {
  tabsBar.addEventListener('wheel', (e) => {
    if (e.deltaY !== 0) {
      e.preventDefault();
      tabsBar.scrollLeft += e.deltaY;
    }
  }, { passive: false });
}

// External link buttons (Google Takeout, Cloud Console, etc.)
document.querySelectorAll('.external-link-btn').forEach(btn => {
  btn.addEventListener('click', () => {
    const url = btn.dataset.url;
    if (url) {
      if (window.api && typeof window.api.openExternalUrl === 'function') {
        window.api.openExternalUrl(url);
      } else if (window.api && typeof window.api.openStreamUrl === 'function') {
        window.api.openStreamUrl(url);
      }
    }
  });
});

async function loadHistory() {
  try {
    const history = await window.api.getHistory();
    let matchHistory = [];
    try {
      if (typeof window.api.getFootballState === 'function') {
        // Football history rides on the same store; fetch via dedicated state
        const fbSettings = await window.api.getSettings();
        matchHistory = Array.isArray(fbSettings.matchHistory) ? fbSettings.matchHistory : [];
      }
    } catch (fbError) {
      console.error('Failed to load match history:', fbError);
    }
    const merged = [
      ...history.map(h => ({ ...h, kind: 'stream' })),
      ...matchHistory.map(m => ({ ...m, kind: 'fixture' }))
    ].sort((a, b) => b.timestamp - a.timestamp);
    renderHistory(merged);
  } catch (error) {
    console.error('Failed to load history:', error);
    historyList.innerHTML = '<div class="history-empty">Failed to load history</div>';
  }
}

function renderHistory(items) {
  if (!items || items.length === 0) {
    historyList.innerHTML = '<div class="history-empty"><span class="buddy sleepy offline-buddy" aria-hidden="true"></span><br>No notifications yet</div>';
    return;
  }

  historyList.innerHTML = items.map((item, index) => {
    if (item.kind === 'fixture') {
      const score = item.scoreHome != null ? `${item.scoreHome}-${item.scoreAway}` : '';
      const label = item.type === 'reminder' ? 'starts soon' : item.type === 'kickoff' ? `kicked off ${score}` : `FT ${score}`;
      return `
      <div class="history-item" data-index="${index}" data-kind="fixture">
        <div class="history-thumbnail" style="display:flex;align-items:center;justify-content:center;color:var(--fb-live-accent);">${SVG_ICONS.football}</div>
        <div class="history-info">
          <div class="history-title">${escapeHtml(item.title)} ${score ? `<strong>${escapeHtml(score)}</strong>` : ''}</div>
          <div class="history-meta">
            <span class="history-time">${formatTime(item.timestamp)}</span>
            <span class="history-badge">${SVG_ICONS.football} ${escapeHtml(label)}</span>
          </div>
        </div>
        <button type="button" class="history-delete-btn" title="Delete notification" aria-label="Delete notification">✕</button>
      </div>`;
    }
    return `
    <div class="history-item ${item.clicked ? 'clicked' : ''}" data-index="${index}" data-video-id="${escapeHtml(item.videoId)}">
      ${item.thumbnail ? `<img src="${escapeHtml(item.thumbnail)}" alt="" class="history-thumbnail">` : `<div class="history-thumbnail" style="display:flex;align-items:center;justify-content:center;">${icon('E7FC')}</div>`}
      <div class="history-info" role="button" tabindex="0">
        <div class="history-title">${escapeHtml(item.title)}</div>
        <div class="history-meta">
          <span class="history-badge">${SVG_ICONS.gamepad} Stream</span>
          <span class="history-time">${formatTime(item.timestamp)}</span>
          <span class="history-channel">${escapeHtml(item.channelTitle)}</span>
        </div>
      </div>
      <button type="button" class="history-delete-btn" title="Delete notification" aria-label="Delete notification">✕</button>
    </div>`;
  }).join('');

  // Add click handlers (streams only)
  historyList.querySelectorAll('.history-item[data-video-id]').forEach(el => {
    el.addEventListener('click', async (e) => {
      if (e.target.closest('.history-delete-btn')) return;
      const videoId = el.dataset.videoId;
      await window.api.markHistoryClicked(videoId);
      el.classList.add('clicked');
      window.api.sendClickStream(videoId);
    });
  });

  // Add delete handlers for individual notifications
  historyList.querySelectorAll('.history-delete-btn').forEach(btn => {
    btn.addEventListener('click', async (e) => {
      e.stopPropagation();
      const parent = btn.closest('.history-item');
      if (!parent) return;
      const idx = parent.dataset.index;
      const targetItem = items[idx];
      if (targetItem && window.api.deleteHistoryItem) {
        await window.api.deleteHistoryItem(targetItem);
        await loadHistory();
      }
    });
  });
}

clearHistoryBtn.addEventListener('click', async () => {
  if (confirm('Clear all notification history?')) {
    await window.api.clearHistory();
    await loadHistory();
  }
});

function formatTime(timestamp) {
  const date = new Date(timestamp);
  const now = new Date();
  const diff = now - date;
  
  const minutes = Math.floor(diff / 60000);
  const hours = Math.floor(diff / 3600000);
  const days = Math.floor(diff / 86400000);
  
  if (minutes < 1) return 'Just now';
  if (minutes < 60) return `${minutes}m ago`;
  if (hours < 24) return `${hours}h ago`;
  if (days < 7) return `${days}d ago`;
  
  return date.toLocaleDateString();
}

function escapeHtml(text) {
  const div = document.createElement('div');
  div.textContent = text == null ? '' : String(text);
  return div.innerHTML
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    if (e.target === channelSearchInput && channelSearchInput.value) {
      clearSearchBtn.click();
    } else if (e.target.matches('input:not([type="checkbox"]), select')) {
      // Leaves the field first; a second Esc closes the window.
      e.target.blur();
    } else {
      window.api.closeSettings();
    }
  } else if ((e.key === 'Enter' || e.key === ' ') && e.target.matches('[role="button"]')) {
    e.preventDefault();
    e.target.click();
  }
});

// ================= Football Tab Logic (plan §3.1) =================

const SVG_ICONS = {
  football: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="14" height="14" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="M12 7l4 3-1.5 5h-5L8 10z"/><path d="M12 2v5M20.5 9.5L16 10M3.5 9.5L8 10M6 21l3.5-6M18 21l-3.5-6"/></svg>',
  gamepad: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="11" height="11" aria-hidden="true"><path d="M6 12h4M8 10v4M15 13h.01M18 11h.01"/><rect x="2" y="6" width="20" height="12" rx="6"/></svg>',
  star: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="16" height="16" aria-hidden="true"><polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26"/></svg>',
  starFilled: '<svg viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="16" height="16" aria-hidden="true"><polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26"/></svg>',
  flame: '<svg class="flame-badge" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2c1 4-3 6-3 9a3 3 0 0 0 6 0c0-1-.5-2-1-2.5 2.5.5 5 3 5 6.5a7 7 0 0 1-14 0c0-5 5-7 7-13z"/></svg>',
  key: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" width="20" height="20" aria-hidden="true"><path d="M21 2l-2 2m-7.6 7.6a5.5 5.5 0 1 1-7.78 7.78 5.5 5.5 0 0 1 7.78-7.78zm0 0L15.5 7.5m3 3L21 8l-3-3"/></svg>'
};

const LEAGUE_LABELS = {
  PL: 'EPL', PD: 'La Liga', SA: 'Serie A', BL1: 'Bundesliga', FL1: 'Ligue 1',
  CL: 'UCL', WC: 'World Cup', EC: 'Euro', ELC: 'Championship', DED: 'Eredivisie',
  PPL: 'Primeira', BSA: 'Brasileirão',
  UNL: 'Nations League', __INTL__: 'International', 'INT-FR': 'Friendlies', INTL: 'International',
  'ENG-FA': 'FA Cup', 'ENG-LC': 'Carabao Cup', 'ESP-CDR': 'Copa del Rey',
  'ITA-CI': 'Coppa Italia', 'GER-PK': 'DFB-Pokal', 'GER-SC': 'Supercup', 'FRA-TC': 'Trophée des Champions'
};
const FD_LEAGUE_CODES = ['PL', 'PD', 'SA', 'BL1', 'FL1', 'CL', 'WC', 'EC', 'ELC', 'DED', 'PPL', 'BSA'];

let footballState = {
  apiKey: '', favoriteTeams: [], pinnedFixtures: [], leagues: [], allMode: true, cupsEnabled: true, liveBoost: true, reminderMinutes: 15
};
let fixturesCache = [];
let activeFixtureFilter = 'all';
let favSearchLeague = 'PL';

const leagueChipsEl = document.getElementById('leagueChips');
const favLeagueChipsEl = document.getElementById('favLeagueChips');
const fixturesListEl = document.getElementById('fixturesList');
const footballBannerEl = document.getElementById('footballBanner');
const refreshFixturesBtn = document.getElementById('refreshFixturesBtn');
const teamSearchInput = document.getElementById('teamSearchInput');
const teamSearchBtn = document.getElementById('teamSearchBtn');
const teamSearchResultsEl = document.getElementById('teamSearchResults');
const teamSearchHelpEl = document.getElementById('teamSearchHelp');
const favoriteTeamsListEl = document.getElementById('favoriteTeamsList');
const pinnedFixturesListEl = document.getElementById('pinnedFixturesList');
const reminderMinutesInput = document.getElementById('reminderMinutesInput');
const liveBoostCheckbox = document.getElementById('liveBoostCheckbox');

// Centered Date Navigator Elements
const fbDateNav = document.getElementById('fbDateNav');
const fbPrevDayBtn = document.getElementById('fbPrevDayBtn');
const fbNextDayBtn = document.getElementById('fbNextDayBtn');
const fbDateTitle = document.getElementById('fbDateTitle');
const fbDateBadge = document.getElementById('fbDateBadge');
const fbTodayQuickBtn = document.getElementById('fbTodayQuickBtn');

let selectedDateOffset = 0; // 0 = Today, -1 = Yesterday, +1 = Tomorrow, etc.

function getOffsetDate(offsetDays = 0) {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  return d;
}

function formatDateNavTitle(date, offsetDays) {
  const weekday = date.toLocaleDateString(undefined, { weekday: 'short' });
  const monthDay = date.toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
  if (offsetDays === 0) {
    return `Today · ${weekday}, ${monthDay}`;
  } else if (offsetDays === 1) {
    return `Tomorrow · ${weekday}, ${monthDay}`;
  } else if (offsetDays === -1) {
    return `Yesterday · ${weekday}, ${monthDay}`;
  }
  return `${weekday}, ${monthDay}`;
}

function changeDateOffset(delta) {
  selectedDateOffset += delta;
  renderFixtures();
}

function resetToToday() {
  selectedDateOffset = 0;
  renderFixtures();
}

function applyFootballVisibility(enabled) {
  const btn = document.querySelector('.tab-btn[data-tab="football"]');
  if (btn) btn.style.display = enabled ? '' : 'none';
}

async function loadFootballTab() {
  if (typeof window.api.getFootballState !== 'function') return;
  try {
    const state = await window.api.getFootballState();
    if (!state.success) {
      if (state.disabled) applyFootballVisibility(false);
      return;
    }
    footballState = {
      apiKey: state.apiKey || '',
      favoriteTeams: state.favoriteTeams || [],
      pinnedFixtures: state.pinnedFixtures || [],
      leagues: state.leagues || [],
      allMode: state.allLeagues !== false,
      cupsEnabled: state.cupsEnabled !== false,
      liveBoost: state.liveBoost !== false,
      reminderMinutes: state.reminderMinutes || 15
    };
    reminderMinutesInput.value = footballState.reminderMinutes;
    liveBoostCheckbox.checked = footballState.liveBoost;
    teamSearchHelpEl.textContent = 'Searches the top clubs of the chosen league.';

    const sched = await window.api.getFootballSchedule();
    fixturesCache = (sched && sched.fixtures) || [];

    renderLeagueChips(leagueChipsEl, footballState.leagues, footballState.cupsEnabled, footballState.allMode);
    renderFavLeagueChips(favLeagueChipsEl, favSearchLeague);
    renderFavoriteTeams();
    renderPinnedFixtures();
    renderFavoriteTeamsMatches();
    renderFixtures();
    updateFootballBanner();
  } catch (error) {
    console.error('Failed to load football tab:', error);
    fixturesListEl.innerHTML = '<div class="fb-empty">Failed to load football data</div>';
  }
}

function renderLeagueChips(container, activeCodes, cupsEnabled, allMode) {
  // "All" is an exclusive mode: only All is bold; individual chips are bold
  // only after leaving All mode by clicking one of them.
  const chips = [
    { code: '__ALL__', label: 'All', active: !!allMode },
    ...FD_LEAGUE_CODES.map(code => ({ code, label: LEAGUE_LABELS[code], active: !allMode && activeCodes.includes(code) })),
    { code: 'UNL', label: 'Nations League', active: !allMode && activeCodes.includes('UNL') },
    { code: '__CUPS__', label: 'Other Cup', active: !allMode && activeCodes.includes('__CUPS__') },
    { code: '__INTL__', label: 'International', active: !allMode && activeCodes.includes('__INTL__') }
  ];
  container.innerHTML = chips.map(c => `
    <button type="button" class="league-chip ${c.active ? 'active' : ''}" data-league="${c.code}">${c.label}</button>
  `).join('');
  container.querySelectorAll('.league-chip').forEach(chip => {
    chip.addEventListener('click', () => {
      const code = chip.dataset.league;
      if (code === '__ALL__') selectAllLeagues();
      else toggleLeague(code);
    });
  });
}

async function saveLeagues() {
  // Optimistic UI: chips reflect the new state immediately, even if the IPC
  // call is slow or fails (error only logged; state re-syncs on next load).
  renderLeagueChips(leagueChipsEl, footballState.leagues, footballState.cupsEnabled, footballState.allMode);
  renderFixtures();
  try {
    await window.api.setFootballLeagues({
      all: footballState.allMode,
      leagues: footballState.leagues,
      cupsEnabled: true
    });
  } catch (error) {
    console.error('Failed to save leagues:', error);
  }
}

function selectAllLeagues() {
  footballState.allMode = true;
  footballState.leagues = [];
  saveLeagues();
}

async function toggleLeague(code) {
  if (footballState.allMode) {
    footballState.allMode = false;
    footballState.leagues = [code];
  } else {
    if (footballState.leagues.includes(code)) {
      footballState.leagues = footballState.leagues.filter(c => c !== code);
      if (footballState.leagues.length === 0) {
        footballState.allMode = true;
      }
    } else {
      footballState.leagues = [...footballState.leagues, code];
    }
  }
  await saveLeagues();
}

const FAV_LEAGUE_CODES = [...FD_LEAGUE_CODES, 'INTL'];

function renderFavLeagueChips(container, activeCode) {
  container.innerHTML = FAV_LEAGUE_CODES.map(code => `
    <button type="button" class="league-chip ${code === activeCode ? 'active' : ''}" data-league="${code}">${LEAGUE_LABELS[code] || code}</button>
  `).join('');
  container.querySelectorAll('.league-chip').forEach(chip => {
    chip.addEventListener('click', () => setFavSearchLeague(chip.dataset.league));
  });
}

function setFavSearchLeague(code) {
  favSearchLeague = code;
  renderFavLeagueChips(favLeagueChipsEl, code);
  if (teamSearchInput.value.trim()) runTeamSearch();
}

function updateFootballBanner() {
  if (fixturesCache.length === 0) {
    footballBannerEl.innerHTML = `${SVG_ICONS.key}<span>No fixtures loaded yet. Press Refresh to try again.</span>`;
    footballBannerEl.style.display = 'flex';
  } else {
    footballBannerEl.style.display = 'none';
  }
}

function isFavoriteSide(fixture) {
  return footballState.favoriteTeams.some(t =>
    (t.id && (t.id === fixture.homeTeam.id || t.id === fixture.awayTeam.id)) ||
    (fixture.homeTeam.name.toLowerCase() === (t.name || '').toLowerCase()) ||
    (fixture.awayTeam.name.toLowerCase() === (t.name || '').toLowerCase())
  );
}

function isPinned(fixture) {
  return footballState.pinnedFixtures.some(p => p.id === fixture.id);
}

function crestHtml(team) {
  if (team.crest) {
    return `<img class="team-crest" src="${escapeHtml(team.crest)}" alt="" loading="lazy" data-monogram="${escapeHtml(team.name)}">`;
  }
  return monogramHtml(team.name);
}

// Swap broken crest images for monograms (no inline handlers)
function wireCrestFallbacks(container) {
  container.querySelectorAll('img.team-crest[data-monogram]').forEach(img => {
    img.addEventListener('error', () => {
      const span = document.createElement('span');
      span.innerHTML = monogramHtml(img.dataset.monogram);
      img.replaceWith(span.firstElementChild);
    }, { once: true });
  });
}

function monogramHtml(name) {
  let hash = 0;
  const clean = name || '?';
  for (let i = 0; i < clean.length; i++) hash = (hash * 31 + clean.charCodeAt(i)) >>> 0;
  const r = 40 + (hash % 180), g = 40 + ((hash >> 3) % 180), b = 40 + ((hash >> 6) % 180);
  const words = clean.trim().split(/\s+/);
  const initials = (words.length >= 2 ? words[0][0] + words[1][0] : clean.slice(0, 2)).toUpperCase();
  return `<span class="crest-monogram" style="background:rgb(${r},${g},${b})">${escapeHtml(initials)}</span>`;
}

function renderFixtures() {
  try {
    renderFixturesInner();
  } catch (error) {
    console.error('Failed to render fixtures:', error);
    fixturesListEl.innerHTML = '<div class="fb-empty">Failed to render fixtures — check the console.</div>';
  }
}

function renderFixturesInner() {
  const targetDate = getOffsetDate(selectedDateOffset);
  const targetDateString = targetDate.toDateString();

  let list = fixturesCache.filter(f => {
    if (activeFixtureFilter === 'favorites') return f.watched || isFavoriteSide(f);
    if (activeFixtureFilter === 'live') return f.status === 'live';
    if (activeFixtureFilter === 'finished') return f.status === 'finished';
    return true;
  });

  const ALL_CUP_CODES = ['ENG-FA', 'ENG-LC', 'ESP-CDR', 'ITA-CI', 'GER-PK', 'GER-SC', 'FRA-TC'];

  const LEAGUE_CUPS = {
    'PL': ['ENG-FA', 'ENG-LC'],
    'PD': ['ESP-CDR'],
    'SA': ['ITA-CI'],
    'BL1': ['GER-PK', 'GER-SC'],
    'FL1': ['FRA-TC']
  };

  const allowedCodes = new Set(footballState.leagues);
  // 1. Big 5 leagues automatically include their domestic side cups
  for (const lg of footballState.leagues) {
    if (LEAGUE_CUPS[lg]) {
      for (const cupCode of LEAGUE_CUPS[lg]) {
        allowedCodes.add(cupCode);
      }
    }
  }

  // 2. 'Other Cup' category includes ALL domestic side cups
  if (footballState.leagues.includes('__CUPS__')) {
    for (const cupCode of ALL_CUP_CODES) {
      allowedCodes.add(cupCode);
    }
  }

  // All mode shows everything; otherwise watched fixtures (favorite team
  // playing or pinned, matched server-side via cross-provider club identity)
  // always pass and other fixtures must match an enabled league chip (Q10).
  list = list.filter(f =>
    footballState.allMode ||
    f.watched ||
    isPinned(f) ||
    allowedCodes.has(f.competition.code)
  );

  // Filter fixtures specifically for the selected date
  const dayFixtures = list
    .filter(f => f.kickoffUtc && new Date(f.kickoffUtc).toDateString() === targetDateString)
    .sort((a, b) => Date.parse(a.kickoffUtc || 0) - Date.parse(b.kickoffUtc || 0));

  // Update date navigator bar
  if (fbDateNav) {
    fbDateNav.classList.toggle('is-today', selectedDateOffset === 0);
  }
  if (fbDateTitle) {
    fbDateTitle.textContent = formatDateNavTitle(targetDate, selectedDateOffset);
  }
  if (fbDateBadge) {
    fbDateBadge.textContent = `${dayFixtures.length} match${dayFixtures.length === 1 ? '' : 'es'}`;
  }
  if (fbTodayQuickBtn) {
    fbTodayQuickBtn.style.display = selectedDateOffset !== 0 ? 'inline-block' : 'none';
  }

  if (dayFixtures.length === 0) {
    fixturesListEl.innerHTML = `
      <div class="fb-empty">
        No matches scheduled for <strong>${escapeHtml(formatDateNavTitle(targetDate, selectedDateOffset))}</strong>.
        ${selectedDateOffset !== 0 ? '<br><button type="button" class="btn btn-secondary btn-sm" style="margin-top: 10px;" id="jumpTodayEmptyBtn">Jump to today</button>' : ''}
      </div>
    `;
    const jumpBtn = document.getElementById('jumpTodayEmptyBtn');
    if (jumpBtn) {
      jumpBtn.addEventListener('click', resetToToday);
    }
    return;
  }

  let html = dayFixtures.map(f => {
    const live = f.status === 'live';
    const finished = f.status === 'finished';

    const homeHtml = (live || finished)
      ? `${escapeHtml(f.homeTeam.name)} ${crestHtml(f.homeTeam)} <strong class="score-val">${f.score.home ?? 0}</strong>`
      : `${escapeHtml(f.homeTeam.name)} ${crestHtml(f.homeTeam)}`;
    const awayHtml = (live || finished)
      ? `<strong class="score-val">${f.score.away ?? 0}</strong> ${crestHtml(f.awayTeam)} ${escapeHtml(f.awayTeam.name)}`
      : `${crestHtml(f.awayTeam)} ${escapeHtml(f.awayTeam.name)}`;

    const center = finished
      ? `<span class="fixture-kickoff">FT</span>`
      : live
        ? `<span class="fixture-score">${escapeHtml(f.minute || 'LIVE')}</span>`
        : `<span class="fixture-kickoff">${new Date(f.kickoffUtc).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</span>`;
    return `
    <div class="fixture-row ${live ? 'is-live' : ''}" data-fixture-id="${escapeHtml(f.id)}">
      <div class="fixture-meta-left">
        ${(LEAGUE_LABELS[f.competition.code] || f.competition.code) ? `<span class="comp-chip">${escapeHtml(LEAGUE_LABELS[f.competition.code] || f.competition.code)}</span>` : ''}
      </div>
      <div class="fixture-teams">
        <span class="fixture-team home">${homeHtml}</span>
        ${center}
        <span class="fixture-team away">${awayHtml}</span>
      </div>
      <div class="fixture-meta-right">
        ${f.bigMatch ? SVG_ICONS.flame : ''}
        <button type="button" class="star-btn ${isPinned(f) ? 'pinned' : ''}" data-pin-id="${escapeHtml(f.id)}" title="Pin fixture">
          ${isPinned(f) ? SVG_ICONS.starFilled : SVG_ICONS.star}
        </button>
      </div>
    </div>`;
  }).join('');

  fixturesListEl.innerHTML = html;
  wireCrestFallbacks(fixturesListEl);

  fixturesListEl.querySelectorAll('.star-btn').forEach(btn => {
    btn.addEventListener('click', async (e) => {
      e.stopPropagation();
      const fixture = fixturesCache.find(f => f.id === btn.dataset.pinId);
      if (!fixture) return;
      try {
        const res = await window.api.togglePinFixture(fixture);
        if (res.success) {
          footballState.pinnedFixtures = res.pinnedFixtures;
          renderFixtures();
          renderPinnedFixtures();
    renderFavoriteTeamsMatches();
        }
      } catch (error) {
        console.error('Failed to toggle pin:', error);
      }
    });
  });
}

function renderPinnedFixtures() {
  if (footballState.pinnedFixtures.length === 0) {
    pinnedFixturesListEl.innerHTML = '<div class="fb-empty">No pinned fixtures yet. Star a match in the Matches tab.</div>';
    return;
  }
  pinnedFixturesListEl.innerHTML = footballState.pinnedFixtures.map(pf => {
    const cached = fixturesCache.find(c =>
      c.id === pf.id ||
      (c.homeTeam && pf.homeTeam && c.homeTeam.name.toLowerCase() === pf.homeTeam.name.toLowerCase() &&
       c.awayTeam && pf.awayTeam && c.awayTeam.name.toLowerCase() === pf.awayTeam.name.toLowerCase())
    );
    const kickoff = pf.kickoffUtc || (cached && cached.kickoffUtc);
    const status = (cached && cached.status) || pf.status || 'scheduled';
    const minute = (cached && cached.minute != null) ? cached.minute : pf.minute;
    const score = (cached && cached.score) ? cached.score : (pf.score || { home: null, away: null });

    const live = status === 'live';
    const finished = status === 'finished';

    const homeHtml = (live || finished)
      ? `${escapeHtml(pf.homeTeam.name)} ${crestHtml(pf.homeTeam)} <strong class="score-val">${score.home ?? 0}</strong>`
      : `${escapeHtml(pf.homeTeam.name)} ${crestHtml(pf.homeTeam)}`;
    const awayHtml = (live || finished)
      ? `<strong class="score-val">${score.away ?? 0}</strong> ${crestHtml(pf.awayTeam)} ${escapeHtml(pf.awayTeam.name)}`
      : `${crestHtml(pf.awayTeam)} ${escapeHtml(pf.awayTeam.name)}`;

    const centerHtml = live
      ? `<span class="fixture-score">${escapeHtml(minute || 'LIVE')}</span>`
      : finished
        ? `<span class="fixture-score">${score.home ?? '-'} : ${score.away ?? '-'}</span>`
        : `<span class="fixture-kickoff">${kickoff ? new Date(kickoff).toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' }) : 'TBD'}</span>`;

    return `
    <div class="fixture-row ${live ? 'is-live' : ''}">
      <div class="fixture-teams">
        <span class="fixture-team home">${homeHtml}</span>
        ${centerHtml}
        <span class="fixture-team away">${awayHtml}</span>
      </div>
      <button type="button" class="star-btn pinned" data-unpin-id="${escapeHtml(pf.id)}" title="Unpin">${SVG_ICONS.starFilled}</button>
    </div>`;
  }).join('');

  pinnedFixturesListEl.querySelectorAll('[data-unpin-id]').forEach(btn => {
    btn.addEventListener('click', async () => {
      const fixture = footballState.pinnedFixtures.find(f => f.id === btn.dataset.unpinId);
      if (!fixture) return;
      try {
        const res = await window.api.togglePinFixture(fixture);
        if (res.success) {
          footballState.pinnedFixtures = res.pinnedFixtures;
          renderPinnedFixtures();
    renderFavoriteTeamsMatches();
          renderFixtures();
        }
      } catch (error) {
        console.error('Failed to unpin:', error);
      }
    });
  });
}

function renderFavoriteTeamsMatches() {
  const container = document.getElementById('favoriteTeamsMatchesList');
  if (!container) return;
  
  if (footballState.favoriteTeams.length === 0) {
    container.innerHTML = '<div class="fb-empty">Add a favorite team below to see their matches here.</div>';
    return;
  }

  const now = new Date();
  const next7Days = new Date(now.getTime() + 7 * 24 * 60 * 60 * 1000);
  const startDay = new Date(now.getTime() - 24 * 60 * 60 * 1000);

  let rawFavMatches = fixturesCache.filter(f => {
    if (!isFavoriteSide(f)) return false;
    if (!f.kickoffUtc) return true;
    const date = new Date(f.kickoffUtc);
    return date >= startDay && date <= next7Days;
  });

  const uniqueFavMatches = [];
  const seen = new Set();
  
  for (const f of rawFavMatches) {
    const dateStr = f.kickoffUtc ? new Date(f.kickoffUtc).toDateString() : 'tbd';
    const key = `${(f.homeTeam && f.homeTeam.name ? f.homeTeam.name : '').toLowerCase()}-${(f.awayTeam && f.awayTeam.name ? f.awayTeam.name : '').toLowerCase()}-${dateStr}`;
    if (!seen.has(key)) {
      seen.add(key);
      uniqueFavMatches.push(f);
    }
  }

  const favMatches = uniqueFavMatches.sort((a, b) => Date.parse(a.kickoffUtc || 0) - Date.parse(b.kickoffUtc || 0));
    
  if (favMatches.length === 0) {
    container.innerHTML = '<div class="fb-empty">No upcoming or recent matches found for your favorite teams.</div>';
    return;
  }
  
  container.innerHTML = favMatches.map(f => {
    const live = f.status === 'live';
    const finished = f.status === 'finished';

    const homeHtml = (live || finished)
      ? `${escapeHtml(f.homeTeam.name)} ${crestHtml(f.homeTeam)} <strong class="score-val">${f.score.home ?? 0}</strong>`
      : `${escapeHtml(f.homeTeam.name)} ${crestHtml(f.homeTeam)}`;
    const awayHtml = (live || finished)
      ? `<strong class="score-val">${f.score.away ?? 0}</strong> ${crestHtml(f.awayTeam)} ${escapeHtml(f.awayTeam.name)}`
      : `${crestHtml(f.awayTeam)} ${escapeHtml(f.awayTeam.name)}`;

    const center = finished
      ? `<span class="fixture-kickoff">FT</span>`
      : live
        ? `<span class="fixture-score">${escapeHtml(f.minute || 'LIVE')}</span>`
        : `<span class="fixture-kickoff">${f.kickoffUtc ? new Date(f.kickoffUtc).toLocaleString([], { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : 'TBD'}</span>`;
    
    return `
    <div class="fixture-row ${live ? 'is-live' : ''}" data-fixture-id="${escapeHtml(f.id)}">
      <div class="fixture-meta-left">
        ${(LEAGUE_LABELS[f.competition.code] || f.competition.code) ? `<span class="comp-chip">${escapeHtml(LEAGUE_LABELS[f.competition.code] || f.competition.code)}</span>` : ''}
      </div>
      <div class="fixture-teams">
        <span class="fixture-team home">${homeHtml}</span>
        ${center}
        <span class="fixture-team away">${awayHtml}</span>
      </div>
      <div class="fixture-meta-right">
        ${f.bigMatch ? SVG_ICONS.flame : ''}
        <button type="button" class="star-btn ${isPinned(f) ? 'pinned' : ''}" data-pin-id="${escapeHtml(f.id)}" title="Pin fixture">
          ${isPinned(f) ? SVG_ICONS.starFilled : SVG_ICONS.star}
        </button>
      </div>
    </div>`;
  }).join('');
  
  wireCrestFallbacks(container);
  
  container.querySelectorAll('.star-btn').forEach(btn => {
    btn.addEventListener('click', async (e) => {
      e.stopPropagation();
      const fixture = fixturesCache.find(f => f.id === btn.dataset.pinId);
      if (!fixture) return;
      try {
        const res = await window.api.togglePinFixture(fixture);
        if (res.success) {
          footballState.pinnedFixtures = res.pinnedFixtures;
          renderFixtures();
          renderPinnedFixtures();
    renderFavoriteTeamsMatches();
        }
      } catch (error) {
        console.error('Failed to toggle pin:', error);
      }
    });
  });
}

function renderFavoriteTeams() {
  if (footballState.favoriteTeams.length === 0) {
    favoriteTeamsListEl.innerHTML = '<span class="fb-empty" style="padding:6px;">No favorite teams yet. Search above.</span>';
    return;
  }
  favoriteTeamsListEl.innerHTML = footballState.favoriteTeams.map(t => `
    <span class="favorite-chip">${crestHtml(t)} ${escapeHtml(t.name)}
      <button type="button" data-remove-team="${escapeHtml(t.id)}" data-remove-name="${escapeHtml(t.name)}" title="Remove favorite">✕</button>
    </span>
  `).join('');
  wireCrestFallbacks(favoriteTeamsListEl);
  favoriteTeamsListEl.querySelectorAll('[data-remove-team]').forEach(btn => {
    btn.addEventListener('click', async () => {
      try {
        const res = await window.api.removeFavoriteTeam(btn.dataset.removeTeam || btn.dataset.removeName);
        if (res.success) {
          footballState.favoriteTeams = res.favoriteTeams;
          renderFavoriteTeams();
    renderFavoriteTeamsMatches();
          renderFixtures();
        }
      } catch (error) {
        console.error('Failed to remove favorite:', error);
      }
    });
  });
}

async function runTeamSearch() {
  const query = teamSearchInput.value.trim();
  teamSearchResultsEl.innerHTML = '<div class="fb-empty">Searching...</div>';
  try {
    const res = await window.api.searchFootballTeams({ query, competitionCode: favSearchLeague });
    if (!res.success || res.disabled) {
      teamSearchResultsEl.innerHTML = '<div class="fb-empty">Football features are disabled.</div>';
      return;
    }
    if (res.teams.length === 0) {
      teamSearchResultsEl.innerHTML = '<div class="fb-empty">No teams found in this league.</div>';
      return;
    }
    teamSearchResultsEl.innerHTML = res.teams.map(t => `
      <button type="button" class="team-result" data-team-name="${escapeHtml(t.name)}" data-team-code="${escapeHtml(t.competitionCode)}">
        ${crestHtml(t)} ${escapeHtml(t.name)}
        <span class="star">${SVG_ICONS.star}</span>
      </button>
    `).join('');
    wireCrestFallbacks(teamSearchResultsEl);
    teamSearchResultsEl.querySelectorAll('.team-result').forEach(el => {
      el.addEventListener('click', async () => {
        try {
          const res2 = await window.api.addFavoriteTeam({
            id: '', name: el.dataset.teamName, crest: '', competitionCode: el.dataset.teamCode
          });
          if (res2.success) {
            footballState.favoriteTeams = res2.favoriteTeams;
            renderFavoriteTeams();
    renderFavoriteTeamsMatches();
            renderFixtures();
            teamSearchResultsEl.innerHTML = `<div class="fb-empty">${escapeHtml(el.dataset.teamName)} added to favorites</div>`;
          }
        } catch (error) {
          console.error('Failed to add favorite:', error);
        }
      });
    });
  } catch (error) {
    console.error('Team search failed:', error);
    teamSearchResultsEl.innerHTML = '<div class="fb-empty">Search failed — try again.</div>';
  }
}

teamSearchBtn.addEventListener('click', runTeamSearch);
teamSearchInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter') runTeamSearch();
});

refreshFixturesBtn.addEventListener('click', async () => {
  refreshFixturesBtn.disabled = true;
  fixturesListEl.innerHTML = '<div class="fb-skeleton"></div><div class="fb-skeleton"></div><div class="fb-skeleton"></div>';
  try {
    const res = await window.api.checkFootballNow();
    if (res.success) {
      const sched = await window.api.getFootballSchedule();
      fixturesCache = (sched && sched.fixtures) || [];
      updateFootballBanner();
      renderFixtures();
    } else if (res.disabled) {
      applyFootballVisibility(false);
    } else {
      fixturesListEl.innerHTML = `<div class="fb-empty">Refresh failed: ${escapeHtml(res.error || 'unknown error')}</div>`;
    }
  } catch (error) {
    console.error('Fixture refresh failed:', error);
    fixturesListEl.innerHTML = '<div class="fb-empty">Refresh failed — check your connection.</div>';
  } finally {
    refreshFixturesBtn.disabled = false;
  }
});

document.querySelectorAll('.fixture-pill').forEach(pill => {
  pill.addEventListener('click', () => {
    document.querySelectorAll('.fixture-pill').forEach(p => p.classList.remove('active'));
    pill.classList.add('active');
    activeFixtureFilter = pill.dataset.fixtureFilter;
    renderFixtures();
  });
});

reminderMinutesInput.addEventListener('change', async () => {
  const minutes = Math.min(120, Math.max(5, parseInt(reminderMinutesInput.value) || 15));
  reminderMinutesInput.value = minutes;
  await save({ matchReminderMinutes: minutes });
});

liveBoostCheckbox.addEventListener('change', async () => {
  await save({ footballLiveBoost: liveBoostCheckbox.checked });
});

if (typeof window.api.onFootballStatusUpdated === 'function') {
  window.api.onFootballStatusUpdated(() => {
    // Always keep the cache warm; rendering a hidden list is harmless.
    window.api.getFootballSchedule().then(sched => {
      fixturesCache = (sched && sched.fixtures) || [];
      renderFixtures();
      renderPinnedFixtures();
    renderFavoriteTeamsMatches();
    }).catch(err => console.error('Football schedule refresh failed:', err));
  });
}

if (fbPrevDayBtn) {
  fbPrevDayBtn.addEventListener('click', () => changeDateOffset(-1));
}

if (fbNextDayBtn) {
  fbNextDayBtn.addEventListener('click', () => changeDateOffset(1));
}

if (fbTodayQuickBtn) {
  fbTodayQuickBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    resetToToday();
  });
}

// Keyboard shortcuts (Left/Right arrow) when on the Matches subtab
document.addEventListener('keydown', (e) => {
  const activeTabBtn = document.querySelector('.tab-btn.active');
  const activeTab = activeTabBtn ? activeTabBtn.dataset.tab : null;
  const activeSubtabBtn = document.querySelector('#tab-football .sub-tab-btn.active');
  const activeSubtab = activeSubtabBtn ? activeSubtabBtn.dataset.subtab : null;

  if (activeTab !== 'football' || activeSubtab !== 'fb-matches') return;
  if (['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName)) return;

  if (e.key === 'ArrowLeft') {
    e.preventDefault();
    changeDateOffset(-1);
  } else if (e.key === 'ArrowRight') {
    e.preventDefault();
    changeDateOffset(1);
  }
});

// Music tab.
const PLAYER_NAMES = { chrome: 'Chrome', spotify: 'Spotify', apple: 'Apple Music' };
const musicPopupsCheckbox = document.getElementById('musicPopups');
const musicPopupDurationInput = document.getElementById('musicPopupDuration');
const musicTintCheckbox = document.getElementById('musicTint');
const musicBuddyCheckbox = document.getElementById('musicBuddy');
const musicChromeCheckbox = document.getElementById('musicChrome');
const musicSpotifyCheckbox = document.getElementById('musicSpotify');
const musicAppleCheckbox = document.getElementById('musicApple');

function renderMusicTrack(track) {
  // Headphones on while a song plays.
  document.getElementById('headerBuddy').classList.toggle('music', !!(track && track.playing));
  const art = document.getElementById('musicArt');
  document.getElementById('musicTitle').textContent = track ? track.title || 'Unknown song' : 'Nothing playing';
  document.getElementById('musicArtist').textContent = track ? track.artist : '';
  document.getElementById('musicPlayer').textContent = track ? PLAYER_NAMES[track.player] || track.appId : '';
  // The music symbol stands in when there is no art, or it can't be shown.
  art.innerHTML = icon('EC4F');
  if (track && track.thumbnail) {
    const img = document.createElement('img');
    img.src = track.thumbnail;
    img.alt = 'Album art';
    img.addEventListener('error', () => { art.innerHTML = icon('EC4F'); });
    art.replaceChildren(img);
  }
  document.querySelectorAll('.music-ctl').forEach((b) => { b.disabled = !track; });
  // Icon only: the label carries the action for screen readers.
  const toggle = document.getElementById('musicToggleBtn');
  const label = track && track.playing ? 'Pause' : 'Play';
  if (toggle.getAttribute('aria-label') !== label) {
    toggle.innerHTML = label === 'Pause' ? MUSIC_PAUSE_ICON : MUSIC_PLAY_ICON;
    toggle.setAttribute('aria-label', label);
    toggle.title = label;
  }
}

const MUSIC_PLAY_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>';
const MUSIC_PAUSE_ICON = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="6" y="5" width="4" height="14"/><rect x="14" y="5" width="4" height="14"/></svg>';

async function loadMusicTab() {
  try {
    const [track, settings] = await Promise.all([window.api.musicNow(), window.api.getSettings()]);
    renderMusicTrack(track);
    musicPopupsCheckbox.checked = settings.musicPopups !== false;
    musicTintCheckbox.checked = settings.musicTint !== false;
    musicBuddyCheckbox.checked = settings.musicBuddy !== false;
    musicPopupDurationInput.value = settings.musicPopupDuration || 5;
    musicChromeCheckbox.checked = settings.musicPlayers?.chrome !== false;
    musicSpotifyCheckbox.checked = settings.musicPlayers?.spotify !== false;
    musicAppleCheckbox.checked = settings.musicPlayers?.apple !== false;
  } catch (error) {
    console.error('Failed to load the Music tab:', error);
  }
}

async function saveMusicSettings() {
  const seconds = Math.min(60, Math.max(2, parseInt(musicPopupDurationInput.value, 10) || 5));
  musicPopupDurationInput.value = seconds;
  await save({
    musicPopups: musicPopupsCheckbox.checked,
    musicTint: musicTintCheckbox.checked,
    musicBuddy: musicBuddyCheckbox.checked,
    musicPopupDuration: seconds,
    musicPlayers: { chrome: musicChromeCheckbox.checked, spotify: musicSpotifyCheckbox.checked, apple: musicAppleCheckbox.checked },
  });
}

if (window.api) {
  document.querySelectorAll('.music-ctl').forEach((btn) => {
    btn.addEventListener('click', () => {
      window.api.musicControl(btn.dataset.action).catch((error) => console.error(`Music ${btn.dataset.action} failed:`, error));
    });
  });
  // The current song, or a made-up one when nothing plays.
  document.getElementById('testSongPopupBtn').addEventListener('click', async () => {
    try {
      const track = await window.api.musicNow();
      await window.api.testNotification({
        type: 'music',
        title: (track && track.title) || 'Slow Morning',
        channelTitle: track ? track.artist : 'The Paper Boats',
        thumbnail: track ? track.thumbnail : '',
        controllerImage: '',
      });
    } catch (error) {
      console.error('Failed to test the song popup:', error);
    }
  });
  [musicPopupsCheckbox, musicTintCheckbox, musicBuddyCheckbox, musicPopupDurationInput, musicChromeCheckbox, musicSpotifyCheckbox, musicAppleCheckbox].forEach((input) => {
    input.addEventListener('change', saveMusicSettings);
  });
  window.api.onMusicTrack(renderMusicTrack);
  window.api.musicNow().then(renderMusicTrack).catch((error) => console.error('Failed to load the current song:', error));
}

// New Videos sub-tab and its Behavior settings.
const newVideosList = document.getElementById('newVideosList');
const newVideoCount = document.getElementById('newVideoCount');
const newVideoChannelFilter = document.getElementById('newVideoChannelFilter');
const videoPopupsCheckbox = document.getElementById('videoPopups');
const newChannelVideosCheckbox = document.getElementById('newChannelVideos');
const videoCheckMinutesInput = document.getElementById('videoCheckMinutes');
let newVideos = [];

function renderNewVideos(view) {
  newVideos = view.videos || [];
  newVideoCount.textContent = view.unseen || 0;

  const counts = new Map();
  newVideos.forEach(v => counts.set(v.channelId, { title: v.channelTitle, n: (counts.get(v.channelId)?.n || 0) + 1 }));
  const selected = counts.has(newVideoChannelFilter.value) ? newVideoChannelFilter.value : '';
  const channels = [...counts].sort((a, b) => a[1].title.localeCompare(b[1].title));
  newVideoChannelFilter.innerHTML = `<option value="">All channels (${newVideos.length})</option>`
    + channels.map(([id, c]) => `<option value="${escapeHtml(id)}">${escapeHtml(c.title)} (${c.n})</option>`).join('');
  newVideoChannelFilter.value = selected;

  const shown = selected ? newVideos.filter(v => v.channelId === selected) : newVideos;
  if (shown.length === 0) {
    newVideosList.innerHTML = `
      <div class="offline-card" style="grid-column: 1 / -1;">
        <span class="buddy sleepy offline-buddy" aria-hidden="true"></span>
        <div class="offline-title">No new videos</div>
        <div class="offline-subtitle">Turn on new videos for a channel in Monitored Channels to get its uploads here.</div>
      </div>`;
    return;
  }
  newVideosList.innerHTML = shown.map(v => `
    <div class="live-card">
      <div class="live-thumbnail-wrapper" data-video-id="${escapeHtml(v.videoId)}">
        <img src="${escapeHtml(v.thumbnail)}" alt="${escapeHtml(v.title)}">
        <div class="live-play-overlay"><div class="live-play-icon">${icon('E768')}</div></div>
      </div>
      <div class="live-stream-title">${escapeHtml(v.title)}</div>
      <div class="live-channel-info">
        <span class="live-channel-name">${escapeHtml(v.channelTitle)}</span>
        <span class="live-time-meta">Published: ${formatTime(new Date(v.publishedAt).getTime())}</span>
      </div>
      <button type="button" class="btn btn-secondary live-action-btn" data-video-id="${escapeHtml(v.videoId)}">Watch video</button>
    </div>`).join('');
  newVideosList.querySelectorAll('[data-video-id]').forEach(el => {
    el.addEventListener('click', () => window.api.openStreamUrl(el.dataset.videoId));
  });
}

async function loadNewVideos() {
  try {
    renderNewVideos(await window.api.getNewVideos());
  } catch (error) {
    console.error('Failed to load new videos:', error);
  }
}

// Opening the sub-tab marks its videos seen, which clears the tray count.
async function openNewVideos() {
  try {
    renderNewVideos(await window.api.markNewVideosSeen());
  } catch (error) {
    console.error('Failed to open new videos:', error);
  }
}

async function saveVideoSettings() {
  const minutes = Math.min(180, Math.max(20, parseInt(videoCheckMinutesInput.value, 10) || 60));
  videoCheckMinutesInput.value = minutes;
  await save({
    videoPopups: videoPopupsCheckbox.checked,
    newChannelVideos: newChannelVideosCheckbox.checked,
    videoCheckMinutes: minutes,
  });
}

if (window.api) {
  newVideoChannelFilter.addEventListener('change', () => renderNewVideos({ videos: newVideos, unseen: newVideoCount.textContent }));
  document.getElementById('clearNewVideosBtn').addEventListener('click', async () => {
    if (!confirm('Clear all new videos?')) return;
    try {
      renderNewVideos(await window.api.clearNewVideos());
    } catch (error) {
      console.error('Failed to clear new videos:', error);
    }
  });
  [videoPopupsCheckbox, newChannelVideosCheckbox, videoCheckMinutesInput].forEach((input) => input.addEventListener('change', saveVideoSettings));
  window.api.onNewVideosUpdated((view) => {
    // While the sub-tab is open, new arrivals count as seen.
    const open = document.getElementById('subtab-new-videos').classList.contains('active')
      && document.getElementById('tab-channels').classList.contains('active');
    if (open && view.unseen > 0) openNewVideos(); else renderNewVideos(view);
  });
  window.api.getSettings().then((settings) => {
    videoPopupsCheckbox.checked = settings.videoPopups === true;
    newChannelVideosCheckbox.checked = settings.newChannelVideos === true;
    videoCheckMinutesInput.value = settings.videoCheckMinutes || 60;
  }).catch((error) => console.error('Failed to load new video settings:', error));
  loadNewVideos();
}

// Battery section of the General tab.
const batteryDisplaySelect = document.getElementById('batteryDisplay');
const batteryPopupCheckbox = document.getElementById('batteryPopup');

async function saveBatterySettings() {
  await save({
    batteryDisplay: batteryDisplaySelect.value,
    batteryPopup: batteryPopupCheckbox.checked,
  });
}

if (window.api) {
  [batteryDisplaySelect, batteryPopupCheckbox].forEach((input) => input.addEventListener('change', saveBatterySettings));
  // Made-up data: shows the popup without a low battery, even while the switch is off.
  document.getElementById('testBatteryPopupBtn').addEventListener('click', () => {
    window.api.testNotification({
      type: 'battery',
      title: 'Vader 4 Pro',
      channelTitle: 'Battery low: ~20%',
      controllerImage: '',
    }).catch((error) => console.error('Failed to test the low battery popup:', error));
  });
  window.api.getSettings().then((settings) => {
    // Any unknown value means the default, as in Rust.
    batteryDisplaySelect.value = ['off', 'separate'].includes(settings.batteryDisplay) ? settings.batteryDisplay : 'one';
    batteryPopupCheckbox.checked = settings.batteryPopup === true;
  }).catch((error) => console.error('Failed to load battery settings:', error));
}

if (window.api && typeof window.api.onSelectTab === 'function') {
  window.api.onSelectTab((target) => {
    // "general#battery" opens the tab, then scrolls to the element.
    const [tabName, elementId] = target.split('#');
    const targetBtn = document.querySelector(`.tab-btn[data-tab="${tabName}"]`);
    if (targetBtn) {
      targetBtn.click();
    }
    if (elementId) document.getElementById(elementId)?.scrollIntoView({ block: 'start' });
  });
}

loadSettings();

