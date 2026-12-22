<h1 align="center">
  <img src=".github/assets/logo.svg" width="44" height="44" align="absmiddle" alt="">
  &nbsp;Muse Workspace
</h1>

<p align="center">
  Manage multiple Muse accounts from a Windows laptop and a phone.<br>
  Compare remaining quota, switch accounts without signing in again, and continue conversations.
</p>

<p align="center">
  <a href="./README.md">
    <img src="https://img.shields.io/badge/📖_INDONESIA-181717?style=for-the-badge&logo=github&logoColor=white" alt="Read in Indonesian" />
  </a>
</p>

<p align="center">
  <a href="#feature-comparison"><strong>Compare features</strong></a> &nbsp; · &nbsp;
  <a href="#windows-installation">Windows</a> &nbsp; · &nbsp;
  <a href="#standalone-android">Android APK</a> &nbsp; · &nbsp;
  <a href="#first-account">First account</a> &nbsp; · &nbsp;
  <a href="#phone-browser-access">Phone browser</a> &nbsp; · &nbsp;
  <a href="#backup-and-privacy">Backup and privacy</a> &nbsp; · &nbsp;
  <a href="#quick-fixes">Quick fixes</a>
</p>

<p align="center">
  <a href=".github/assets/muse-workspace.png"><img src=".github/assets/muse-workspace.png" width="100%" alt="Text mode on a laptop and an account list on a phone, sorted by remaining quota"></a>
  <br>
  <sub>Light theme on the laptop and dark theme on the phone. All accounts and conversations in the image are examples.</sub>
</p>

## Feature comparison

