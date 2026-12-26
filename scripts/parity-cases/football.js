// Parity cases for src/main/footballManager.js, replayed by src-tauri/src/football/manager.rs.
// No function here reads the clock, so every case is deterministic.

const cases = [];
const add = (fn, name, args, extra) => cases.push({ name: `${fn}: ${name}`, fn, args, ...extra });
const BUG7 = 'bug 7: Big Match compares names with namesMatch, so accents and aliases count';

const team = (name, id = '', crest = '') => ({ id, name, crest });
const fx = (id, home, away, over = {}) => ({
  id,
  kickoffUtc: '2026-08-22T16:30:00Z',
  status: 'scheduled',
  minute: null,
  homeTeam: team(home),
  awayTeam: team(away),
  competition: { code: 'PL', name: 'Premier League' },
  score: { home: null, away: null },
  ...over
});
const fav = (name, id = '', over = {}) => ({ id, name, crest: '', competitionCode: 'PL', ...over });

// ---- normalizeFixture ----
const fdRaw = (over = {}) => ({
  id: 452312,
  utcDate: '2026-08-22T16:30:00Z',
  status: 'TIMED',
  minute: null,
  homeTeam: { id: 57, name: 'Arsenal', crest: 'https://crests.example/57.png' },
  awayTeam: { id: 47, shortName: 'Spurs' },
  competition: { code: 'PL', name: 'Premier League', emblem: 'x' },
  score: { fullTime: { home: null, away: null } },
  ...over
});
for (const status of ['SCHEDULED', 'TIMED', 'IN_PLAY', 'LIVE', 'PAUSED', 'EXTRA_TIME', 'PENALTY_SHOOTOUT',
  'FINISHED', 'AWARDED', 'POSTPONED', 'SUSPENDED', 'CANCELLED', 'scheduled', 'live', 'finished', 'WEIRD', '']) {
  add('normalizeFixture', `status "${status}"`, [fdRaw({ status })]);
}
add('normalizeFixture', 'missing status', [fdRaw({ status: undefined })]);
add('normalizeFixture', 'null', [null]);
add('normalizeFixture', 'empty object', [{}]);
add('normalizeFixture', 'no id', [{ utcDate: '2026-01-01T00:00:00Z' }]);
add('normalizeFixture', 'id null', [fdRaw({ id: null })]);
add('normalizeFixture', 'id zero', [fdRaw({ id: 0 })]);
add('normalizeFixture', 'a string', ['nonsense']);
add('normalizeFixture', 'bare id', [{ id: 'x' }]);
add('normalizeFixture', 'already normalized keeps kickoff, status, score', [
  fx('espn:12345', 'Arsenal', 'Chelsea', { status: 'live', minute: '45', score: { home: 2, away: 1 } })
]);
add('normalizeFixture', 'extra keys dropped', [fx('espn:1', 'A', 'B', { bigMatch: true, watched: true })]);
add('normalizeFixture', 'kickoffUtc wins over utcDate', [fdRaw({ kickoffUtc: '2027-01-01T10:00Z' })]);
add('normalizeFixture', 'empty kickoffUtc falls back to utcDate', [fdRaw({ kickoffUtc: '' })]);
add('normalizeFixture', 'no kickoff at all', [fdRaw({ utcDate: undefined })]);
add('normalizeFixture', 'numeric minute', [fdRaw({ minute: 63 })]);
add('normalizeFixture', 'minute zero', [fdRaw({ minute: 0 })]);
add('normalizeFixture', 'full time score', [fdRaw({ score: { fullTime: { home: 3, away: 0 } } })]);
add('normalizeFixture', 'direct score wins', [fdRaw({ score: { home: 0, away: 2, fullTime: { home: 9, away: 9 } } })]);
add('normalizeFixture', 'score null', [fdRaw({ score: null })]);
add('normalizeFixture', 'score empty', [fdRaw({ score: {} })]);
add('normalizeFixture', 'no teams, no competition', [{ id: 5 }]);
add('normalizeFixture', 'team with empty name and crest', [fdRaw({ homeTeam: { name: '', shortName: '' }, awayTeam: {} })]);
add('normalizeFixture', 'accented team names', [fdRaw({ homeTeam: { name: 'Atlético Madrid' }, awayTeam: { name: '1. FC Köln' } })]);

