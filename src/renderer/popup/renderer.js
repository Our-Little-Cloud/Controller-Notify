const controllerImage = document.getElementById('controllerImage');
const streamTitle = document.getElementById('streamTitle');
const channelName = document.getElementById('channelName');
const progressFill = document.getElementById('progressFill');
const popup = document.getElementById('popup');
const liveBadge = document.querySelector('.live-badge');

const popupCloseBtn = document.getElementById('popupCloseBtn');
const musicControls = document.getElementById('musicControls');

const FOOTBALL_SVG = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="M12 7l4 3-1.5 5h-5L8 10z"/><path d="M12 2v5M20.5 9.5L16 10M3.5 9.5L8 10M6 21l3.5-6M18 21l-3.5-6"/></svg>';

let autoHideTimer = null;
let hideAt = 0;
let remaining = 0;
let paused = false;
let currentVideoId = null;
let currentNotificationType = null;

const savedTheme = localStorage.getItem('appTheme') || 'pink';
document.documentElement.setAttribute('data-theme', savedTheme);

window.popupApi.onStreamData((data) => {
  const activeTheme = data.theme || localStorage.getItem('appTheme') || 'pink';
  document.documentElement.setAttribute('data-theme', activeTheme);
  currentNotificationType = data ? data.type : null;
  // Picks the symbol shown when there is no picture.
  controllerImage.dataset.kind = data.type || 'live';
  liveBadge.classList.toggle('live', !data.type);
  musicControls.hidden = data.type !== 'music';
  document.getElementById('musicBuddy').hidden = data.type !== 'music' || data.buddy === false;
  setBuddyMotion(data.buddyMotion);

  if (data.type === 'music') {
    renderMusicPopup(data);
    startProgressAnimation(data.autoHideDuration);
    return;
  }

  if (data.type === 'football') {
    renderFootballPopup(data);
    startProgressAnimation(data.autoHideDuration);
    return;
  }

  if (data.type === 'battery') {
    renderBatteryPopup(data);
    startProgressAnimation(data.autoHideDuration);
    return;
  }

  if (data.videoId) currentVideoId = data.videoId;
  if (data.title) streamTitle.textContent = data.title;
  if (data.channelTitle) channelName.textContent = data.channelTitle;
  if (data.type === 'video') liveBadge.textContent = 'NEW VIDEO';

  // The app fills in the stored image (possibly empty); music popups send it empty so the art shows.
  const customImage = data.controllerImage;
  setPopupImage(customImage || data.thumbnail, customImage ? 'Custom controller' : 'Stream thumbnail');
  
  startProgressAnimation(data.autoHideDuration);
});

function setPopupImage(src, alt) {
  if (src) {
    // Set src as a property: thumbnails come from scraped pages, so never interpolate into HTML.
    const img = document.createElement('img');
    img.src = src;
    img.alt = alt;
    img.addEventListener('error', () => { if (img.isConnected) setPopupImage(''); });
    controllerImage.classList.add('has-img');
    controllerImage.replaceChildren(img);
  } else {
    controllerImage.classList.remove('has-img');
    controllerImage.innerHTML = '';
  }
}

// Song popups come from Tauri only; a new song re-renders this window and restarts the timer.
function renderMusicPopup(data) {
  currentVideoId = null;
  liveBadge.textContent = 'NOW PLAYING';
  streamTitle.textContent = data.title || '';
  channelName.textContent = data.channelTitle || '';
  popup.classList.remove('tinted');
  setPopupImage(data.thumbnail, 'Album art');
  const img = controllerImage.querySelector('img');
  if (img && data.tint !== false) img.addEventListener('load', () => tintFromArt(img));
}

