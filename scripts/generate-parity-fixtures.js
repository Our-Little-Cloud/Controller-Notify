// Runs the Electron (JS) reference functions over the cases in scripts/parity-cases/*.js and
// writes tests/fixtures/parity/<name>.json. The Rust port replays these files in `cargo test`.
//
// A case file exports { module: 'src/main/x.js', cases: [{ name, fn, args, intended?, rustExpected? }] }.
// `intended` marks a known JS bug the Rust port fixes on purpose; `rustExpected` is then what Rust
// must return instead of the recorded JS result.
// Usage: node scripts/generate-parity-fixtures.js
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const casesDir = path.join(__dirname, 'parity-cases');
const outDir = path.join(root, 'tests', 'fixtures', 'parity');
fs.mkdirSync(outDir, { recursive: true });

for (const file of fs.readdirSync(casesDir).filter((f) => f.endsWith('.js')).sort()) {
  const { module: modPath, cases } = require(path.join(casesDir, file));
  const mod = require(path.join(root, modPath));
  const out = cases.map((c) => {
    const fn = mod[c.fn];
    if (typeof fn !== 'function') throw new Error(`${file}: "${c.fn}" is not exported by ${modPath}`);
    const entry = { name: c.name, fn: c.fn, args: c.args };
    try {
      // Clone so a function that mutates its input can't change the recorded args.
      const result = fn(...structuredClone(c.args));
      entry.expected = result === undefined ? null : result;
    } catch (e) {
      entry.throws = e.message;
    }
    if (c.intended) Object.assign(entry, { intended: c.intended, rustExpected: c.rustExpected });
    return entry;
  });
  fs.writeFileSync(path.join(outDir, file.replace(/\.js$/, '.json')), JSON.stringify(out, null, 2) + '\n');
  console.log(`${file}: ${out.length} cases`);
}