// ---- name folding and matching ----
const names = [
  'Arsenal', '  Arsenal  FC ', 'Chelsea AFC', 'Valencia CF', 'FC Barcelona', 'AFC Bournemouth', 'FCfc', 'fc', ' fc',
  'Atlético Madrid', 'ATLÉTICO MADRID', 'Bayern München', 'Bayern Mu\u0308nchen', '1. FC Köln', 'Borussia Mönchengladbach',
  'SpVgg Greuther Fürth', 'Rot-Weiß Essen', 'Preußen Münster', 'STRAẞE', 'Saint-Étienne', 'Paris Saint-Germain',
  "Newell's Old Boys", 'Queen`s Park', 'Queen´s Park', 'Queen’s Park', 'St. Pauli', 'A.F.C. Wimbledon',
  'Brighton & Hove Albion', 'Brighton and Hove Albion', 'Club   Atlético\tde  Madrid', 'Real\u00a0Madrid\u00a0CF',
  'Bodø/Glimt', 'Fenerbahçe', 'İstanbul Başakşehir', 'Malmö FF', 'ΟΛΥΜΠΙΑΚΟΣ', '.FC', '-', "'.`", '', null
];
for (const n of names) add('foldName', JSON.stringify(n), [n]);
add('foldName', 'number', [1860]);
for (const n of ['Arsenal FC', 'Chelsea AFC', 'Valencia CF', 'FC Barcelona', ' Arsenal FC ', 'Atlético Madrid', 'fc', '', null]) {
  add('normalizeClubName', JSON.stringify(n), [n]);
}

const pairs = [
  ['FC Bayern München', 'Bayern Munich'], ['Bayern München', 'Bayern Munich'], ['Bayern', 'FC Bayern'],
  ['Real Madrid CF', 'Real Madrid'], ['RCD Espanyol de Barcelona', 'Espanyol'], ['Athletic Club', 'Athletic Bilbao'],
  ['Wolverhampton Wanderers', 'Wolves'], ['Internazionale', 'Inter Milan'], ['Inter', 'Internazionale'],
  ['Paris Saint-Germain', 'PSG'], ['Bayer 04 Leverkusen', 'Bayer Leverkusen'], ['Atlético Madrid', 'Club Atlético de Madrid'],
  ['Brighton & Hove Albion', 'Brighton'], ['Man Utd', 'Manchester United'], ['Leeds', 'Leeds United'],
  ['Deportivo Alavés', 'Alaves'], ['1. FC Köln', '1 FC Koln'], ['St. Pauli', 'St Pauli'], ['Rot-Weiß Essen', 'Rot Weiss Essen'],
  ['FC Barcelona', 'RCD Espanyol de Barcelona'], ['FC Barcelona', 'Barcelona'], ['Real Madrid', 'Atlético Madrid'],
  ['Arsenal', 'Chelsea'], ['AC Milan', 'Inter Milan'], ['Manchester United', 'Manchester City'],
  ['Espanyol', 'RCD Espanyol de Barcelona'], ['Arsenal', 'Arsenal'], ['', ''], [null, 'Bayern Munich'], ['Arsenal', null],
  ['...', '---'], ['FC', 'FC']
];
for (const [a, b] of pairs) add('namesMatch', `${a} / ${b}`, [a, b]);

// ---- favorite teams ----
const arsenal = fav('Arsenal', '57');
const keyless = [fav('Arsenal'), fav('Chelsea FC')];
const resolved = fav('Arsenal', '', { espnSlug: 'eng.1', espnTeamId: '359' });
add('addFavoriteTeam', 'to empty list with numeric id', [[], { id: 57, name: 'Arsenal', crest: 'c', competitionCode: 'PL' }]);
add('addFavoriteTeam', 'name only', [[], { name: 'Arsenal' }]);
add('addFavoriteTeam', 'id only', [[], { id: 0 }]);
add('addFavoriteTeam', 'extra keys dropped', [[], { id: '1', name: 'A', espnSlug: 'eng.1' }]);
add('addFavoriteTeam', 'dedupe by id', [[arsenal], { id: '57', name: 'Arsenal FC', crest: '', competitionCode: 'PL' }]);
add('addFavoriteTeam', 'keyless dedupe ignores case and suffix', [keyless, { id: '', name: 'chelsea' }]);
add('addFavoriteTeam', 'keyless replaces entry that has espn identity', [[resolved], { name: 'arsenal fc' }]);
add('addFavoriteTeam', 'keyless append keeps other entries intact', [[resolved], { name: 'Liverpool' }]);
add('addFavoriteTeam', 'keyless dedupe does not fold accents', [[fav('Atlético Madrid')], { name: 'Atletico Madrid' }]);
add('addFavoriteTeam', 'id team does not dedupe by name', [keyless, { id: '57', name: 'Arsenal' }]);
add('addFavoriteTeam', 'list is null', [null, { name: 'Arsenal' }]);
add('addFavoriteTeam', 'empty team throws', [[], {}]);
add('addFavoriteTeam', 'empty name throws', [[], { name: '' }]);
add('addFavoriteTeam', 'null team throws', [[], null]);

