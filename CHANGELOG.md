# Changelog

All notable changes to Controller Notify are documented here.

## [2.0.4] — Controller Buddies

### Added
- **Midnight Black** theme: DualSense black, grey and blue, with a DualSense buddy.

### Changed
- New license: PolyForm Noncommercial 1.0.0 instead of MIT. Free to use, change and share, but not commercially.
- Themes: softer outlines in Pastel Pink, moon yellow buttons in Midnight Dark, screen green in Game Boy, a pink accent in Atomic Purple, blue and gold buttons in Wuchang.
- New tab icons, filled in on the open tab, and switches instead of checkboxes.
- A gamepad buddy for each theme (an Xbox style pad in Pastel Pink, a moonlit gamepad in Midnight Dark, an 8BitDo Zero 2 in Turquoise, a Nintendo 64 pad in Atomic Purple), in the header, theme picker and popups without a picture. It naps on empty screens and when a battery is low.
- The buddy blinks, wears headphones while music plays and cheers on a goal. General → Buddy movement: follow Windows, always or off.
- Song popups take a soft tint from the album cover. The tint and the buddy each have a switch in the Music tab.
- Football popups have a switch each for reminder, kick-off, goals and full-time. History still records them all but goals.
- Test buttons for the goal and song popups.
- Pick a theme from a row of seven small buddies instead of a dropdown.
- Every setting saves as soon as you change it. The Save and Cancel buttons are gone.
- One icon style that follows the theme replaces the emoji in Settings and popups. LIVE is the same red in every theme.
- Pointing at a popup keeps it open. The badge sits above the title instead of over it.
- Easier to read: stronger text contrast in every theme, fewer text sizes, plainer wording.
- Clearing new videos asks first, and removing a channel names it.
- Lighter in the background: the battery number asks Windows about the taskbar buttons every 30 seconds instead of 5 while you stay in the same window.
- A shorter README with pictures. The battery device list moved to `SUPPORTED_DEVICES.md`.

### Fixed
- **Album art:** song popups wait up to about two seconds for a cover that arrives after the title, and covers up to 4 MB show (was 1 MB). Without a cover, a music symbol shows instead of a gamepad.
- The Football tab was blank after opening Channels.
- Checkboxes, history items, team results and the CSV box work with the keyboard.
- Esc in a text field leaves the field instead of closing Settings.

## [2.0.3] — Battery Levels

### Added
- 🔋 **Battery number on the taskbar**, left of the `^`, for your controller, headphones and mouse. Show the lowest level only, one number per type, or nothing (General → Battery). Digits turn orange at 20% and red at 10%, with a bolt while charging. It hides during fullscreen games and videos, and when the taskbar is full.
- Point at the number for a small panel with every device. Left-click opens the battery settings, right-click the tray menu.
- The tray's right-click menu lists each device's level.
- Optional low battery popup at 20% (off by default), with a test button. It warns once, and again only after the device has been above 30%.
- Works with the Flydigi Vader 4 Pro and Direwolf 4 (needs Flydigi Space Station, with its window closed; levels in 20% steps), Bluetooth headphones that report their level to Windows, and the MCHOSE A5 Pro on its receiver. The Apex 4 should work but is untested. The GameSir G7 Pro shows `?`, because it doesn't share its level.

## [2.0.2] — New Videos, Apple Music

### Added
- 🎬 **New Videos:** turn on 🎬 for a channel to get its new long-form uploads (no Shorts, no lives) in a new **Channels → New Videos** tab. Filter by channel, clear the list, and open a video like a stream. The first check lists the last 7 days.
- Optional popups for new videos published in the last 24 hours (General → Behavior, off by default), and an adjustable check interval (20–180 min, default 60).
- The tray's right-click menu shows `🎬 N new videos` and `🔴 N live now`; Check Now also checks new videos.
- A `🎬 Videos` filter in Monitored Channels.
- A Behavior setting to turn 🎬 on for channels you add (by hand or CSV import); off by default.
- 🍎 **Apple Music (Windows app)** as a music player for song popups, with its own tick in the Music tab.

### Changed
- Behavior order: Launch at startup, Open stream in browser, then the popup switches.

### Removed
- The YouTube API key and its Settings section. Live checks always use the free check; a stored key is deleted from the settings file.

## [2.0.1] — G7 Pro Wuchang Theme

### Added
- 🪶 **G7 Pro Wuchang theme** (Blue & Gold): ink-navy background, sky-cyan accents, gold buttons and olive-bronze details, sampled from the GameSir G7 Pro Wuchang: Fallen Feathers controller. Applies to Settings, popups and the music buttons.

## [2.0.0] — Rust & Tauri Rewrite, Music Popups

### Changed
- 🦀 **Rebuilt in Rust and Tauri v2; the Electron app is removed.** About 5 MB of RAM idle (was about 60 MB), a 2 MB installer, and WebView2 windows that exist only while a popup or Settings is open.
- Installer is per-user NSIS with no admin prompt; it downloads WebView2 if it is missing. Settings from 1.x are imported on first start, and the 1.x "start with Windows" entry is replaced.
- New app icon (GameSir G7 Pro). The tray icon is unchanged.
- General tab order: Behavior, then Popup Appearance, then YouTube API.
- Adding a channel shows "<name> added" and stays on the Add tab.

