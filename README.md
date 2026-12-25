<p align="center">
  <img src="logo.ico" width="88" alt="Cream's Macro">
</p>

<h1 align="center">Cream's Macro | Mighty Rust</h1>

<p align="center">
  <strong>Seven training modes for Mighty Omega on the Roblox desktop player</strong><br>
  Track fatigue, manage food and preview what the macro sees before starting a run.
</p>

<p align="center">
  <a href="https://github.com/Cweamy/Mighty-Rust/releases/latest"><img src="https://img.shields.io/github/v/release/Cweamy/Mighty-Rust?style=flat-square&amp;color=2563eb" alt="Latest release"></a>
  <a href="https://github.com/Cweamy/Mighty-Rust/actions/workflows/ci.yml"><img src="https://github.com/Cweamy/Mighty-Rust/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="#build-on-windows"><img src="https://img.shields.io/badge/Windows-x64-0078D4?style=flat-square" alt="Windows x64"></a>
  <a href="https://github.com/Cweamy/Mighty-Rust/releases"><img src="https://img.shields.io/github/downloads/Cweamy/Mighty-Rust/mighty-rust.exe?style=flat-square&amp;label=EXE%20downloads&amp;color=159779" alt="EXE downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-64748B?style=flat-square" alt="MIT license"></a>
</p>

<p align="center">
  <strong><a href="https://github.com/Cweamy/Mighty-Rust/releases/latest/download/mighty-rust.exe">Download for Windows</a></strong> ·
  <a href="#first-run">First run</a> ·
  <a href="#training-modes">Training modes</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="#privacy-and-recording">Privacy</a> ·
  <a href="https://github.com/Cweamy/Mighty-Rust/issues">Report a bug</a>
</p>

## Download and install

