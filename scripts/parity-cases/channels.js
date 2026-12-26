// Parity cases for src/main/channelManager.js. Every channel, id and CSV row here is made up;
// the CSV rows follow the shape of a Google Takeout subscriptions.csv.
const c = (fn, name, ...args) => ({ name, fn, args });

const UC_A = 'UCaaaaaaaaaaaaaaaaaaaaaa'; // 24 chars, a valid-looking channel id
const UC_B = 'UCbbbbbbbbbbbbbbbbbbbb_b';
const UC_C = 'UCcccccccccccccccccccc-c';

const TAKEOUT_HEADER = 'Channel Id,Channel Url,Channel Title';
const row = (id, title) => `${id},http://www.youtube.com/channel/${id},${title}`;

const list = [
  { id: UC_A, handle: '@AlphaPlays', url: 'https://www.youtube.com/@AlphaPlays', title: 'Alpha', enabled: true, isLive: true, lastLiveVideoId: 'vidA1', avatar: 'https://example.invalid/a.png' },
  { id: UC_B, handle: '', url: `https://www.youtube.com/channel/${UC_B}`, title: 'Beta', enabled: false, isLive: false, lastLiveVideoId: null },
  { id: '@gamma', handle: '@Gamma', url: 'https://www.youtube.com/@Gamma', title: 'Gamma', enabled: true, customField: 42 },
];

