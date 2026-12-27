# LMM

一个使用纯 Rust 编写的桌面 GUI 原型。界面基于 `eframe` / `egui`，不依赖 WebView、HTML、CSS 或 JavaScript。

![LMM 首页预览](docs/preview.png)

## 当前功能

- 左侧深色导航栏，自上而下依次为：首页、管理、游览、下载、备份、关于、设置；品牌副标题为“星露谷mod管理器”。
- 首页居中显示“欢迎使用LMM”和“祝您游玩愉快！”。
- 设置页自动检测星露谷游戏路径，并支持手动修改、保存和重新检测；同时检测 SMAPI、显示版本，并可启动官方安装器进行安装或卸载。
- 点击导航项可切换选中状态；首页和设置页已实现，其余页面暂时保持空白。
- 支持用键盘 `↑` / `↓` 切换页面，并在首尾循环。
- 内置 Noto Sans SC 常规与粗体字重，无需系统自带中文字体；窗口图标由代码在运行时绘制。
- 内容区随窗口缩放，默认窗口为 1120 × 720，最小为 760 × 600。

## 设置页：路径与 SMAPI

![LMM 设置页预览](docs/preview-settings.png)

- **自动检测**：Windows 下读取 Steam 注册表位置，解析 `steamapps/libraryfolders.vdf` 中列出的所有 Steam 库，并检查常见的 GOG、Xbox 安装目录；Linux 和 macOS 也会检查常见的 Steam 目录。检测只访问本机文件系统，不联网。
- **手动修改**：直接编辑路径输入框后点击“保存路径”（或按 `Enter`）。路径可以带引号，保存前会自动去掉首尾引号和空白；路径无效时仍会保存，但会用黄色提示未找到星露谷。
- **重新检测**：重新扫描并应用自动检测结果，同时清除已保存的手动路径；如果本次没有检测到，则保留当前手动路径。
- **恢复自动检测**：清空输入框并保存，会删除手动设置并恢复使用自动检测结果。
- **状态徽标**：设置卡片右上角会显示当前生效路径的来源：`自动检测`、`手动设置` 或 `未检测到`；“自动检测结果”区域始终展示本次扫描到的最新路径。
- **SMAPI 检测**：根据当前生效的游戏路径检查 SMAPI 标记文件（`StardewModdingAPI.exe`、`StardewModdingAPI`，或 `StardewModdingAPI.dll` 与 `smapi-internal` 目录同时存在）。保存新路径或重新检测后会自动刷新 SMAPI 状态。
- **已安装状态**：显示绿色“已安装”徽标，并分别展示 SMAPI 版本与游戏版本。Windows 下读取这两个文件自身的版本资源；游戏版本读取失败时会回退解析 `Stardew Valley.deps.json`。
- **安装 SMAPI**：未安装时显示“安装 SMAPI”按钮。程序会先检查用户文档文件夹下的 LMManager 中是否已有可用的 SMAPI 安装器；有就直接启动，不访问官网。没有时才会访问 [SMAPI 官网](https://smapi.io/)，解析当前最新版的 `SMAPI-x.y.z-installer.zip` 下载链接，显示下载进度，并保存到 `文档\LMManager`。
- **卸载 SMAPI**：已安装时显示“卸载 SMAPI”按钮。它同样优先复用 LMManager 中已经下载或解压的安装器并启动官方脚本，由用户在该脚本窗口中自行选择卸载选项；程序本身不会自动卸载，也不会静默操作安装窗口。
- **交给脚本窗口处理**：程序只负责下载、解压和启动脚本，不会向脚本传递静默安装参数，也不会代替用户点击安装/卸载选项。下载与解压期间相关按钮会暂时禁用，卡片上会显示当前阶段或错误信息。
- **完成后自动刷新**：脚本启动后，设置页会持续检查当前游戏目录；当安装或卸载在脚本窗口中完成时，自动更新“已安装/未安装”状态、版本号和按钮。
- **路径无效时**：显示“待检测”，提示先设置有效的星露谷路径，此时不会显示安装按钮。

### LMManager 文件夹与本地复用

LMM 启动时会在当前用户的“文档”文件夹下创建 `LMManager`（Windows 使用系统的文档 Known Folder，因此 OneDrive 重定向的文档目录也能正确定位）。Windows 默认路径为 `C:\Users\<用户名>\Documents\LMManager`，Linux/macOS 为 `~/Documents/LMManager`。

文件夹内容：

```text
LMManager/
├── 使用说明.txt                  # 中文安装/卸载步骤；已存在时不会被覆盖
├── SMAPI-4.5.2-installer.zip     # 首次从官网下载的原始安装包
├── SMAPI-4.5.2/                  # 已解压的安装器
│   ├── install on Windows.bat    # 已汉化启动提示
│   ├── install on Windows.ps1    # 中文提示与启动逻辑
│   ├── install on Linux.sh       # 已汉化启动提示
│   ├── install on macOS.command  # 已汉化注释
│   ├── internal/
│   └── README.txt
└── .work/                        # 仅在下载/解压期间使用，完成后清理
```

- **优先使用缓存**：点击“安装 SMAPI”或“卸载 SMAPI”时，先找已解压的 `SMAPI-x.y.z` 目录；没有时再找 `SMAPI-x.y.z-installer.zip` 并解压；两者都没有才联网下载。因此安装包只需下载一次。
- **脚本汉化**：三个平台启动脚本中的提示、注释和错误信息已翻译为中文，启动逻辑保持与官方一致。Windows 的 `.bat` 作为启动入口调用同目录的 `install on Windows.ps1`，由 PowerShell 在同一控制台窗口中显示中文提示并启动官方安装器，避免批处理直接输出多字节中文时的解析问题。
- **官方安装器界面**：`internal/` 中的 SMAPI 官方安装器程序本身没有修改，其交互菜单仍为英文；`使用说明.txt` 中写明了中文操作步骤（输入 `1` 安装，输入 `2` 卸载）。
- **解压位置**：只使用 `LMManager` 及其 `.work` 子目录，不再使用系统 `%TEMP%`，避免官方 Windows 脚本把路径误判为“仍在 zip 中运行”。
- **失败清理**：下载或解压失败时会删除不完整的 zip 和 `.work` 中的临时文件；异常退出遗留超过 24 小时的 `.work` 目录会在之后启动时清理。已成功缓存的安装器会保留。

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

测试覆盖了导航顺序、初始页面与循环切换、首页卡片居中、Steam 多库解析、手动路径读写与恢复、重新检测策略、SMAPI 标记检测与版本解析、官网下载链接解析、安装包安全解压、安装进度与完成/失败状态、安装与卸载后的自动刷新，以及无窗口环境下输入路径、点击保存和页面切换的完整交互。

有两个默认忽略的手动验证测试：一个会真实下载并解压官网当前安装包（不会启动安装器或改动游戏目录），另一个会短暂启动一个只写临时标记文件的 Windows 批处理窗口。需要时可运行：

```powershell
cargo test -- --ignored
```

## 项目结构

```text
.
├── assets/fonts/        # 内置中文字体及 OFL 授权文本
├── docs/                # 首页与设置页预览图
├── src/
│   ├── main.rs          # 窗口配置与程序入口
│   ├── app.rs           # 页面状态、导航栏、首页与设置页绘制
│   ├── icons.rs         # 线性图标、运行时应用图标、圆角渐变
│   ├── installer.rs     # 官网下载、zip 解压与安装脚本窗口启动
│   ├── stardew.rs       # 游戏路径检测、SMAPI 状态与版本、设置文件读写
│   └── theme.rs         # 颜色、字体与全局样式
├── Cargo.toml
└── Cargo.lock
```

## 字体授权

`assets/fonts` 中的 Noto Sans SC 字体来自 [notofonts/noto-cjk](https://github.com/notofonts/noto-cjk)，遵循 SIL Open Font License 1.1，完整授权见 [assets/fonts/OFL.txt](assets/fonts/OFL.txt)。
