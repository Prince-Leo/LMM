# LMM

一个使用纯 Rust 编写的桌面 GUI 原型。界面基于 `eframe` / `egui`，不依赖 WebView、HTML、CSS 或 JavaScript。

![LMM 首页预览](docs/preview.png)

## 当前功能

- 左侧深色导航栏，自上而下依次为：首页、管理、游览、下载、备份、关于、设置；品牌副标题为“星露谷mod管理器”。
- 首页居中显示“欢迎使用LMM”和“祝您游玩愉快！”。
- 设置页顶部可配置并验证 Nexus Mods API Key，下方可自动检测或手动设置星露谷游戏路径，并检测、安装或卸载 SMAPI。
- 游览页通过 Nexus Mods API 显示星露谷模组，支持按最新发布、最近更新、热门趋势切换，并可刷新列表或在浏览器中打开模组页面。未配置 API Key 时只提示前往设置页。
- 管理页在游戏目录或 SMAPI 尚未配置时提示缺失项，并引导前往设置页。
- 下载、备份、关于页暂未实现；“管理”页在基础配置齐全后暂为空白。
- 支持用键盘 `↑` / `↓` 切换页面，并在首尾循环。
- 内置 Noto Sans SC 常规与粗体字重，无需系统自带中文字体；窗口图标由代码在运行时绘制。
- 内容区随窗口缩放，默认窗口为 1120 × 720，最小为 760 × 600。

## LMManager 数据目录

LMM 启动时会在当前用户的“文档”文件夹下创建 `LMManager`，并统一在这里保存程序产生的持久化数据。Windows 使用系统的文档 Known Folder，因此 OneDrive 重定向的文档目录也能正确定位；默认路径为 `C:\Users\<用户名>\Documents\LMManager`，Linux/macOS 为 `~/Documents/LMManager`。

```text
LMManager/
├── SMAPI 4.5.2 installer/        # 原始解压目录，保持官方原样
│   ├── install on Windows.bat    # 原始官方脚本，未汉化
│   ├── install on Linux.sh
│   ├── install on macOS.command
│   ├── internal/
│   └── README.txt
├── game_path.txt                 # 可选：手动设置的游戏路径
└── nexus_api_key.txt             # 可选：已验证的 Nexus Mods API Key
```

- **保持纯粹**：SMAPI 安装器只保留从压缩包解压出来的原始目录。LMManager 不保存 zip、不生成 `.work`、不生成使用说明、不添加 PowerShell 辅助脚本，也不改写官方启动脚本。除上述原始安装器目录外，程序只会写入 `game_path.txt` 和 `nexus_api_key.txt` 两个可选配置文件。
- **旧配置自动迁移**：旧版本曾把 `game_path.txt`、`nexus_api_key.txt` 保存在 `%APPDATA%\LMM`（Windows）或对应平台的应用配置目录。新版本启动时会尝试把这两个文件迁移到 LMManager；如果目标文件已存在就不覆盖，旧文件保留在原处；迁移成功后删除旧文件，旧目录为空时一并删除。
- **优先使用本地安装器**：点击“安装 SMAPI”或“卸载 SMAPI”时，程序在 LMManager 中查找包含当前平台安装脚本的目录（支持官方原始文件夹名、嵌套一层或直接解压到根目录）；找到就直接启动，完全跳过网络下载。存在多个版本时选择版本号最高的一个。
- **临时下载与解压**：只有 LMManager 中没有任何可用安装器时，才从官网下载到系统临时目录 `%TEMP%\LMM\smapi-staging` 并在那里解压。这个目录只在下载、解压期间使用，不属于持久化数据；成功后只把原始解压目录移动到 LMManager，压缩包和临时文件随即删除。若临时目录与“文档”不在同一磁盘，会自动改为递归复制后删除临时文件。
- **启动位置**：程序一定会先把解压目录移动到 LMManager，再启动安装脚本，因此不会从 `%TEMP%` 中运行，避免官方 Windows 脚本的 zip 路径误判。
- **失败与残留清理**：下载或解压失败时删除本次临时目录，不会在 LMManager 中留下半成品；异常退出遗留超过 24 小时的临时目录会在之后启动时清理。

## 设置页：路径与 SMAPI

![LMM 设置页预览](docs/preview-settings.png)

设置页从上到下依次显示 Nexus Mods API Key、游戏目录和 SMAPI 三张卡片；窗口高度不足时可滚动查看。

