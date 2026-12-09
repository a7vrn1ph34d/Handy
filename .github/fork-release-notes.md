**Unofficial build.** A fork of [Handy](https://github.com/cjpais/Handy) that can transcribe with an online API (Groq, OpenAI or any OpenAI-compatible endpoint) instead of the local model. Not made or supported by the Handy author.

**非官方版本。** 基于 [Handy](https://github.com/cjpais/Handy) 的分叉，可选用在线接口（Groq、OpenAI 或任意 OpenAI 兼容地址）转写，不必用本地模型。与 Handy 原作者无关，原作者不提供支持。

## What's different / 与官方版的区别

- Settings → General → Transcription: choose Local or Online. Online uses the API key set for that provider under Post-Processing (enter it once). / 设置 → 通用 → 转写：选择本地或在线。在线模式使用后处理里对应服务商的 API Key，只需填一次。
- Chinese output gets punctuation and full-width marks. / 中文结果带标点，并使用全角标点。
- Mute-while-recording no longer stalls stopping a recording under heavy load. / 修复负载高时“录音时静音”导致结束录音卡住的问题。
- With a Bluetooth headset (e.g. AirPods), the recording indicator turns on only once the microphone really delivers sound, so the first words are no longer lost while the headset switches to its microphone. / 使用蓝牙耳机（如 AirPods）时，等麦克风真正有声音才亮起录音提示，不再在耳机切换麦克风的那半秒里吞掉开头的字。
- Five more short start/stop sounds to choose from (Settings → Sound Theme: Ding, Chime, Bubble, Glass, Soft). / 新增五组简短的开始/结束提示音（设置 → 提示音主题：Ding、Chime、Bubble、Glass、Soft）。
- History keeps recordings up to a total size (Settings → Advanced → History, default 10 GB); the oldest are deleted first. This is the only retention setting. / 历史录音按总大小保留（设置 → 高级 → 历史，默认 10 GB），超出时先删最旧的；只有这一个设置。
- Mute-while-recording no longer leaves a headset muted when the output device changes during a recording, and the stop sound now plays after the sound is back. / 录音中切换输出设备（如戴上 AirPods）不会再把耳机留在静音状态；结束提示音在恢复声音之后才播放。
- The sound theme picker is under Settings → General → Sound (shown when audio feedback is on), and in online mode the status bar shows the online service instead of a local model. / 提示音主题移到“设置 → 通用 → 声音”（打开提示音后显示）；在线模式下底部状态栏显示所用的在线服务，不再显示本地模型。
- With a Bluetooth headset, the start sound and the recording indicator now wait until the headset's sound output is ready too, so the first start sound after a pause is no longer lost. / 使用蓝牙耳机时，开始提示音和录音提示会等耳机的播放也准备好再出现，闲置一段时间后第一次录音的开始提示音不再丢失。
- Correct transcriptions in History (pencil button); Handy learns the misheard words and suggests them under Settings → Advanced → Vocabulary & Corrections, as replacement rules or custom words. / 可在历史里改正识别结果（铅笔按钮），Handy 会找出识别错的词，在“设置 → 高级 → 词表与纠错”里建议加为替换规则或自定义词。
- Optional automatic review (Settings → Advanced → Vocabulary & Corrections, off by default): after you dictate, an LLM (default Groq `qwen/qwen3.8-27b`) reads the recent dictations together and marks likely misheard words in History; accept or dismiss each. History also has a "Check for misrecognitions" button for older entries. Accepted fixes count as corrections. Sends the text of recent dictations to the chosen provider. / 可选的自动检查（设置 → 高级 → 词表与纠错，默认关闭）：每次说完后，由大模型（默认 Groq `qwen/qwen3.8-27b`）把最近几段话放在一起读，在历史里标出疑似识别错的词，逐条「采用」或「忽略」；历史页的「检查识别错误」按钮可检查以前的记录。采用的修改算作改正。会把最近几段话的文字发给所选服务商。
- Each paste logs which app it went to and fingerprints (length and a short hash, never the text) of the transcript and of the previous clipboard, so an occasional wrong paste can be traced; the main log keeps 20 files of 5 MB (about a month) and paste records also go to a separate paste.log kept for months. / 每次粘贴会在日志里记下粘贴到哪个程序，以及识别结果和原剪贴板内容的指纹（长度和短哈希，不记文字本身），便于追查偶尔贴错的情况；主日志保留 20 个 5 MB 的文件（约一个月），粘贴记录另存 paste.log，可保留数月。
- The menu-bar menu has a Microphone submenu: pick the system default or a specific microphone (e.g. the Mac's built-in one while listening on AirPods, so the headset doesn't drop to call quality), and set the volume while recording. It follows devices being connected and removed. / 菜单栏菜单新增「麦克风」子菜单：可选系统默认或指定麦克风（例如戴 AirPods 听音乐时改用电脑自带麦克风，耳机就不会切到通话音质），也可在这里设录制时音量；连接或拔掉设备后菜单会自动更新。
- While recording, system audio can be turned down to a share of its volume instead of muted (Settings → General → Lower Volume While Recording, 0% mutes; menu bar: Volume While Recording → Keep Volume / Mute / 10% / 25% / 50% / 75%). The volume goes back afterwards unless you changed it meanwhile. Quitting Handy mid-recording also puts the volume or mute back. macOS only; elsewhere it still mutes. / 录制时可以把系统声音按比例调低而不是静音（设置 → 通用 → 录制时调低音量，0% 为静音；菜单栏「录制时音量」可选保持原音量 / 静音 / 10% / 25% / 50% / 75%）。录完恢复原音量；录制中你自己调过音量的就不动；录音中途退出 Handy 也会先恢复。仅 macOS，其他系统仍为静音。
- Online transcripts that come back without punctuation (Whisper does this now and then, mostly with Chinese mixed with English words) get it added by the LLM set under automatic review, default Groq, about 0.2 s; only punctuation may change, otherwise the original is kept. On by default (Settings → General → Transcription → Add Missing Punctuation). / 在线识别结果偶尔没有标点（Whisper 的老毛病，中英混说时多见），现在会用自动检查里设置的大模型（默认 Groq，约 0.2 秒）补上；只许加标点，改了别的字就保留原文。默认打开（设置 → 通用 → 转写 → 自动补标点）。
- The menu bar's model menu lists the online models of each provider with an API key (e.g. Groq · whisper-large-v3-turbo / whisper-large-v3), so provider and model can be switched there. / 菜单栏的模型菜单列出已填 API Key 的服务商的在线模型（如 Groq · whisper-large-v3-turbo / whisper-large-v3），可直接在菜单里切换服务商和模型。
- Each dictation now also keeps a record next to its History entry, for later tuning: engine, provider and model, the model's own text before Handy's clean-up, whether punctuation was added, recording length, recognition time, paste time and total time from key release to paste, microphone, the app it was pasted into, and the settings in use (languages, custom words, etc.). Stored only in the local history database and deleted with the entry. / 每次听写另存一条记录，挂在对应的历史条目旁，供以后调优参考：引擎、服务商和模型、模型原始输出（Handy 整理前）、是否补过标点、录音时长、识别耗时、粘贴耗时、从松开按键到上屏的总时间、麦克风、粘贴到哪个程序，以及当时的设置（语言、自定义词等）。只存在本机的历史数据库里，删除历史条目时一并删除。
- Custom words with the local Qwen3-ASR models: the model sometimes read the word list back instead of the speech, which left a short dictation empty or put a run of the words into the text. Handy now transcribes that piece again without the words. / 本地 Qwen3-ASR 模型使用自定义词时，偶尔会把词表本身当成识别结果（短句变成空白，或句中多出一串词表里的词）；现在遇到这种情况会去掉词表重新识别这一段。
- Numbers next to Latin letters are written as digits (the local Qwen3-ASR models write them in Chinese): 一点七B → 1.7B, N一百 → N100, 二十四GB → 24GB. Ordinary Chinese numbers (一下, 三点半, 两个) stay as they are. / 紧挨英文字母的数字改写成阿拉伯数字（本地 Qwen3-ASR 模型会写成中文）：一点七B → 1.7B、N一百 → N100、二十四GB → 24GB；「一下」「三点半」「两个」等普通说法不变。
- Letters spelled out one by one are joined (Qwen3-ASR 1.7B writes them apart): H D M I → HDMI, 24 G B → 24GB, M 5 → M5. Only capital letters; English words and lowercase formulas are left alone. / 逐个念的字母合并成一个词（本地 1.7B 会分开写）：H D M I → HDMI、24 G B → 24GB、M 5 → M5；只处理大写字母，英文单词和小写公式不动。
- Simplified output no longer turns 着 into 著 (用着, 看着) or 幺 into 么. / 输出简体时不再把「着」改成「著」（用着、看着），也不再把「幺」改成「么」。
- Linux packages (`.deb` and AppImage, x86_64 and arm64), built the same way as the official ones. / 新增 Linux 安装包（`.deb` 和 AppImage，x86_64 与 arm64），构建方式与官方版相同。
- Update checks are off: this build would otherwise be replaced by the official release. / 已关闭自动更新，否则会被官方版本覆盖。

## Install / 安装

### macOS

1. Download the DMG for your Mac: `aarch64` for Apple silicon (M1 and later), `x64` for Intel. / 按芯片下载：Apple 芯片（M1 及之后）选 `aarch64`，Intel 选 `x64`。
2. Drag Handy into Applications. It replaces an installed official Handy and keeps its settings and history. / 把 Handy 拖进“应用程序”。会替换已安装的官方 Handy，原有设置和历史保留。
3. The app is not notarized by Apple. On first launch macOS blocks it: open System Settings → Privacy & Security and click "Open Anyway". / 本应用未经 Apple 公证，首次打开会被拦下：到“系统设置 → 隐私与安全性”点“仍要打开”。
4. Grant Microphone and Accessibility when asked. If you used the official Handy, first remove its old entry under Accessibility, then allow again. / 按提示授权麦克风和辅助功能。用过官方 Handy 的，先在“辅助功能”里删掉旧条目，再重新允许。

### Linux

- Debian / Ubuntu: `sudo apt install ./Handy_<version>_amd64.deb` (`arm64` on ARM). / 用 apt 安装对应架构的 `.deb`。
- Other distributions: download the AppImage, `chmod +x` it and run it. / 其他发行版：下载 AppImage，加执行权限后直接运行。
- Wayland needs `wtype` or `dotool` for typing, and global shortcuts are set in the desktop environment (bind them to `handy --toggle-transcription`). See the official README's Linux notes. / Wayland 下需要装 `wtype` 或 `dotool` 才能输入文字，全局快捷键要在桌面环境里设置（绑定到 `handy --toggle-transcription`）。详见官方 README 的 Linux 说明。
- The Linux packages are not signed. The menu-bar and volume features above are tested on macOS only. / Linux 包没有签名；上面菜单栏、音量相关的改动只在 macOS 上测试过。

Online transcription sends your recordings to the provider you choose. / 在线转写会把录音发送给所选的服务商。
