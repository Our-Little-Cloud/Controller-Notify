<div align="center">

# 🎮 Controller Notify

### *Never miss your favorite YouTube live streams again!*

A charming, ultra-lightweight Windows desktop companion that quietly sits in your system tray and pops up cute, retro-styled corner notifications the exact second your favorite channels go **LIVE**.

![Windows Support](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-blue?style=for-the-badge&logo=windows)
![Zero API Key Required](https://img.shields.io/badge/Setup-0--Quota%20Free%20API-success?style=for-the-badge&logo=youtube)
![5 Retro Themes](https://img.shields.io/badge/Themes-5%20Retro%20Styles-purple?style=for-the-badge&logo=nintendo-switch)
![License MIT](https://img.shields.io/badge/License-MIT-pink?style=for-the-badge)

[📥 Download Latest Installer](../../releases) • [✨ Key Features](#-key-features) • [🎨 Retro Themes](#-5-retro-color-themes) • [🚀 Quick Start Guide](#-quick-start-guide) • [❓ FAQ](#-frequently-asked-questions)

---

</div>

> [!NOTE]
> **No Google Cloud API Key Required!** Controller Notify comes with built-in **0-Quota Free Monitoring**, allowing you to watch as many channels as you want completely free of charge out of the box!

---

## Key Features

### 🎵 Music Popups & Controls
- When the song changes in Spotify or Chrome, a corner popup shows the title, artist and album art, with Play/Pause and Next buttons.
- The **Music** tab shows the current song with Previous, Play/Pause and Next, and lets you pick which players pop up and for how long.
- Popups stay quiet while the player is the window in front, and never interrupt a live or goal popup.

### 🔋 Battery Levels on the Taskbar
- See the battery of your controller, headphones and mouse next to the clock: the lowest one only, or one number per type.
- Point at the number for a small panel with every device, or right-click the tray icon for the same levels.
- Optional popup when a battery drops to 20%.

| Device | Battery level |
| :--- | :--- |
| Flydigi Vader 4 Pro, Direwolf 4 | ✅ In 20% steps. Needs Flydigi Space Station installed, with its window closed |
| Flydigi Apex 4 | Should work the same way, not tested yet |
| Bluetooth headphones (tested: Sony WH-1000XM5) | ✅ If they report their level to Windows |
| MCHOSE A5 Pro (2.4 GHz receiver) | ✅ |
| GameSir G7 Pro | Shown as `?`: it doesn't share its level |

### ⚡ 0-Quota Free Monitoring
- Watch **unlimited channels** without creating Google Cloud developer projects or pasting API keys.
- Intelligent background checking with zero impact on network pacing or quota limits.

### 🎨 6 Color Themes
- Personalize your experience with custom retro themes: **Pastel Pink**, **Midnight Dark**, **Turquoise 8BitDo**, **Game Boy Classic**, **Atomic Purple**, and **G7 Pro Wuchang**!

### 📥 1-Click Subscription CSV Import
- Import your entire YouTube subscription list in seconds! Simply drag & drop your Google Takeout `subscriptions.csv` file into the app.
- Support for individual streamer handles (`@VanTung`), channel URLs, or channel IDs.

### 🧪 Instant Test Notification Button
- Fine-tune your setup with a single click! Use the `🧪 Test Notification` button to test sliding physics, timing, sound, and custom mascot graphics.

### 🖼️ Custom Controller Images & Mascots
- Replace the default gamepad icon with your own image URL or local avatar image file.

### 📌 4 Corner Popup Positioning & Smooth Physics
- Pin alerts to any desktop corner: **Bottom-Right**, **Bottom-Left**, **Top-Right**, or **Top-Left**.
- Features silky-smooth bounce-in sliding physics and configurable display timers (5s to 60s).

### 🔴 Live Now Hub & Smart Watchlist Search
- Dedicated dashboard showing all currently live channels in real time.
- Instant search filter by channel name, handle, or ID, plus one-click status filters (`All`, `🔴 Live`, `💤 Offline`, `🔔 Enabled`, `🔕 Muted`).

### 🪶 Ultra-Lightweight & Battery Friendly
- Rebuilt in Rust and Tauri for 2.0: about **5 MB of RAM** idle in the tray, a **2 MB installer**, and **0% GPU background load**, keeping your games smooth and battery intact.

---

## 6 Color Themes

Customize the app UI and notifications to match your gaming desk setup:

| Theme | Mood & Style | Highlight Palette |
| :--- | :--- | :--- |
| 🌸 **Pastel Pink** | Soft, kawaii pastel pinks & deep magenta highlights *(Default)* | Soft Pink `#fff5f9` • Magenta `#e91e63` |
| 🌙 **Midnight Dark** | Cyberpunk dark space black with vibrant cyan & hot neon pink | Deep Black `#0f111a` • Cyan `#00f0ff` • Neon Pink `#ff007f` |
| 🩵 **Turquoise 8BitDo** | Retro 90s handheld gamepad vibes with cool teal & orange | Mint Teal `#e0f2f1` • Dark Turquoise `#00897b` |
| 📟 **Game Boy Classic** | Iconic 8-bit LCD dot-matrix greens & dark olive retro accents | Matrix Green `#9bbc0f` • LCD Olive `#306230` |
| 💜 **Atomic Purple** | 90s translucent clear purple console nostalgia | Translucent Grape `#f3e5f5` • Deep Purple `#8e24aa` |
| 🪶 **G7 Pro Wuchang** | Blue & gold from the GameSir G7 Pro Wuchang: Fallen Feathers controller | Ink Navy `#0c161f` • Sky Cyan `#1ec7ea` • Gold `#f1d87f` |

---

##  Quick Start Guide

Getting started with Controller Notify takes under 2 minutes!

### Step 1: Download & Install
1. Go to the [**GitHub Releases**](../../releases) page.
2. Download the latest `Controller Notify_<version>_x64-setup.exe` installer.
   - It installs for your user only, with no admin prompt. If WebView2 is missing, the installer downloads it.
   - The installer isn't code-signed yet, so Windows SmartScreen may warn you. Choose **More info → Run anyway**.
3. Double-click to install — Controller Notify will launch automatically in your Windows system tray near the clock! 🎮

---

### Step 2: Import Your YouTube Subscriptions
You can add channels individually or import your whole YouTube watchlist at once:

#### 💡 Option A: 1-Click Google Takeout Import (Recommended)
1. Go to [Google Takeout](https://takeout.google.com).
2. Deselect all, check **YouTube and YouTube Music**, click *All YouTube data included*, select **subscriptions**, and export.
3. Open Controller Notify settings, go to **👥 Channels > ➕ Add & Import**.
4. Drag & drop your exported `subscriptions.csv` file into the box. *Done! All your favorite streamers are now monitored!*

#### 💡 Option B: Add Individual Channels
1. Go to **👥 Channels > ➕ Add & Import**.
2. Type or paste any creator's `@handle` (e.g., `@VanTung` or `@tarik`) or channel URL.
3. Click **Add**.

---

### Step 3: Customize Popup Position & Retro Themes
1. Open the **⚙️ General** settings tab.
2. Select your favorite theme from the **App Color Theme** dropdown (e.g., *💜 Atomic Purple* or *📟 Game Boy Classic*).
3. Select your preferred desktop corner from **Popup Corner** (*Bottom Right*, *Bottom Left*, *Top Right*, or *Top Left*).
4. Enter an image URL or local file path under **Custom Controller Image** if you'd like a personalized mascot!
5. Click **🧪 Test Notification** to preview your popup sliding onto your screen.
6. Click **💾 Save Settings**.

> [!TIP]
> **Stream Playback Option:** You can choose whether clicking a live popup opens the stream in your default browser or directly in Controller Notify's built-in mini player window!

---

## System Tray Controls

Controller Notify runs unobtrusively in your system tray. Right-click the 🎮 icon near your Windows clock for quick controls:

- 🔋 **Battery levels**: One line per connected device. Click one to open the battery settings.
- 🔄 **Check Now**: Trigger an instant check across all monitored channels.
- 🔔 **Show Notifications**: Global toggle to pause or resume popup popups.
- ⚙️ **Settings**: Open the spacious customization window.
- ❌ **Quit**: Safely exit the application.

---

## Frequently Asked Questions

<details>
<summary><strong>Do I need a YouTube API key?</strong></summary>
<br>
Nope! Controller Notify works 100% out of the box with zero setup required using our free 0-quota background monitoring engine. There is no API key setting at all.
</details>

<details>
<summary><strong>How do I mute alerts for a specific streamer without removing them?</strong></summary>
<br>
Go to <strong>👥 Channels > 📋 Monitored Channels</strong> and click the 🔔 icon next to the channel to toggle it to 🔕 (Muted). You will still see their live status in the 🔴 <strong>Live Now Hub</strong>, but popups won't disturb you!
</details>

<details>
<summary><strong>Does this app use a lot of RAM or lag my games?</strong></summary>
<br>
Not at all! Controller Notify uses under 50MB RAM when minimized to tray and 0% background GPU resources. It is optimized specifically for low overhead while gaming.
</details>

<details>
<summary><strong>Why is my battery number missing?</strong></summary>
<br>
It hides during fullscreen games and videos, when the taskbar has no free space, and when no supported device is on. The levels are still listed when you right-click the tray icon. For Flydigi controllers, install Flydigi Space Station and close its window, which blocks other apps while it is open. To turn the number on or off, go to <strong>⚙️ General > 🔋 Battery</strong>.
</details>

<details>
<summary><strong>Where are my channel watchlists and settings saved?</strong></summary>
<br>
All preferences and watchlists are stored locally on your PC in encrypted system app storage. No account registration or external tracking servers required.
</details>

---

## 📜 License

Distributed under the **MIT License**. Crafted with 🎮 for live stream enthusiasts!