// Gives the popup a soft tint in the cover's main colour. The theme sets how light it is, so
// the text stays readable. Grey covers keep the plain theme.
function tintFromArt(img) {
  // A newer song may have replaced this cover.
  if (!img.isConnected) return;
  const size = 24;
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = size;
  const ctx = canvas.getContext('2d');
  ctx.drawImage(img, 0, 0, size, size);
  const { data } = ctx.getImageData(0, 0, size, size);
  // Colourful pixels vote for their hue: averaging would turn a mixed cover brown.
  const votes = new Array(12).fill(0);
  let total = 0;
  for (let i = 0; i < data.length; i += 4) {
    const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
    const max = Math.max(r, g, b);
    const chroma = max - Math.min(r, g, b);
    if (chroma < 24) continue;
    const sector = max === r ? ((g - b) / chroma + 6) % 6 : max === g ? (b - r) / chroma + 2 : (r - g) / chroma + 4;
    votes[Math.round(sector * 2) % 12] += chroma;
    total += chroma;
  }
  if (total / (size * size) < 8) return;
  popup.style.setProperty('--tint-hue', votes.indexOf(Math.max(...votes)) * 30);
  popup.classList.add('tinted');
}

musicControls.addEventListener('click', (e) => {
  // The buttons control the player and keep the popup open.
  e.stopPropagation();
  const btn = e.target.closest('.music-btn');
  if (btn && window.popupApi.musicControl) window.popupApi.musicControl(btn.dataset.action);
});

function renderFootballPopup(data) {
  currentVideoId = null;
  if (data.eventType === 'goal') controllerImage.dataset.kind = 'goal';
  else controllerImage.innerHTML = FOOTBALL_SVG;

  const eventLabel = data.eventType === 'reminder' ? 'STARTS SOON'
    : data.eventType === 'fulltime' ? 'FULL-TIME'
      : data.eventType === 'goal' ? `GOAL${data.minute ? ` · ${data.minute}` : ''}`
        : data.minute ? `LIVE · ${data.minute}` : 'KICKED OFF';

  if (liveBadge) liveBadge.textContent = eventLabel;
  if (data.reminderMinutes && data.eventType === 'reminder') {
    liveBadge.textContent = `IN ${data.reminderMinutes} MIN`;
  }

  streamTitle.textContent = `${data.homeName} vs ${data.awayName}`;
  const score = data.scoreHome != null ? ` ${data.scoreHome} - ${data.scoreAway} ` : '';
  channelName.textContent = `${data.competitionCode || 'FOOTBALL'}${score}`;
  channelName.classList.add('football-popup-meta');
}

function renderBatteryPopup(data) {
  currentVideoId = null;
  liveBadge.textContent = 'LOW BATTERY';
  streamTitle.textContent = data.title || '';
  channelName.textContent = data.channelTitle || '';
}

function startProgressAnimation(autoHideDuration) {
  const duration = autoHideDuration > 0 ? autoHideDuration : 10000;
  progressFill.style.animation = 'none';
  progressFill.offsetHeight;
  progressFill.style.animation = `progressFill ${duration}ms linear forwards`;
  
  remaining = duration;
  if (paused) progressFill.style.animationPlayState = 'paused';
  else resumeAutoHide();
}

function resumeAutoHide() {
  clearTimeout(autoHideTimer);
  hideAt = Date.now() + remaining;
  progressFill.style.animationPlayState = 'running';
  autoHideTimer = setTimeout(() => window.popupApi.sendClosePopup(), remaining);
}

// Pointing at the popup keeps it open. Only a real move counts: the popup can slide in under
// a pointer that is standing still.
popup.addEventListener('mousemove', (e) => {
  if (paused || (e.movementX === 0 && e.movementY === 0)) return;
  paused = true;
  clearTimeout(autoHideTimer);
  remaining = Math.max(0, hideAt - Date.now());
  progressFill.style.animationPlayState = 'paused';
});

popup.addEventListener('mouseleave', () => {
  if (!paused) return;
  paused = false;
  resumeAutoHide();
});

if (popupCloseBtn) {
  popupCloseBtn.addEventListener('click', (e) => {
    e.stopPropagation();
    window.popupApi.sendClosePopup();
  });
}

popup.addEventListener('click', (e) => {
  if (e.target.closest('#popupCloseBtn') || e.target.closest('.popup-close-btn')) {
    return;
  }
  window.popupApi.sendClickStream(currentVideoId, currentNotificationType);
});

document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    window.popupApi.sendClosePopup();
  }
});