Choose **Windows** to combine [Muse](https://muse.ai) with other AIs in groups or set a different VPN for each account. Choose the **Android APK** to use Muse directly on your phone while your laptop is off.

| Download | Version | Requirements |
| --- | --- | --- |
| [Windows installer (.exe)](https://github.com/ncholis/muse-workspace/releases/download/v0.6.0/muse-workspace_0.6.0_x64-setup.exe) | [0.6.0](https://github.com/ncholis/muse-workspace/releases/tag/v0.6.0) | Windows 10 or 11 x64, WebView2 |
| [Android app (.apk)](https://github.com/ncholis/muse-workspace/releases/download/android-v0.1.0-beta09/MuseWorkspace-beta.apk) | [0.1.0-beta09](https://github.com/ncholis/muse-workspace/releases/tag/android-v0.1.0-beta09) | Android 9 or later, Android System WebView |

**Want to use your laptop session on your phone?** Use the [phone browser via Tailscale](#phone-browser-access) and leave your laptop on. The APK stores its own session. Accounts, prompts, and skills do not sync automatically between devices.

### Accounts and conversations

| Feature | Windows | Android APK |
| --- | --- | --- |
| Multiple accounts with separate sessions | ✅ Available | ✅ Requires a WebView that supports multiple profiles |
| Account search, filters, tags, and pins | ✅ Available | ✅ Search and filters appear when there are multiple accounts |
| Remaining quota and best-account selection | ✅ Available | ✅ Available |
| Switch accounts while chatting | Choose an account in the left panel | Tap the account name above the chat |
| Text mode and the original Muse page | ✅ Available | ✅ Available |
| Continue in another account with context | ✅ Available | ✅ Available, review the draft before sending |
| Photos and documents | Through the Muse page on the laptop | Tap **+** in the message field, then check on the Muse page |
| Export text to Markdown | Chats and groups | Up to 80 loaded chat messages, or group results while the room is open |

### Groups, skills, and tasks

| Feature | Windows | Android APK |
| --- | --- | --- |
| Simultaneous, Review, and Relay groups | ✅ Available | ✅ Two or three Muse accounts |
| Member views in groups | Grid with up to two live Muse pages | Stacked member cards with a focused Muse page |
| Automatic follow-up discussion | One to three rounds | — Not yet available |
| Claude Code, Codex, and OpenAI-compatible APIs in groups | ✅ Available | — Not yet available |
| Quick prompts and `SKILL.md` import | ✅ Available | ✅ Available |
| Import `.md` into Quick prompts | ✅ Available, up to 256 KB | ✅ Available, up to 256 KB |
| Scan a folder to import many skills | ✅ Available | — Import one file at a time |
| Premium product catalog | ✅ Available | ✅ Available |
| View Muse task schedules | ✅ Available | ✅ Available |
| Notifications | Windows notifications | While a chat session or group round is active |

### VPN and storage

| Feature | Windows | Android APK |
| --- | --- | --- |
| Muse-only WireGuard | ✅ Available | ✅ Experimental, one route for all accounts |
| Proxy and per-account VPN selection | ✅ Available | — Not yet available |
| VPN destination-country check | ✅ Available | — Not yet available |
| Encrypted backup | Accounts, login sessions, skills, and prompts | Account names, tags, pins, groups, skills, and prompts |
| Restore login sessions from a backup | ✅ Available | — Sign in again after restoring |

The Windows and Android backup formats are different. See the [Windows backup guide](#backup-and-privacy) or the [Android backup guide](#backup-and-export-on-android) before switching devices.

## Windows installation

Prepare **Windows 10 or 11**, an internet connection, and the **Microsoft Edge WebView2 Runtime**. Choose one of the following methods.

### From source code

Use this method to get the latest fixes on `main`. Prepare about **5 GB** of free space. Open PowerShell and install any tools that are not yet available.

```powershell
winget install --id Git.Git --exact
winget install --id Rustlang.Rustup --exact
winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact
```

**Close and reopen PowerShell** so the new commands are recognized. Run this from the folder where you want to store the project.

```powershell
git clone https://github.com/ncholis/muse-workspace.git
Set-Location muse-workspace
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup override set stable-x86_64-pc-windows-gnu
cargo build --locked
.\mulai.cmd
```

The first build can take several minutes. For later use, just double-click **`mulai.cmd`**. The program runs in the tray without a terminal window.

### Via the installer

If you want to install without compiling, open the [latest release](https://github.com/ncholis/muse-workspace/releases/latest).

1. Download the `.exe` file in the **Assets** section, then run it.
2. The installer is not signed yet, so Windows may show a SmartScreen warning. First match the SHA-256 checksum in the release notes with the output of `Get-FileHash`.
3. Open **muse-workspace** from the Start menu.

Changes in each version are in [CHANGELOG.md](CHANGELOG.md). A release does not necessarily contain the latest changes on `main`. For those, use the source-code method.

> [!IMPORTANT]
> The `mulai.cmd` version stores data in the `.data` folder inside the project. The installer version uses `%LOCALAPPDATA%\io.github.ncholis.muse-workspace`. If you switch versions, [make a backup](#backup-and-privacy) first so your accounts can be restored.

## First account

1. When first run, the app opens a browser. If it has not opened, right-click the icon near the Windows clock, then choose **Open muse-workspace**.
2. Press **Add**, give the account a name, then choose **Add and sign in**.
3. Sign in to Muse in the laptop window. Wait for the **signed in successfully** notification before closing that window.
4. Choose the account in the list. If the side-chat list is still empty, the latest version opens **New side chat** automatically. You send the first message yourself.

In a connected browser, open [localhost:7878](http://localhost:7878). Use the **⋯** menu on an account to rename it, pin it, sign in again, or export a conversation.

## Standalone Android

[Download the Android 0.1.0-beta09 APK](https://github.com/ncholis/muse-workspace/releases/download/android-v0.1.0-beta09/MuseWorkspace-beta.apk) · [Release notes and SHA-256](https://github.com/ncholis/muse-workspace/releases/tag/android-v0.1.0-beta09)

This beta version for Android 9 or later connects directly to Muse without a laptop or Tailscale. The account list, quota, and text chat use Kotlin and Jetpack Compose. Sign-in and the Muse page run in Android System WebView. Use the latest WebView version. Some providers' sign-in may reject an embedded browser.

Open **Settings** to check for APK updates. If a new version is available, **Download update** opens the GitHub release page. Choose **Catatan versi** (Release notes) to read what changed in the installed version, including offline.

To update from the alpha, install the beta APK over the existing app. The beta uses the same test certificate as the alpha from the same maker. If Android rejects it because of a different signature, do not delete the old version before saving the data you need. Builds from another computer usually use a different certificate.

To build a test APK from the repository root on Windows, prepare JDK 17 or 21, Android SDK Platform 35, and Build Tools 35.0.0, and point `ANDROID_HOME` to the SDK.

```powershell
.\android\gradlew.bat -p android assembleBeta testBetaUnitTest
```

1. Install `android/build/outputs/apk/beta/MuseWorkspace-beta.apk` on a test phone.
2. Choose **Add**, give it a local name, then sign in on the Muse page. Choose the conversation you want.
3. Tap an account row to open the original Muse page. The **Chat** tab opens the most recent account. If there are multiple accounts, tap the name above the chat to switch without copying the message. To carry context over, use **⋮ → Continue in another account**.
4. Tap the row of boxes next to the name to see quota details. Choose **⋮ → Refresh quota** for one account, or press the refresh button above the list for all accounts. Search and filters appear if there are multiple accounts. Adding a second account requires separate-profile support in WebView.
5. Use **Obrolan baru** (New chat) in the **⋮** menu to start a conversation. For text mode, tap **Chat teks** (Text chat) above the Muse page. To return, choose **⋮ → Lihat halaman Muse** (View Muse page). Text mode reads up to the last 80 loaded messages.

**Reading remaining quota.** Ten boxes represent 100% of the plan quota. **0%** means the quota is exhausted, **—** means data is not yet available, and **∞** means unlimited. Muse provides a usage percentage. The exact token count is not shown. If a refresh fails, **Last quota** marks the old data and **Best account** skips that account. Tap **Show all** to clear filters and search.

**Removing an account from the phone.** Choose **⋮ → Delete account**, check the affected groups, then choose **Remove from phone**. This deletes that account's local profile, login session, and drafts. Groups left with fewer than two members are also deleted. The account and conversations in the Muse service remain.

To attach a photo or document, tap **+** next to the message field, then **Choose file**. Choose a file in Android, then check the attachment and text on the Muse page before sending. Muse may start uploading the file as soon as it is chosen.

Text-mode drafts are stored temporarily in memory. A draft can be lost when the app process stops or the loaded history changes. If sending is uncertain, check the Muse page before sending again.

### Muse-only VPN on Android

1. Prepare a phone-specific WireGuard `.conf` file from a trusted provider. Use one peer, an Endpoint, DNS, and a full IPv4 route. If you use IPv6 addresses or DNS, include a full IPv6 route. Files with a specific app list are not supported.
2. Tap **Accounts → Set up VPN → Choose WireGuard file**. Review the confirmation, then approve the Android request. Another VPN on the phone may disconnect. Only the Muse Workspace app goes through this route. External browsers do not.
3. Wait for **VPN active**. The app checks the VPN network, Muse name resolution, and the WireGuard response. If it fails or the connection drops, access to accounts, groups, and tasks is paused. Choose the file again to reconnect. To exit, tap **Disconnect and pause Muse**, then **Use regular network** and confirm.

The configuration is only used in memory and is not included in backups. After the process stops, choose the file again before continuing. The WireGuard connection was successfully tested on one phone. This mode is still experimental. All accounts use one route. Proxy, per-account route selection, and country verification as on Windows are not yet available on Android.

### Skills and prompts on Android

- **Skills → Premium** shows the product catalog. Tap **View & buy** to see the price and continue on Lynk through the browser. The APK includes a copy of the catalog and checks for updates when the tab is opened, at most once every six hours after a successful check.
- In the **Skills** tab, create instructions or choose **Quick prompts** to save frequently used messages. Tap a name to edit it. The collection is shared by the accounts on this phone.
- **Import SKILL.md** reads one UTF-8 document up to 1 MB with a `name` field between `---` lines. Check the instructions before saving. Other files in the same folder are not read.
- In text mode, tap a shortcut above the message field or type `/` followed by the name. A skill is placed before the draft and a prompt is added after it. Check the text before pressing **Send**.
- Choose **⋮ → Continue in another account** to review up to the last 12 text messages, with an 8,000-character limit. Remove information you do not want to carry over, choose an account that is already signed in, then tap **Open account**. Choose the destination conversation and press **Insert** to add it to the draft. Attachments are not moved.

Windows sessions and prompts are not copied. To sign out, use the Muse menu. Deleting the Android app data deletes the sessions, account names, skills, and local prompts on the phone. Sign-in, quota reading, skill import, and sending a prompt in a new conversation have been tested on Android 16. Moving context between two active accounts still needs to be tested.

### Backup and export on Android

1. Go to **Settings → Back up**, choose a file location, then set a password of at least 10 characters. Store the password separately because the app cannot reset it.
2. The encrypted Android backup contains account names, tags, pins, groups, skills, and prompts. Login sessions, drafts, history, and attachments are not included. This format is Android-only, with a limit of about 8 MB. Windows backups use a different format.
3. On the destination phone, choose **Restore**, open the file, enter the password, and check how much data will be added. Tap **Add**. Existing names are skipped. A group is only restored if all its members are new profiles. Sign in again to each new account.

To copy text, choose **⋮ → Export** in a chat or **Export** in a group room. The Markdown file is not encrypted. A chat contains up to the last 80 available messages, and a group only includes results while that room is open. Check the message count before relying on the export.

### Android groups, tasks, and notifications

- **Groups** use two or three connected Muse accounts. Refresh quota in the Accounts tab before choosing members. **Simultaneous** sends the question to every member. **Review** also sends all answers to the first account to be checked. **Relay** forwards an answer to the next account. Every submission uses quota and opens a new side chat. Stay in the group room while a round is running. Member cards show each account’s status and latest answer. When the round ends, tap **Buka Muse** (Open Muse) on a card to view that member’s page, or choose **Percakapan** (Conversation) for the combined history. Local results only appear while that room is open. Stopping a round does not withdraw messages already sent.
- **Tasks** reads the schedules in Muse for each account. Use **Refresh** to read them again or **Open Muse** to manage tasks on the account page.
- In **Settings**, enable **Notifications** and allow them through Android. Notifications do not contain message content. Notifications depend on an active chat session or group round. The app does not run a monitoring service after the process is closed.

## Phone browser access

These steps are specifically for opening your laptop session through a phone browser. If you use the [Android APK](#standalone-android), skip this section.

1. Install [Tailscale](https://tailscale.com/download) on your laptop and phone. Sign in with the same account and enable the connection on both devices.
2. In the [Tailscale DNS settings](https://login.tailscale.com/admin/dns), enable **MagicDNS** and **HTTPS Certificates**. Your laptop name will be recorded in the public certificate log. Rename it first if it contains personal information.
3. In PowerShell on the laptop, run `tailscale serve --bg 7878`.
4. In the laptop browser, open **Settings → Connect device**. Scan the QR code from your phone within 10 minutes and open the link.
5. Tap **Accounts** in the bottom menu to choose an account. Tap **Chat** to return to the conversation.

> [!WARNING]
> Use **Tailscale Serve**. **Funnel** opens access to the public internet. A connected device can control Muse and approve actions. If a device is lost, choose **Revoke access** on the laptop.

Choosing attachments and signing in to other services are still done on the laptop. Phone access via Tailscale has been tested on a real device.

## Backup and privacy

- **Save sessions.** On the laptop, choose **Settings → Create backup**. Use a password of at least 12 characters. Store the password and the `.mwb` file separately.
- **Move to another laptop.** Choose **Settings → Restore**. The backup includes accounts, sessions, skills, and prompts. Groups, other AI configurations, and VPN settings need to be set up again.
- **Protect your data.** Do not share the `.data` folder, connector codes, or VPN configuration files. When using other AIs in a group, text sent to that member is processed by the chosen service.
- **Manage the network.** The global VPN is set in **Settings → Set up VPN** with a WireGuard file, a proxy, or a VMess/VLESS link (the **VMess/VLESS link** kind; Xray 26.11.9 is downloaded once and its checksum is verified). Through **⋯ → Set up VPN** on an account, one account can use its own VPN or be opened without a VPN. If a route fails or the destination country does not match, the app closes the Muse windows using that route. WebView2 connections to Microsoft and other AI services in groups remain outside this VPN. The VPN has been tested with various WireGuard providers, and video creation in Muse succeeded through it. Feature availability is still determined by Muse and can differ per account; check its terms of service.

## Updating the app

For the source-code version, right-click the icon near the Windows clock and choose **Exit**. Open PowerShell in the project folder.

```powershell
git pull --ff-only
cargo build --locked
.\mulai.cmd
```

Reload the browser tab after the app is running. For the installer version, make a backup, exit the app, then install a newer installer if one is available.

## Quick fixes

| Symptom | First step |
| --- | --- |
| The browser asks for a code or does not connect | Make sure the app is running. Choose **Open muse-workspace** from the icon near the clock. |
| The Muse page cannot be read | Press **Show here**. If it still fails, choose **⋯ → Open on laptop** and check the Muse page. |
| A new account still shows **New side chat** | Check which version you are using. On an older version, press that button on the laptop, then try showing it again. |
| An account disappeared after switching installation methods | Open the previous version, make a backup, then restore it in the new version. |
| The build fails with `os error 32` | Choose **Exit** from the app icon before retrying the build. |
| `gcc` or `dlltool` is not found | Make sure WinLibs is installed. Open a new PowerShell and check `gcc --version`. |

Quota and conversations are read from the Muse page. Changes to the site can affect both. If the problem continues, [report an issue](https://github.com/ncholis/muse-workspace/issues/new/choose) without including account data or conversation content.

---

[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [MIT License](LICENSE)

Muse Workspace is an independent project and is not affiliated with Meta. Use each account in accordance with Muse's terms of service.