module.exports = {
  module: 'src/main/channelManager.js',
  cases: [
    // normalizeChannel
    c('normalizeChannel', 'null input', null),
    c('normalizeChannel', 'empty object', {}),
    c('normalizeChannel', 'non-object string input', 'abc'),
    c('normalizeChannel', 'url with handle', { url: 'https://youtube.com/@VanTung' }),
    c('normalizeChannel', 'standalone handle', { handle: '@prostreamer' }),
    c('normalizeChannel', 'handle without @', { handle: 'nostreamer' }),
    c('normalizeChannel', 'handle url with path, query and fragment', { url: 'https://www.youtube.com/@Some.One_9/streams?x=1#t' }),
    c('normalizeChannel', 'url that is a bare @handle', { url: '@bare' }),
    c('normalizeChannel', 'UC id only builds channel url', { id: UC_A }),
    c('normalizeChannel', 'short UC id is treated as a handle', { id: 'UC12345' }),
    c('normalizeChannel', 'id that is an @handle', { id: '@idhandle' }),
    c('normalizeChannel', 'takeout-style aliases', { channelId: UC_B, channelUrl: `http://www.youtube.com/channel/${UC_B}`, channelTitle: 'Beta Builds' }),
    c('normalizeChannel', 'primary keys win over aliases', { id: UC_A, channelId: UC_B, title: 'Primary', channelTitle: 'Alias' }),
    c('normalizeChannel', 'empty strings fall through to aliases', { id: '', channelId: UC_C, title: '', channelTitle: 'From Alias' }),
    c('normalizeChannel', 'non-http url is rebuilt from the handle', { url: 'www.youtube.com/@NoScheme', handle: '@Explicit' }),
    c('normalizeChannel', 'non-http url without handle or id', { url: 'youtube.com/c/legacy' }),
    c('normalizeChannel', 'title with entities and mojibake', { id: UC_A, title: 'CafÃ© &amp; Friends' }),
    c('normalizeChannel', 'enabled false is kept, other falsy values enable', { id: UC_A, enabled: false }),
    c('normalizeChannel', 'enabled 0 still enables', { id: UC_A, enabled: 0 }),
    c('normalizeChannel', 'isLive is coerced to boolean', { id: UC_A, isLive: 'yes' }),
    c('normalizeChannel', 'avatar and lastLiveVideoId kept', { id: UC_A, avatar: 'https://example.invalid/x.jpg', lastLiveVideoId: 'abc' }),
    c('normalizeChannel', 'currentStream titles sanitized and channelTitle defaulted', { id: UC_A, title: 'Alpha', currentStream: { videoId: 'v1', title: 'Night &amp; Day', viewers: 10 } }),
    c('normalizeChannel', 'currentStream keeps its own channelTitle', { id: UC_A, currentStream: { videoId: 'v1', title: 'T', channelTitle: 'Own &lt;Name&gt;' } }),
    c('normalizeChannel', 'currentStream with null title', { id: UC_A, currentStream: { videoId: 'v1', title: null } }),
    c('normalizeChannel', 'currentStream that is a string is kept', { id: UC_A, currentStream: 'weird' }),
    c('normalizeChannel', 'currentStream false becomes null', { id: UC_A, currentStream: false }),
    c('normalizeChannel', 'everything empty but title', { title: 'Only Title' }),

    // parseSubscriptionsCsv
    c('parseSubscriptionsCsv', 'null content', null),
    c('parseSubscriptionsCsv', 'number content', 42),
    c('parseSubscriptionsCsv', 'empty content', ''),
    c('parseSubscriptionsCsv', 'whitespace and blank lines only', '   \n\n  \r\n'),
    c('parseSubscriptionsCsv', 'header only', TAKEOUT_HEADER),
    c('parseSubscriptionsCsv', 'standard takeout export', [TAKEOUT_HEADER, row(UC_A, 'Alpha Plays'), row(UC_B, 'Beta Builds'), row(UC_C, 'Gamma Radio')].join('\n')),
    c('parseSubscriptionsCsv', 'CRLF line endings and trailing newline', [TAKEOUT_HEADER, row(UC_A, 'Alpha'), row(UC_B, 'Beta'), ''].join('\r\n')),
    c('parseSubscriptionsCsv', 'UTF-8 BOM before the header', '\uFEFF' + [TAKEOUT_HEADER, row(UC_A, 'Alpha')].join('\n')),
    c('parseSubscriptionsCsv', 'quoted title with comma and escaped quotes', [TAKEOUT_HEADER, `${UC_A},http://www.youtube.com/channel/${UC_A},"Alpha, ""The"" Streamer"`].join('\n')),
    c('parseSubscriptionsCsv', 'handle url in the url column', [TAKEOUT_HEADER, `UC1234567890abcdef,https://www.youtube.com/@streamer,"Awesome Gamer, Live"`].join('\n')),
    c('parseSubscriptionsCsv', 'blank lines and padded cells', [TAKEOUT_HEADER, '', `  ${UC_A} ,  http://www.youtube.com/channel/${UC_A}  , Alpha  `, '   ', row(UC_B, 'Beta')].join('\n')),
    c('parseSubscriptionsCsv', 'row with only a title is skipped', [TAKEOUT_HEADER, ',,Lonely Title', row(UC_A, 'Alpha')].join('\n')),
    c('parseSubscriptionsCsv', 'row of empty cells is skipped', [TAKEOUT_HEADER, ',,', ' , , '].join('\n')),
    c('parseSubscriptionsCsv', 'missing url and title columns', [TAKEOUT_HEADER, UC_A, `${UC_B},`].join('\n')),
    c('parseSubscriptionsCsv', 'extra columns are ignored', ['Channel Id,Channel Url,Channel Title,Subscribed At', `${row(UC_A, 'Alpha')},2024-01-01`].join('\n')),
    c('parseSubscriptionsCsv', 'reordered columns found by name', ['Channel Title,Channel Url,Channel Id', `Alpha,http://www.youtube.com/channel/${UC_A},${UC_A}`].join('\n')),
    c('parseSubscriptionsCsv', 'alternative header names', ['Name,Link,ID', `Alpha,https://www.youtube.com/@alpha,${UC_A}`].join('\n')),
    c('parseSubscriptionsCsv', 'localized header without known words uses default positions', ['Kanał,Adres,Tytuł', row(UC_A, 'Alpha')].join('\n')),
    c('parseSubscriptionsCsv', 'no header: first data row with /channel/ is mistaken for a header', [row(UC_A, 'Alpha'), row(UC_B, 'Beta')].join('\n')),
    c('parseSubscriptionsCsv', 'no header: rows without header words', ['XXAAA,https://www.youtube.com/@AAA,Alpha', 'XXBBB,https://www.youtube.com/@BBB,Beta'].join('\n')),
    c('parseSubscriptionsCsv', 'unterminated quote swallows the rest of the row', [TAKEOUT_HEADER, `${UC_A},"http://www.youtube.com/channel/${UC_A},Alpha`].join('\n')),
    c('parseSubscriptionsCsv', 'title with entities and mojibake', [TAKEOUT_HEADER, row(UC_A, 'Rock &amp; Roll CafÃ©')].join('\n')),
    c('parseSubscriptionsCsv', 'duplicate rows are both kept', [TAKEOUT_HEADER, row(UC_A, 'Alpha'), row(UC_A, 'Alpha')].join('\n')),
    c('parseSubscriptionsCsv', 'later id-like header overrides earlier', ['Channel Id,Channel Url,Channel Title,Video Id', `${row(UC_A, 'Alpha')},vid123`].join('\n')),

    // addChannelToList
    c('addChannelToList', 'add to empty list', [], { id: UC_A, handle: '@AlphaPlays', title: 'Alpha' }),
    c('addChannelToList', 'non-array list starts fresh', null, { id: UC_A }),
    c('addChannelToList', 'add a new channel at the end', list, { url: 'https://www.youtube.com/@Delta' }),
    c('addChannelToList', 'duplicate id updates and keeps live state', list, { id: UC_A, title: 'Alpha Renamed', isLive: false, lastLiveVideoId: 'other' }),
    c('addChannelToList', 'duplicate handle matches case-insensitively', list, { handle: '@GAMMA', title: 'Gamma Upper' }),
    c('addChannelToList', 'duplicate url matches case-insensitively', list, { url: `HTTPS://WWW.YOUTUBE.COM/CHANNEL/${UC_B}` }),
    c('addChannelToList', 'existing without live fields loses them', [{ id: UC_C, title: 'Old', extra: 'kept' }], { id: UC_C, title: 'New' }),
    c('addChannelToList', 'null channel throws', list, null),
    c('addChannelToList', 'empty channel throws', list, {}),

    // removeChannelFromList
    c('removeChannelFromList', 'remove by id', list, UC_A),
    c('removeChannelFromList', 'remove by handle, any case', list, '@gamma'),
    c('removeChannelFromList', 'remove by url, any case', list, `https://www.youtube.com/channel/${UC_B.toLowerCase()}`),
    c('removeChannelFromList', 'id match is case-sensitive', list, UC_A.toLowerCase()),
    c('removeChannelFromList', 'unknown identifier keeps all', list, '@nobody'),
    c('removeChannelFromList', 'empty identifier returns list unchanged', list, ''),
    c('removeChannelFromList', 'entries without handle or url', [{ id: 'x' }, { id: 'y' }], 'x'),

    // toggleChannelEnabled
    c('toggleChannelEnabled', 'explicit disable by id', list, UC_A, false),
    c('toggleChannelEnabled', 'explicit enable by handle', list, '@GAMMA', true),
    c('toggleChannelEnabled', 'flip when enabled is omitted', list, UC_B),
    c('toggleChannelEnabled', 'flip a channel with no enabled field', [{ id: 'x' }], 'x'),
    c('toggleChannelEnabled', 'unknown identifier changes nothing', list, '@nobody', false),
    c('toggleChannelEnabled', 'empty identifier returns list unchanged', list, '', false),

    // migrateChannelsStore
    c('migrateChannelsStore', 'empty store', {}),
    c('migrateChannelsStore', 'legacy id and handle url', { channelId: 'UC_legacy_123', channelUrl: 'https://youtube.com/@oldStreamer', channels: [] }),
    c('migrateChannelsStore', 'legacy url only', { channelUrl: 'https://www.youtube.com/@onlyUrl' }),
    c('migrateChannelsStore', 'legacy url with trailing slash', { channelUrl: 'https://www.youtube.com/@slashy/' }),
    c('migrateChannelsStore', 'legacy channel url', { channelUrl: `https://www.youtube.com/channel/${UC_A}` }),
    c('migrateChannelsStore', 'legacy id only', { channelId: UC_B }),
    c('migrateChannelsStore', 'existing channels win over legacy', { channelId: 'UC_legacy', channels: [{ id: 'UC_new_1', title: 'New Channel' }] }),
    c('migrateChannelsStore', 'non-array channels with legacy id', { channelId: UC_C, channels: 'oops' }),
    c('migrateChannelsStore', 'existing channels are returned untouched', { channels: list }),
  ],
};
