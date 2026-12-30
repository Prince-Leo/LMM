# LMM

**LMM（星露谷模组管理器）** 是一个用 Rust 与 egui 编写的桌面应用，帮助你安装、启用、更新、汉化和备份《星露谷物语》模组。界面不依赖 WebView，数据全部保留在本机。

[![CI](https://github.com/Prince-Leo/LMM/actions/workflows/ci.yml/badge.svg)](https://github.com/Prince-Leo/LMM/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Prince-Leo/LMM?label=release)](https://github.com/Prince-Leo/LMM/releases/latest)
[![License](https://img.shields.io/github/license/Prince-Leo/LMM?label=license)](LICENSE)

<p align="center">
  <img src="docs/preview.png" width="760" alt="LMM 首页">
</p>

## 下载与安装

当前版本：**v1.0.1**。从 [GitHub Releases](https://github.com/Prince-Leo/LMM/releases/latest) 下载 `LMM-Windows-x64-v1.0.1.zip`，解压后运行 `LMM.exe`；可用同页的 `SHA256SUMS.txt` 核对压缩包哈希。

- 系统要求：Windows 10 / 11（64 位）与可用的 OpenGL 图形驱动。
- 无需安装 Rust、.NET、额外运行库或字体。
- 程序不会写入安装目录；模组库、下载、备份和设置均保存在 `文档\LMManager`。
- 也可以[从源码构建](#从源码构建)。

## 功能

- **模组管理** — 导入本地 ZIP 并检查必需前置，通过目录联接启用或停用模组。
  关闭开关不会删除模组文件，也不会覆盖游戏 `Mods` 中已有的文件夹。
- **更新与下载** — 根据 Nexus 当前文件版本检查更新，并接收 `nxm://` 下载。
  导入同 UniqueID 的新版本时会原地更新，保留配置和中文译文。检查更新不会自动下载或安装。
- **AI 汉化** — 扫描单文件和语言目录两种 `i18n` 布局，支持 OpenAI / Anthropic 兼容接口。
  可生成、补全或重新汉化译文；超大文件会按 JSON 结构分片。
- **备份与恢复** — 按需导出模组库，导入时按 UniqueID 跳过冲突，不覆盖现有模组。
  备份只包含模组库，不包含游戏存档。
- **SMAPI 与游戏** — 自动检测游戏目录和 SMAPI，支持安装或卸载 SMAPI，
  以及从 Steam 或 SMAPI 启动游戏。
- **桌面体验** — 单个可执行文件即可运行，界面使用系统自带字体，无账号、无遥测。

## 快速开始

1. 在 **设置** 中确认游戏目录与 SMAPI 状态；浏览、检查更新和 `nxm://` 下载需要配置 Nexus Mods API Key。
2. 在 **管理** 导入模组 ZIP，或在 **下载** 中接管 `nxm://` 后从 Nexus 文件页直接下载。
3. 打开模组卡片的开关即可启用。请先关闭游戏；LMM 会在游戏 `Mods` 中创建目录联接。
4. 可选：在 **汉化** 中配置 AI 接口并生成或润色译文，在 **备份** 中导出或恢复模组库。

## 界面预览

<details>
<summary>查看全部界面截图</summary>

| 管理 | 下载 |
| :---: | :---: |
| [<img src="docs/preview-manage.png" width="400" alt="管理页">](docs/preview-manage.png) | [<img src="docs/preview-download.png" width="400" alt="下载页">](docs/preview-download.png) |

| 汉化 | 游览 |
| :---: | :---: |
| [<img src="docs/preview-localize.png" width="400" alt="汉化页">](docs/preview-localize.png) | [<img src="docs/preview-browse.png" width="400" alt="游览页">](docs/preview-browse.png) |

| 备份 | 设置 |
| :---: | :---: |
| [<img src="docs/preview-backup.png" width="400" alt="备份页">](docs/preview-backup.png) | [<img src="docs/preview-settings.png" width="400" alt="设置页">](docs/preview-settings.png) |

| 关于 | 语言目录汉化 |
| :---: | :---: |
| [<img src="docs/preview-about.png" width="400" alt="关于页">](docs/preview-about.png) | [<img src="docs/preview-localize-directory.png" width="400" alt="语言目录汉化">](docs/preview-localize-directory.png) |

</details>

## 数据与隐私

LMM 的数据保存在当前用户的 `文档\LMManager`：

```text
LMManager/
├── Mods/              # 模组库
├── Downloads/         # NXM 下载
├── Backups/           # 模组库备份
├── mods.json          # 模组库记录
├── nexus_api_key.txt  # 可选：Nexus Mods API Key
├── ai_config.json     # 可选：AI 接口配置
└── game_path.txt      # 可选：手动设置的游戏路径
```

- 不收集遥测，也不会上传模组库或本地配置。
- Nexus Mods 与 AI 接口的 API Key 仅保存在本机，不随程序分发。
- AI 汉化只发送模组名、组件名、文件名、字段路径和翻译文件内容，不发送本地路径或 API Key。
- 只有主动使用浏览、下载、检查更新、AI 汉化、SMAPI 安装或打开网页等功能时才会联网。

## 从源码构建

需要 Rust 1.95 或更高版本（Rust 2024 Edition）与 Cargo。

```powershell
cargo run --release
```

构建完成后，也可以直接运行 `.\target\release\LMM.exe`。运行测试：

```powershell
cargo test
```

## 参与贡献

欢迎提交 Issue 和 Pull Request。开发环境与提交约定见 [CONTRIBUTING.md](CONTRIBUTING.md)，安全问题请按 [SECURITY.md](SECURITY.md) 私下报告。

## 许可与声明

本项目以 [MIT License](LICENSE) 开源，版权归 LMM contributors 所有。

LMM 是社区开发的第三方工具，与 ConcernedApe、SMAPI、Nexus Mods 或任何模组作者没有官方关联。《星露谷物语》及相关名称、模组和商标归各自权利人所有。