add('removeFavoriteTeam', 'by id', [[arsenal, fav('Chelsea', '61')], '57']);
add('removeFavoriteTeam', 'unknown id', [[arsenal], '999']);
add('removeFavoriteTeam', 'by name, case and suffix', [keyless, 'CHELSEA']);
add('removeFavoriteTeam', 'by name with suffix', [keyless, 'Arsenal AFC']);
add('removeFavoriteTeam', 'keeps espn identity on survivors', [[resolved, fav('Chelsea')], 'Chelsea']);
add('removeFavoriteTeam', 'empty identifier', [keyless, '']);
add('removeFavoriteTeam', 'null identifier', [keyless, null]);
add('removeFavoriteTeam', 'list is null', [null, 'x']);

// ---- pinned fixtures ----
const pin = fx('espn:1', 'Arsenal', 'Chelsea');
add('togglePinnedFixture', 'pin', [[], pin]);
add('togglePinnedFixture', 'unpin', [[pin], pin]);
add('togglePinnedFixture', 'pin second keeps first', [[pin], fx('espn:2', 'Liverpool', 'Everton')]);
add('togglePinnedFixture', 'numeric id normalizes to string', [[], fdRaw()]);
add('togglePinnedFixture', 'numeric id unpins the string pin', [[fx('452312', 'Arsenal', 'Spurs')], fdRaw()]);
add('togglePinnedFixture', 'extra keys stripped on pin', [[], { ...pin, bigMatch: true }]);
add('togglePinnedFixture', 'cancelled fixture pinned raw', [[], { id: 'c1', status: 'CANCELLED', note: 'keep' }]);
add('togglePinnedFixture', 'list is null', [null, pin]);
add('togglePinnedFixture', 'null throws', [[], null]);
add('togglePinnedFixture', 'no id throws', [[], { utcDate: 'x' }]);
add('togglePinnedFixture', 'empty id throws', [[], { id: '' }]);

const live = fx('espn:1', 'Arsenal', 'Chelsea', { status: 'live', minute: "12'", score: { home: 1, away: 0 }, kickoffUtc: '2026-08-22T17:00Z' });
const bare = { id: 'old', kickoffUtc: null, homeTeam: team('FC Bayern München'), awayTeam: team('BVB'), viaFavorite: 'x' };
add('repairPinnedFixtures', 'match by id updates status and score, keeps kickoff', [[pin], [live]]);
add('repairPinnedFixtures', 'match by names fills missing kickoff and keeps extra keys', [
  [bare], [fx('espn:9', 'Bayern Munich', 'BVB', { status: 'finished', score: { home: 2, away: 2 } })]
]);
add('repairPinnedFixtures', 'swapped sides do not match', [[bare], [fx('espn:9', 'BVB', 'Bayern Munich')]]);
add('repairPinnedFixtures', 'no match', [[pin], [fx('espn:2', 'Liverpool', 'Everton')]]);
add('repairPinnedFixtures', 'null score and minute keep the pin values', [
  [fx('espn:1', 'Arsenal', 'Chelsea', { status: 'live', minute: "70'", score: { home: 3, away: 3 } })],
  [fx('espn:1', 'Arsenal', 'Chelsea')]
]);
add('repairPinnedFixtures', 'pin without minute or score', [
  [{ id: 'espn:1', homeTeam: team('Arsenal'), awayTeam: team('Chelsea') }],
  [fx('espn:1', 'Arsenal', 'Chelsea', { kickoffUtc: null, status: '' })]
]);
add('repairPinnedFixtures', 'null entries', [[null, pin], [null, live]]);
add('repairPinnedFixtures', 'schedule not an array', [[pin], null]);
add('repairPinnedFixtures', 'pins not an array', [null, [live]]);

