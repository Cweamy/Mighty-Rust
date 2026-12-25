# Mighty Rust

Mighty Rust is a Windows training macro for the Roblox desktop player. It reads the game window and sends keyboard and mouse input during live training. Use it only where Roblox and the game's rules permit automation.

No Windows build has been published yet. Build `mighty-rust.exe` from source using the steps below. The planned public build lets you check for updates manually or opt in to automatic checks of public stable release information on GitHub. It does not install updates automatically. Release signing is not set up yet. When builds are available, download them manually from [GitHub Releases](https://github.com/Cweamy/Mighty-Rust/releases).

[![Windows build](https://github.com/Cweamy/Mighty-Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/Cweamy/Mighty-Rust/actions/workflows/ci.yml)
[![Stable Windows downloads and seven-day change](docs/downloads.svg)](https://github.com/Cweamy/Mighty-Rust/releases)

The download badge counts stable Windows executables. The seven-day change reads **Collecting** until seven days of comparable counts are available.

## Build on Windows

Install a current Rust toolchain with Cargo and the Microsoft C++ build tools for MSVC. Run this command in PowerShell from the repository root.

```powershell
cargo build --release --locked
```

The executable is `target\release\mighty-rust.exe`. The optional local recorders also need `ffmpeg.exe` available on your PATH.

## First run

1. Close all older copies of Mighty Rust or any earlier build before continuing.
2. Open the Roblox desktop player, join the game, and exit fullscreen. Launch `mighty-rust.exe`. Mighty Rust looks for the player and requests an **800 × 599** client area, the game content inside the window borders.
3. Try the preview below with the game window visible. When you are ready for a live run, prepare the matching activity in the game, choose its mode in the overlay, and stay at the keyboard to test stopping.

| Mode | Activity |
| --- | --- |
| Striking Power | Train punch power. |
| Striking Speed | Train strike speed at the punching bag. |
| Bench Press | Train at the bench. |
| Barbell Squat | Train at the squat station. |
| Solo Durability | Train durability alone while the mode watches your HP. |
| Treadmill · Stamina | Train stamina on the treadmill. |
| Treadmill · Running Speed | Train running speed on the treadmill. |

### Set up supplements

For Bench Press or Barbell Squat, place Protein in hotbar slot 1 before enabling Protein. Its buff badge is gold. For Auto Striking Power, put your fighting style in slot 1 and Scalar in slot 2 before enabling Scalar. Its buff badge is red.

Mighty Rust checks the buff badge and slot highlight and makes up to three use attempts per batch. Place the correct items yourself. The checks cannot read quantities or guarantee that a dose registered. If the equip highlight is missing, the slot is empty, or a use cannot be confirmed, Mighty Rust stops supplement attempts for the rest of that run. After refilling the slot, restart training to try again. Auto Striking Power checks that the fighting style in slot 1 is highlighted before resuming and can stop training if it cannot verify the highlight.

### Quick preview

Stop any live run first and make sure the visible Roblox client is 800 × 599. From the repository root, run the command below to sample **Striking Power** three times. Compare the health, stamina, and food readings with the on-screen game indicators. The preview shows what it would do about food or combat. Punch timing is checked separately. The preview leaves the window size alone, sends no game input, requests no disconnects, and writes no stats. Use mode numbers 1–7 in the table order. The command-line preview and tests do not check GitHub for updates.

```powershell
Start-Process -FilePath '.\target\release\mighty-rust.exe' -ArgumentList '--dry-run', '1', '--once' -NoNewWindow -Wait
```

### Stop safely

With Roblox focused, press a key other than the configured instant replay shortcut. You can also reopen the full overlay to stop training. Confirm the run has stopped before leaving the keyboard, and use the overlay's close button to exit Mighty Rust. The keyboard stop check runs during active runs or tests and does not log typed text. Review the Combat settings before using them. The critical-HP **Close** action can close Roblox when the mode detects an attack.

## Window and display issues

- Restore Roblox from the taskbar, exit fullscreen, and focus it before relaunching Mighty Rust. The preview reports the actual client size if capture fails. Windows may adjust the requested size, so recheck after moving Roblox to another monitor or changing display scaling (DPI).
- After reconnecting through Remote Desktop (RDP), restore and focus Roblox in that session and repeat the preview. If capture or input still fails, compare on the local Windows desktop before starting a live run.
- If preview readings disagree with what you see in Roblox, try the display's default RGB settings and repeat the preview. If readings still disagree and NVIDIA sharpening is on, compare with sharpening temporarily off. If you see stutter or inconsistent timing and G-SYNC is on, compare with it temporarily off. Change one setting at a time, repeat the same check, and restore the original setting after each comparison.

## Optional features and where data goes

Settings and stats are stored under `%LOCALAPPDATA%\MightyRust`. Windows encrypts the saved Discord webhook locally. Discord uploads are visible to people who can access the destination channel and may become public if shared there.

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
