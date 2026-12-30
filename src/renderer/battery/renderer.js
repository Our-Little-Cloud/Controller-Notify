const devicesEl = document.getElementById('devices');

// The same symbols as the taskbar number.
const SYMBOLS = { controller: '\uE7FC', headphones: '\uE7F6', mouse: '\uE962' };

function el(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  // As text: names come from the devices, never put them into HTML.
  if (text) node.textContent = text;
  return node;
}

function deviceRow(device) {
  const row = el('li', 'device');
  const symbol = el('span', 'symbol', SYMBOLS[device.kind]);
  symbol.setAttribute('aria-hidden', 'true');

  const known = device.percent != null;
  // The level next to it says the same in text.
  const bar = el('div', 'bar');
  bar.setAttribute('aria-hidden', 'true');
  const fill = el('div', 'fill');
  fill.style.width = `${known ? device.percent : 0}%`;
  if (known && device.percent <= 10) fill.classList.add('critical');
  else if (known && device.percent <= 20) fill.classList.add('low');
  bar.append(fill);

  const percent = known ? `${device.approx ? '~' : ''}${device.percent}%` : '?';
  const level = el('span', 'level', `${device.charging ? '⚡ ' : ''}${percent}`);
  level.setAttribute('aria-label', `${known ? percent : 'unknown level'}${device.charging ? ', charging' : ''}`);

  row.append(symbol, el('span', 'name', device.name), bar, level);
  return row;
}

window.batteryApi.onLevels(({ theme, devices }) => {
  document.documentElement.setAttribute('data-theme', theme);
  devicesEl.replaceChildren(...devices.map(deviceRow));
  devicesEl.hidden = false;
});