// ---- watched fixtures ----
const watched = fx('452312', 'Arsenal', 'Tottenham Hotspur', {
  homeTeam: team('Arsenal', '57'), awayTeam: team('Tottenham Hotspur', '47')
});
const bayern = fx('espn:3', 'FC Bayern München', 'Borussia Dortmund');
add('isWatchedFixture', 'favorite id', [watched, [fav('Other', '57')], []]);
add('isWatchedFixture', 'favorite numeric id', [watched, [{ id: 47, name: 'Other' }], []]);
add('isWatchedFixture', 'keyless favorite name', [watched, [fav('arsenal fc')], []]);
add('isWatchedFixture', 'other favorite', [watched, [fav('Chelsea')], []]);
add('isWatchedFixture', 'alias favorite', [bayern, [fav('Bayern Munich')], []]);
add('isWatchedFixture', 'pinned', [watched, [], [watched]]);
add('isWatchedFixture', 'nothing watched', [watched, [], []]);
add('isWatchedFixture', 'null fixture', [null, [fav('Arsenal')], []]);
add('isWatchedFixture', 'empty id', [fx('', 'Arsenal', 'Chelsea'), [fav('Arsenal')], []]);
add('isWatchedFixture', 'empty favorite id never matches empty side id', [fx('1', 'A', 'B'), [fav('C')], []]);

// ---- Big Match ----
const big = (home, away, extra) => add('isBigMatch', `${home} v ${away}`, [fx('1', home, away)], extra);
for (const [h, a] of [
  ['Real Madrid', 'Manchester City'], ['Arsenal', 'Brentford'], ['Brentford', 'Arsenal'], ['France', 'Germany'],
  ['Brazil', 'Argentina'], ['Armenia', 'Montenegro'], ['Chelsea FC', 'Liverpool FC'], ['ARSENAL', 'chelsea'],
  ['AC Milan', 'Inter Milan'], ['Paris Saint-Germain', 'PSG'], ['', 'Arsenal'], ['FC Barcelona', 'Real Madrid'],
  ['RCD Espanyol de Barcelona', 'Real Madrid']
]) big(h, a);
for (const [h, a] of [
  ['Atlético Madrid', 'Real Madrid'], ['Internazionale', 'AC Milan'], ['Bayern München', 'Borussia Dortmund'],
  ['Paris Saint Germain', 'Marseille'], ['Man City', 'Man Utd'], ['Tottenham', 'Arsenal'],
  ['Club Atlético de Madrid', 'Sevilla'], ['FC Bayern', 'RB Leipzig']
]) big(h, a, { intended: BUG7, rustExpected: true });
add('isBigMatch', 'null', [null]);
add('isBigMatch', 'no teams', [{ id: '1' }]);
add('isBigMatch', 'one team', [{ id: '1', homeTeam: team('Arsenal') }]);

// ---- searchBigClubs ----
const club = (name, competitionCode, elite = false) => ({ name, competitionCode, elite });
const clubs = [
  club('Arsenal', 'PL', true), club('Aston Villa', 'PL'), club('Alavés', 'PD'), club('Atlético Madrid', 'PD', true),
  club('Real Madrid', 'PD', true), club('1. FC Köln', 'BL1'), club('England', 'INTL', true)
];
add('searchBigClubs', 'substring', [clubs, 'real madrid']);
add('searchBigClubs', 'case and padding', [clubs, '  ARS  ']);
add('searchBigClubs', 'accented query', [clubs, 'ATLÉ']);
add('searchBigClubs', 'unaccented query does not fold', [clubs, 'atle']);
add('searchBigClubs', 'punctuation', [clubs, '1. f']);
add('searchBigClubs', 'empty query', [clubs, '']);
add('searchBigClubs', 'blank query', [clubs, '   ', {}]);
add('searchBigClubs', 'null query', [clubs, null]);
add('searchBigClubs', 'competition only', [clubs, '', { competitionCode: 'PL' }]);
add('searchBigClubs', 'competition and query', [clubs, 'eng', { competitionCode: 'INTL' }]);
add('searchBigClubs', 'wrong competition', [clubs, 'arsenal', { competitionCode: 'PD' }]);
add('searchBigClubs', 'no hit', [clubs, 'zzz']);

module.exports = { module: 'src/main/footballManager.js', cases };
