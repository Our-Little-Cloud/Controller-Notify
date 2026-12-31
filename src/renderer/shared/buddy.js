// The buddy blinks now and then. A timer, not an endless animation, so an open window stays idle.
const BLINK_MS = 160;

// "windows" follows its animation setting. The pages' styles read data-motion.
function setBuddyMotion(mode) {
  const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;
  document.documentElement.dataset.motion = mode === 'always' || (mode !== 'off' && !reduced) ? 'on' : 'off';
}

function nextBlink() {
  setTimeout(blink, 3000 + Math.random() * 4000);
}

async function blink() {
  nextBlink();
  const root = document.documentElement;
  if (document.hidden || root.dataset.motion !== 'on') return;
  // Loaded first, or the buddy would vanish for a moment.
  const image = new Image();
  image.src = `../shared/buddies/${root.dataset.theme || 'pink'}-blink.svg`;
  try {
    await image.decode();
  } catch (error) {
    console.error('Failed to load the blinking buddy:', error);
    return;
  }
  root.classList.add('blink');
  setTimeout(() => root.classList.remove('blink'), BLINK_MS);
}

nextBlink();