### Added
- 🎵 **Music popups:** a song change in Spotify or Chrome shows the title, artist and album art with Play/Pause and Next buttons. Quiet while the player is in front, never over a fullscreen game, and it waits behind live and goal popups.
- 🎵 **Music tab:** current song with Previous, Play/Pause and Next, the popup switch, popup length and player ticks.
- ⚽ Goal popups, and stream reminders for scheduled YouTube premieres.

### Fixed
- Channels added during a check are no longer lost, and muted channels keep their live status up to date.
- Popup length and custom controller image now follow your settings.
- Clicking a History item opens that stream.
- A football reminder set above 30 minutes now fires on time.
- Live-score matching across dates, team-schedule competitions and statuses, and far fewer ESPN requests.
- The app icon no longer has a white background.

## [1.0.6] — International Football & UEFA Nations League Tracking

### Added
- 🌍 **International Football tracking**: Full support for **UEFA Nations League** (`UNL`), **FIFA World Cup** (`WC`), **UEFA European Championship** (`EC`), and **International Friendlies** (`INT-FR`).
- **Unified International filter chip (`__INTL__`)**: Aggregates all international fixtures across tournaments into one convenient view, alongside a dedicated **Nations League** (`UNL`) chip for focused filtering.
- **National Teams in Favorite Teams**: Bundled 54 UEFA nations + marquee global nations (Brazil, Argentina, Japan, USA, etc.) under the `INTL` category. Users can search, favorite, and pin national teams.
- **ESPN Identity Resolution for National Teams**: Extended directory resolution to `uefa.nations` so national team schedules, live scores, and notifications trigger out-of-the-box.
- **Big Match Flame Badge for International Heavyweights**: Added marquee national teams (France, Germany, Spain, England, Italy, Portugal, Netherlands, Belgium, Brazil, Argentina) to the Big Match heuristic.
- TDD test suite in `tests/footballInternational.test.js` validating provider registries, domain filtering, monitor sweeper, and identity resolution.

## [1.0.5] — Big 5 Cups & Other Cup Category Fix

### Added
- Domestic side cups (FA Cup, Carabao Cup, Copa del Rey, Coppa Italia, DFB-Pokal, DFL-Supercup, Trophée des Champions) automatically included when selecting their respective Big 5 league filters
- Restored **Other Cup** dedicated filter chip to display all domestic side cup fixtures across all nations
- TDD test suite in `tests/footballCupsAndCategories.test.js` validating cup inclusion and category filtering

### Fixed
- Fixed ESPN scoreboard API sweeper error (`Failed to get events endpoint`) caused by unsupported hyphenated date ranges (`dates=YYYYMMDD-YYYYMMDD`), replacing with default scoreboard and calendar single-date querying

## [1.0.4] — Maintenance & Cleanups

### Changed
- Cleanup diff leftovers and dependencies updates

## [1.0.3] — Live Scores & Formatting Update

### Added
- Real-time live scoreboard & minute updates across all matches in the schedule
- Standardized fixture row element order (`Team Name` `Logo` `Score` `Minute` `Score` `Logo` `Team Name`) across Matches and Pinned Fixtures
- Shared monospace font styling (`score-val`) for score display in both Matches and Pinned Fixtures

### Fixed
- Automatic sanitization of legacy local configuration cache containing null kickoff times
- Stale "TBD" display in pinned fixtures auto-repaired on startup

## [1.0.2] — Football Update

### Added
- ⚽ **Football match notifications & schedule** powered by football-data.org v4 (free tier) with optional keyless ESPN "Live Boost" for faster live scores
- New ⚽ Football settings tab with two sub-tabs:
  - **📅 Matches**: 7-day fixture schedule grouped by day, league filter chips, All/Favorites/Live/Finished filter pills, star-to-pin fixtures
  - **⭐ Favorites & Setup**: favorite teams (works keylessly via bundled big-clubs list), pinned fixtures, free API key setup, pre-match reminder timing, Live Boost toggle
- Corner-popup notifications for watched fixtures: pre-match **Reminder**, **Kickoff**, and **Full-time** score
- Big Match flame badge for elite-club clashes
- Football accent colors added to all five themes
- Unified 📜 History tab now shows both stream and fixture events with type badges

### Changed
- OS system notifications fully deprecated — all notifications are sliding corner popups; tray **Check Now** now reports results via popup as well
- Tray tooltip shows the next/live watched fixture

### Fixed
- Adaptive request throttling following the official football-data.org policy response headers (`X-RequestsAvailable`, `X-RequestCounter-Reset`), including bounded retry on HTTP 429

## [1.0.1]

### Fixed
- URL opening behavior in watchlist

## [1.0.0]

### Added
- Initial release: YouTube live monitoring with corner popups, multi-channel watchlist, Google Takeout CSV import, live hub, notification history, five color themes
