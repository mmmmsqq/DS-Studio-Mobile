# DS Studio Mobile

**DS Studio Mobile** 是一个面向 Android 的自由开源音乐工作站：在手机上完成编曲、录音、混音，并使用内置乐器、效果器和插件。

[下载 APK](https://github.com/mmmmsqq/DS-Studio-Mobile/releases/download/v1.0.0-beta/DSStudio-1.0.0-beta.apk) · [获取源代码](https://github.com/mmmmsqq/DS-Studio-Mobile) · [第三方声明](THIRD_PARTY_NOTICES.md) · [商标声明](TRADEMARKS.md)

> **当前版本是 1.0.0 的测试版（beta）**：功能和接口仍可能变化，欢迎在仓库 issue 中反馈问题。

> 本项目的整体许可证是 **GNU GPL v3.0**。你可以使用、研究、修改、再分发它，也可以收费分发；
> 再分发时需按 GPL 提供对应源代码并保留许可证和署名。详见[许可证](#许可证)。

## 功能

- 编曲与制作：通道机架、步进音序器、钢琴卷帘、播放列表、混音台、自动化。
- 音频编辑：录音、采样器、音色库、音频剪辑。
- 内置乐器与效果器：来自 Lemon Studio 的插件、从 Gridline 移植的插件，以及 DS Studio 新增的 DS 系列插件。
- 工程与文件：支持 `.flm`、`.flp`、MIDI、WAV/FLAC/MP3/OGG 等（以实际版本为准）。
- 中文界面。
- 无账号、无需登录即可使用主要功能。

功能和兼容范围以当前版本为准。本项目**不是** Image-Line 的 FL Studio 或 FL Studio Mobile，也不是 Gridline、Lemon Studio 或 Honeydew 官方发行的版本。

## 下载

| 项目 | 内容 |
|---|---|
| 最新版本 | 1.0.0-beta（测试版） |
| 发布日期 | 2026-12-18 |
| 安装包 | [DS Studio Mobile APK](https://github.com/mmmmsqq/DS-Studio-Mobile/releases/download/v1.0.0-beta/DSStudio-1.0.0-beta.apk) |
| 文件大小 | 约 828 MiB |
| 系统要求 | Android 8.0（API 26）或更高，arm64-v8a / armeabi-v7a |
| SHA-256 | 见 [SHA256SUMS.txt](https://github.com/mmmmsqq/DS-Studio-Mobile/releases/download/v1.0.0-beta/SHA256SUMS.txt) |

APK 使用发布签名，不是 Google Play 版本。可以从浏览器下载安装；首次安装需要在系统里允许“安装未知应用”。

## 获取源代码

按 GNU GPL v3.0 的要求，对应源代码与安装包一同提供：

- 源代码仓库：https://github.com/mmmmsqq/DS-Studio-Mobile
- 本版本标签：v1.0.0-beta
- 源代码压缩包：https://github.com/mmmmsqq/DS-Studio-Mobile/releases/download/v1.0.0-beta/DSStudio-1.0.0-beta-source.tar.gz

源代码包括本项目的修改、构建脚本和第三方组件的对应源码或获取方式。使用的上游项目：

- [Honeydew](https://github.com/daijro/honeydew)（GPL-3.0-or-later）
- [Lemon Studio](https://github.com/ItsAlphaNeon/Lemon-Studio)（GPL-3.0-or-later）
- [Gridline](https://github.com/lolitemaultes/Gridline)（GPL-3.0）

Gridline、Honeydew 与 Lemon Studio 的版权归各自贡献者所有。它们与本项目不是同一个项目，也不为本项目背书。

## 构建

构建环境和步骤可能随版本调整，请以源代码仓库中的文档和 `tools/` 脚本为准。基本流程：

1. 准备 Linux、Rust（含 `aarch64-linux-android` 目标）、Android SDK/NDK、JDK、Gradle。
2. 构建 Rust 动态库，并准备 Android 工程和资源（见 Honeydew 的 Android 构建说明）。
3. 构建并打包 CLAP 插件（Gridline 0.7.9 源代码）以及 AAP 插件宿主。
4. 使用 `tools/dsstudio-apk.sh <底包.apk> <输出.apk>` 或更新后的等价打包脚本生成 APK。

注意：

- 打包脚本中的本地路径、设备路径和签名配置需要改成你自己的环境。
- **不要把签名密钥、密钥口令、个人路径提交到仓库**。
- 修改版的 APK 可以自行签名和安装；本项目不限制用户安装修改过的版本。

## 许可证

除另有说明外，本项目及其修改按 **GNU General Public License v3.0** 发布，完整条款见 [LICENSE.txt](LICENSE.txt)。

为什么是 GPL-3.0 而不是 GPL-3.0-or-later：本项目包含 Gridline 的代码，而 Gridline 只按 GPL-3.0 许可。
因此整个组合作品按 GPL-3.0 分发；来自 Honeydew、Lemon Studio 及其他上游的文件若标注
“GPL-3.0-or-later”，该标注仍适用于那些文件本身。

再分发时你必须：

1. 随安装包或下载页面提供完整的对应源代码（包括你的修改和构建脚本）；
2. 保留 GPL 许可证文本、版权声明和第三方声明；
3. 不添加限制用户修改、再分发或使用源代码的额外条款；
4. 保留 `THIRD_PARTY_NOTICES.md` 和 `licenses/` 中的声明与许可证文本。

本项目按“现状”提供，不附带任何保证；详见 GPL 第 15、16 条。

## 第三方与致谢

完整清单、版权和许可证原文见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。包括但不限于：

- Honeydew、Lemon Studio、Gridline 及其内置和随附组件；
- Dear ImGui、Lua、RtMidi、Signalsmith Stretch、Rubber Band、CLAP、VST3、LV2、libjuice、libplum、
  Monocypher、ARA SDK 等 Gridline 使用的第三方库（见 `licenses/gridline/`）；
- Audio Plugins For Android（MIT）、Kotlin 标准库与 kotlinx-coroutines（Apache-2.0）；
- Inter、JetBrains Mono、Open Sans（SIL OFL 1.1）和 Droid Sans Fallback（Apache-2.0）；
- 音色库来源：包括 Greg Sullivan’s E-Pianos（CC BY 3.0）、MuseScore_General（MIT）以及大量 CC0 素材。

应用图标改编自 afitrose 的 [“Melon”](https://www.freepik.com/icon/melon_5079192)
（Free for commercial use WITH ATTRIBUTION）；修改时请保留署名。

## 参与贡献

欢迎 issue 和 pull request。提交贡献即表示你同意以 GPL-3.0-or-later 授权你的贡献；请不要提交来源不明或与你原项目许可证不兼容的代码、采样、图标或教材素材。若从其他项目复制代码，请保留版权和许可证头，并同步更新 `THIRD_PARTY_NOTICES.md`。

## 商标声明

本项目是独立项目。第三方产品名称和商标归其各自所有者所有；详见 [TRADEMARKS.md](TRADEMARKS.md)。
本项目与 Image-Line、FabFilter、iZotope、Waves、Antares、Xfer Records、Universal Audio、Valhalla DSP、
KSHMR 等公司或品牌没有关联，也未获得其授权或认可。