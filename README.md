# LMM

一个使用纯 Rust 编写的桌面 GUI 原型。界面基于 `eframe` / `egui`，不依赖 WebView、HTML、CSS 或 JavaScript。

![LMM 首页预览](docs/preview.png)

## 当前功能

- 左侧深色导航栏，自上而下依次为：首页、管理、游览、下载、备份、关于、设置；品牌副标题为“星露谷mod管理器”。
- 首页居中显示“欢迎使用LMM”和“祝您游玩愉快！”。
- 设置页自动检测星露谷游戏路径，并支持手动修改、保存和重新检测。
- 点击导航项可切换选中状态；首页和设置页已实现，其余页面暂时保持空白。
- 支持用键盘 `↑` / `↓` 切换页面，并在首尾循环。
- 内置 Noto Sans SC 常规与粗体字重，无需系统自带中文字体；窗口图标由代码在运行时绘制。
- 内容区随窗口缩放，默认窗口为 1120 × 720，最小为 760 × 600。

## 设置页：星露谷路径

![LMM 设置页预览](docs/preview-settings.png)

- **自动检测**：Windows 下读取 Steam 注册表位置，解析 `steamapps/libraryfolders.vdf` 中列出的所有 Steam 库，并检查常见的 GOG、Xbox 安装目录；Linux 和 macOS 也会检查常见的 Steam 目录。检测只访问本机文件系统，不联网。
- **手动修改**：直接编辑路径输入框后点击“保存路径”（或按 `Enter`）。路径可以带引号，保存前会自动去掉首尾引号和空白；路径无效时仍会保存，但会用黄色提示未找到星露谷。
- **重新检测**：重新扫描并应用自动检测结果，同时清除已保存的手动路径；如果本次没有检测到，则保留当前手动路径。
- **恢复自动检测**：清空输入框并保存，会删除手动设置并恢复使用自动检测结果。
- **状态徽标**：设置卡片右上角会显示当前生效路径的来源：`自动检测`、`手动设置` 或 `未检测到`；“自动检测结果”区域始终展示本次扫描到的最新路径。

手动路径保存在当前用户的应用配置目录，不会改动游戏安装目录或注册表：

| 平台 | 手动路径配置文件 |
| --- | --- |
| Windows | `%APPDATA%\LMM\game_path.txt` |
| Linux | `$XDG_CONFIG_HOME/LMM/game_path.txt`，未设置时为 `~/.config/LMM/game_path.txt` |
| macOS | `~/Library/Application Support/LMM/game_path.txt` |

如果没有这个文件，每次启动都会使用自动检测结果。

## 运行

需要 Rust 1.95 或更高版本（使用 Rust 2024 Edition）以及 Cargo。

```powershell
cargo run --release
```

首次构建会下载并编译依赖。构建完成后也可以直接运行：

```powershell
.\target\release\lmm.exe
```

## 测试

```powershell
cargo test
```

测试覆盖了导航顺序、初始页面与循环切换、首页卡片居中、Steam 多库解析、手动路径读写与恢复、重新检测策略，以及无窗口环境下输入路径、点击保存和页面切换的完整交互。

## 项目结构

```text
.
├── assets/fonts/        # 内置中文字体及 OFL 授权文本
├── docs/                # 首页与设置页预览图
├── src/
│   ├── main.rs          # 窗口配置与程序入口
│   ├── app.rs           # 页面状态、导航栏、首页与设置页绘制
│   ├── icons.rs         # 线性图标、运行时应用图标、圆角渐变
│   ├── stardew.rs       # 星露谷自动检测、路径校验与设置文件读写
│   └── theme.rs         # 颜色、字体与全局样式
├── Cargo.toml
└── Cargo.lock
```

## 字体授权

`assets/fonts` 中的 Noto Sans SC 字体来自 [notofonts/noto-cjk](https://github.com/notofonts/noto-cjk)，遵循 SIL Open Font License 1.1，完整授权见 [assets/fonts/OFL.txt](assets/fonts/OFL.txt)。
