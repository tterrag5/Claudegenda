# Agenda

A desktop planner for students: calendar, checklist, daily schedule, calendar feeds (`.ics` / `webcal://`), read-only IMAP email checks, AI chat (Claude or Gemini, CLI or API), and Whiskers.

## Download & Install

**[Download the latest release](https://github.com/tterrag5/Claudegenda/releases/latest)** — installed copies update themselves automatically.

### Windows

1. Open the **[Latest Release](https://github.com/tterrag5/Claudegenda/releases/latest)** page and download `Agenda_*_x64-setup.exe`.
2. Double-click the installer to install Agenda. *(If Windows SmartScreen appears, click **More info → Run anyway**.)*
3. Launch **Agenda** from the Start Menu.

Or paste this into **PowerShell** to download and launch the latest installer in one step:

```powershell
$u = (Invoke-RestMethod https://github.com/tterrag5/Claudegenda/releases/latest/download/latest.json).platforms.'windows-x86_64'.url
$f = "$env:TEMP\Agenda-setup.exe"
Invoke-WebRequest $u -OutFile $f; Start-Process $f
```

### Linux

**Download manually:**
1. Open the **[Latest Release](https://github.com/tterrag5/Claudegenda/releases/latest)** page and download `Agenda_*_amd64.AppImage`.
2. Make it executable (`chmod +x Agenda_*.AppImage`, or right-click → *Properties* → *Allow executing*) and run it.

**Or install with one command:**

```bash
curl -fsSL https://github.com/tterrag5/Claudegenda/releases/latest/download/latest.json \
  | grep -oE 'https://[^"]+\.AppImage' | head -n1 \
  | xargs -I{} sh -c 'mkdir -p ~/.local/bin && curl -fsSL "{}" -o ~/.local/bin/agenda && chmod +x ~/.local/bin/agenda'
```

Then run `agenda` (make sure `~/.local/bin` is on your `PATH`).

## Quick Setup

Once Agenda is open, click the **Settings** gear in the top right:

- **Calendar Feeds** — paste `.ics` or `webcal://` links from Canvas, Blackboard, Google Calendar, or work schedules.
- **AI Provider** — choose **Claude CLI**, **Gemini CLI**, **Anthropic API**, or **Gemini API**. API keys are stored in your OS keyring, and the AI only ever *proposes* changes for you to approve.
- **Email Accounts** *(optional)* — connect a read-only IMAP inbox (such as Gmail with an app password) so **Check** can find assignments and events and queue them in **Review**.

## Build from Source

Requires Rust, Node.js, and Tauri v2 system dependencies (or Nix with `nix develop`):

```bash
nix develop
cd frontend && npm ci && npm run build
cd ../src-tauri && cargo tauri build
```

## License

MIT — see [LICENSE](LICENSE).