- **自动检测**：Windows 下读取 Steam 注册表位置，解析 `steamapps/libraryfolders.vdf` 中列出的所有 Steam 库，并检查常见的 GOG、Xbox 安装目录；Linux 和 macOS 也会检查常见的 Steam 目录。检测只访问本机文件系统，不联网。
- **手动修改**：直接编辑路径输入框后点击“保存路径”（或按 `Enter`）。路径可以带引号，保存前会自动去掉首尾引号和空白；路径无效时仍会保存，但会用黄色提示未找到星露谷。
- **重新检测**：重新扫描并应用自动检测结果，同时清除已保存的手动路径；如果本次没有检测到，则保留当前手动路径。
- **恢复自动检测**：清空输入框并保存，会删除手动设置并恢复使用自动检测结果。
- **状态徽标**：设置卡片的路径区域会显示当前生效路径的来源：`自动检测`、`手动设置` 或 `未检测到`；“自动检测结果”区域始终展示本次扫描到的最新路径。手动路径保存在 `文档\LMManager\game_path.txt`，重启后仍会沿用；没有这个文件时每次启动都会使用自动检测结果。
- **SMAPI 检测**：根据当前生效的游戏路径检查 SMAPI 标记文件（`StardewModdingAPI.exe`、`StardewModdingAPI`，或 `StardewModdingAPI.dll` 与 `smapi-internal` 目录同时存在）。保存新路径或重新检测后会自动刷新 SMAPI 状态。
- **已安装状态**：显示绿色“已安装”徽标，并分别展示 SMAPI 版本与游戏版本。Windows 下读取这两个文件自身的版本资源；游戏版本读取失败时会回退解析 `Stardew Valley.deps.json`。
- **安装 SMAPI**：未安装时显示“安装 SMAPI”按钮。程序会先检查 LMManager 中是否已有原始解压的 SMAPI 安装器；有就直接启动，不访问官网。没有时才会访问 [SMAPI 官网](https://smapi.io/)，解析当前最新版的 `SMAPI-x.y.z-installer.zip` 下载链接并下载。
- **卸载 SMAPI**：已安装时显示“卸载 SMAPI”按钮。它同样优先复用 LMManager 中已经解压好的原始安装器并启动官方脚本，由用户在该脚本窗口中自行选择卸载选项；程序本身不会自动卸载，也不会静默操作安装窗口。
- **交给脚本窗口处理**：程序只负责下载、解压和启动脚本，不会向脚本传递静默安装参数，也不会代替用户点击安装/卸载选项。下载与解压期间相关按钮会暂时禁用，卡片上会显示当前阶段或错误信息。
- **完成后自动刷新**：脚本启动后，设置页会持续检查当前游戏目录；当安装或卸载在脚本窗口中完成时，自动更新“已安装/未安装”状态、版本号和按钮。
- **路径无效时**：显示“待检测”，提示先设置有效的星露谷路径，此时不会显示安装按钮。

## 设置页：Nexus Mods API Key

- **配置入口**：API Key 只在“设置”页顶部的“Nexus Mods API Key”卡片中配置。游览页不提供输入框或“Key 设置”按钮。
- **保存并验证**：粘贴 API Key 后点击“保存并验证”（或在输入框中按 `Enter`）。程序先请求 `https://api.nexusmods.com/v1/users/validate.json` 验证 Key，验证通过后才写入 LMManager；验证失败时显示错误，已保存的旧 Key 不会被覆盖。
- **获取 Key**：卡片上的“获取 Nexus API Key ↗”会打开 Nexus Mods 的 API 设置页面；需要在 Nexus Mods 账户设置中生成 API Key。
- **清除 Key**：已配置时显示“清除 Key”按钮，点击后会删除 `nexus_api_key.txt` 并清空内存中的密钥。
- **本地保存**：验证通过的 Key 保存在 `文档\LMManager\nexus_api_key.txt`，不会写入源码、日志或发送到除 Nexus Mods API 之外的任何地址。该文件是纯文本，请注意本机账户安全；Linux/macOS 下写入时会设置为仅当前用户可读写（0600）。
- **状态显示**：卡片会显示“已配置/未配置”徽标、当前验证状态以及成功或错误提示。切换到游览页时会自动使用最新 Key：新 Key 会重新加载列表，清除 Key 后会回到未配置提示。

## 游览页：Nexus Mods 模组

![LMM 游览页 API Key 提醒](docs/preview-browse.png)

- **未配置时**：只显示“尚未配置 Nexus API Key”提示卡和“前往设置”按钮，不在本页收集或保存 API Key；点击按钮会跳到设置页顶部的 Key 配置卡片。
- **已配置时**：自动请求当前列表并显示模组。三个分类为 `最新发布`、`最近更新`、`热门趋势`，分别对应 v1 API 的 `latest_added.json`、`latest_updated.json`、`trending.json` 端点，游戏域名为 `stardewvalley`。Nexus API 每个列表返回约 10 个缓存结果，当前版本不做分页。
- **模组卡片**：显示模组名称、作者、版本、最近更新日期、简介、推荐数、下载数，以及“在 Nexus 查看 ↗”链接。点击链接会在系统默认浏览器中打开 `https://www.nexusmods.com/stardewvalley/mods/<mod_id>`。当前版本不直接显示模组缩略图。
- **列表操作**：点击“刷新”可重新获取当前列表；切换分类会自动请求对应列表。
- **错误提示**：API Key 无效或过期（HTTP 401/403）时显示错误提示、主按钮“前往设置”和次按钮“重试”，不会静默删除 Key；HTTP 429 会提示请求过于频繁；网络错误和 JSON 解析错误会显示在页面中并允许重试。

## 管理页：基础配置提醒

![LMM 管理页配置提醒](docs/preview-manage.png)

- **缺少游戏目录或 SMAPI 时**：显示“请先完成基础配置”，列出“星露谷游戏目录（已配置/未配置）”和“SMAPI（已安装/未安装）”，并只针对缺少的项目显示提示。
- **前往设置**：点击“前往设置”会切换到设置页，由用户在那里配置游戏路径、安装 SMAPI 或配置 Nexus API Key；管理页本身不直接编辑这些配置。
- **基础配置齐全后**：当前版本的管理功能尚未实现，此时管理页内容区暂时保持空白。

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

默认运行 50 项自动化测试（另有 3 项默认忽略的手动验证测试）。覆盖范围包括导航顺序、初始页面与循环切换、首页卡片居中、Steam 多库解析、手动路径读写与恢复、重新检测策略、LMManager 统一配置与旧配置迁移、SMAPI 标记检测与版本解析、官网下载链接解析、安装包安全解压、LMManager 仅保留原始解压目录和配置文件、本地缓存复用不联网、跨磁盘复制、安装进度与完成/失败状态、安装与卸载后的自动刷新、Nexus API Key 本地存取与验证流程、API 返回数据解析与计数/日期格式化、游览页 Key 提醒和模组卡片渲染、管理页缺失提醒与跳转设置，以及无窗口环境下输入路径、点击保存和页面切换的完整交互。

有三个默认忽略的手动验证测试：一个会真实下载并解压官网当前安装包（不会启动安装器或改动游戏目录），一个会短暂启动一个只写临时标记文件的 Windows 批处理窗口，还有一个会用无效测试 Key 请求 Nexus API 验证 401 错误提示。需要时可运行：

```powershell
cargo test -- --ignored
```

## 项目结构

```text
.
├── assets/fonts/        # 内置中文字体及 OFL 授权文本
├── docs/                # 首页、设置页、游览页与管理页预览图
├── src/
│   ├── main.rs          # 窗口配置与程序入口
│   ├── app.rs           # 页面状态、导航栏、首页、设置页与管理页绘制
│   ├── browse.rs        # 设置页中的 Nexus API Key 配置与游览页模组浏览
│   ├── config.rs        # LMManager 数据目录、配置文件路径与旧配置迁移
│   ├── icons.rs         # 线性图标、运行时应用图标、圆角渐变
│   ├── installer.rs     # 官网下载、zip 解压与安装脚本窗口启动
│   ├── stardew.rs       # 游戏路径检测、SMAPI 状态与版本、设置文件读写
│   └── theme.rs         # 颜色、字体与全局样式
├── Cargo.toml
└── Cargo.lock
```

## 字体授权

`assets/fonts` 中的 Noto Sans SC 字体来自 [notofonts/noto-cjk](https://github.com/notofonts/noto-cjk)，遵循 SIL Open Font License 1.1，完整授权见 [assets/fonts/OFL.txt](assets/fonts/OFL.txt)。