1. Download [mighty-rust.exe](https://github.com/Cweamy/Mighty-Rust/releases/latest/download/mighty-rust.exe) for Windows x64. No installer is required.
2. The EXE is unsigned. To verify it, run `Get-FileHash .\mighty-rust.exe -Algorithm SHA256` in PowerShell from the download folder and compare the result with the [release checksum](https://github.com/Cweamy/Mighty-Rust/releases/latest/download/mighty-rust.exe.sha256).
3. Follow the [first-run guide](#first-run). Use a writable local folder and run as a standard Windows user.

Only the optional local video recorders require `ffmpeg.exe` on your PATH.

## App updates

**Coming from v0.1.0 or v0.1.1?** Close the old copy and [download the current EXE](https://github.com/Cweamy/Mighty-Rust/releases/latest/download/mighty-rust.exe) once. Those versions can only show update notices.

Starting with v0.1.2, new update profiles check GitHub on startup and daily. Change this in **Macro settings → Updates**, or select **Check for updates** at any time.

1. Select **Download** when a newer signed release appears. The macro verifies the release signature, file size and SHA-256 hash.
2. Stop training and finish active tasks. Select **Replace and restart** to reopen the new version at the same path. Settings stay in place, and the previous EXE stays in the same folder as a `.bak` file.

Closing the app or selecting **Later** leaves the installed EXE unchanged. The update manifest signature is separate from Windows Authenticode signing.

## Build on Windows

Install stable Rust for Windows x64 (MSVC), Visual Studio Build Tools with **Desktop development with C++**, and a Windows SDK. Open PowerShell in the repository root and run

```powershell
cargo build --release --locked
```

The build creates `target\release\mighty-rust.exe`.

## First run

Cream's Macro reads the Roblox window and sends keyboard and mouse input during training. Use it only where Roblox and the game's rules permit automation.

1. Close older copies of the macro. Join the game in the Roblox desktop player and exit fullscreen.
2. Launch `mighty-rust.exe`. Look for **Cream's Macro** on the Windows taskbar. If you launch it before Roblox, a waiting window appears until you join. The macro requests an **800 × 599** game area inside the window borders. Keep the game visible.
3. Try the [read-only preview](#preview-a-run) and compare its readings with the game.
4. Prepare your training station, choose the matching mode in the overlay and start a short run. Test the stop control while you're at the keyboard.

> [!IMPORTANT]
If the English **Disconnected** dialog appears during training, the macro stops and releases held inputs. Reconnect manually and restart training when ready.

> **To stop**, press Space by default, press Esc, or reopen the full overlay. In **Macro settings → General → Stop training**, choose a key, press Backspace for **Any key**, or reset to **Space**. With Roblox focused, a custom stop key takes priority over replay. In Any key mode, the replay shortcut is exempt. Confirm training has stopped before leaving. The overlay's close button exits Cream's Macro.
>
> Review **Combat** settings first. The critical-HP **Close** action can close Roblox if the macro detects an attack.

## Training modes

Use the number in the first column with `--dry-run`.

| # | Mode | Setup |
| --- | --- | --- |
| 1 | Striking Power | Equip your fighting style. For Scalar, see [supplements](#supplements). |
| 2 | Striking Speed | Stand at the punching bag. |
| 3 | Bench Press | Set up at the bench. Protein is optional. |
| 4 | Barbell Squat | Set up at the squat station. Protein is optional. |
| 5 | Solo Durability | Keep the HP bar visible so the macro can monitor it. |
| 6 | Treadmill · Stamina | Select stamina at the treadmill. |
| 7 | Treadmill · Running Speed | Select running speed at the treadmill. |

### Preview a run

Stop live training and keep the 800 × 599 Roblox window visible. Open PowerShell in the folder containing the EXE. This example samples Striking Power three times.

```powershell
Start-Process -FilePath '.\mighty-rust.exe' -ArgumentList '--dry-run', '1', '--once' -NoNewWindow -Wait
```

Compare health, stamina and food with the on-screen bars. The preview reports what it would do about food or combat. It leaves the window size alone, sends no input, requests no disconnects and writes no stats. Punch timing is tested separately. Neither the preview nor the tests check GitHub for updates.

### Supplements

| Mode | Slot 1 | Slot 2 | Buff badge |
| --- | --- | --- | --- |
| Bench Press or Barbell Squat | Protein | — | Gold |
| Striking Power | Fighting style | Scalar | Red |

Place the items before enabling the supplement. The macro checks the slot highlight and buff badge up to three times per batch. It cannot read quantities or guarantee a dose registered.

If the slot is empty, the highlight is missing or use cannot be confirmed, supplement attempts stop for that run. Refill the slot and restart training to retry. Striking Power can also stop if it cannot confirm your fighting style is selected again.

## Troubleshooting

- Restore Roblox from the taskbar, exit fullscreen, and focus it before relaunching Cream's Macro. The preview reports the actual client size if capture fails. Windows may adjust the requested size, so recheck after moving Roblox to another monitor or changing display scaling (DPI).
- After reconnecting through Remote Desktop (RDP), restore and focus Roblox in that session and repeat the preview. If capture or input still fails, compare on the local Windows desktop before starting a live run.
- If preview readings disagree with what you see in Roblox, try the display's default RGB settings and repeat the preview. If readings still disagree and NVIDIA sharpening is on, compare with sharpening temporarily off. If you see stutter or inconsistent timing and G-SYNC is on, compare with it temporarily off. Change one setting at a time, repeat the same check, and restore the original setting after each comparison.

## Privacy and recording

The keyboard stop check runs during active runs and tests without logging typed text. Settings and stats are stored under `%LOCALAPPDATA%\MightyRust`. Windows encrypts the saved Discord webhook locally. Discord uploads are visible to people who can access the destination channel and may become public if shared there.

| Feature | Data and destination |
| --- | --- |
| Discord alerts | Sends the mode and selected event text to the Discord channel for your webhook, such as training stopped, out of food, or under attack. |
| Discord Monitor | Can update one Discord message periodically while training. It sends the Roblox client image, a fatigue crop, and a screen estimate when readable. Images can show player names or chat. The local preview saves both images under `%LOCALAPPDATA%\MightyRust\Monitor`. Review them before enabling uploads. |
| Roster video | Roster checks can save a silent Roblox video and a still image locally, including during **Test list** or **Run + list**. They can show player names, chat, or an overlay visible over the game. Keep unrelated windows clear of Roblox while recording. Files go to `%USERPROFILE%\Videos\Mighty Rust`. |
| Instant replay | The optional local recorder keeps a rolling 15-second buffer in memory and saves silent clips to `%USERPROFILE%\Videos\Mighty Rust`. You can also bind the save shortcut of an external recorder. That recorder controls its own audio, save location, and sharing. |
| Punch timing check | Reads audio from the Roblox process locally to detect punch timing. It uses no microphone or desktop audio mix and saves or uploads no audio. |

## Project links

Star [Mighty Rust on GitHub](https://github.com/Cweamy/Mighty-Rust) if it helps. To report a problem, open an [issue](https://github.com/Cweamy/Mighty-Rust/issues) and include steps to reproduce it. Remove webhook URLs and personal details from anything you share.

Licensed under the [MIT License](LICENSE).
