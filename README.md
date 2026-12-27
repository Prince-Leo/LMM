# LMM

一个使用纯 Rust 编写的桌面 GUI 原型。界面基于 `eframe` / `egui`，不依赖 WebView、HTML、CSS 或 JavaScript。

![LMM 首页预览](docs/preview.png)

## 当前功能

- 左侧深色导航栏，自上而下依次为：首页、管理、游览、下载、备份、关于、设置；品牌副标题为“星露谷mod管理器”。
- 首页居中显示“欢迎使用LMM”和“祝您游玩愉快！”。
- 点击导航项可切换选中状态；除首页外，其余页面暂时保持空白。
- 支持用键盘 `↑` / `↓` 切换页面，并在首尾循环。
- 内置 Noto Sans SC 常规与粗体字重，无需系统自带中文字体；窗口图标由代码在运行时绘制。
- 内容区随窗口缩放，默认窗口为 1120 × 720，最小为 760 × 600。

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

测试覆盖了导航顺序、初始页面与循环切换、首页卡片居中，以及无窗口环境下模拟鼠标点击后的页面切换与空白内容。

## 项目结构

```text
.
├── assets/fonts/        # 内置中文字体及 OFL 授权文本
├── docs/preview.png     # 界面预览
├── src/
│   ├── main.rs          # 窗口配置与程序入口
│   ├── app.rs           # 页面、状态、导航栏与首页绘制
│   ├── icons.rs         # 线性图标、运行时应用图标、圆角渐变
│   └── theme.rs         # 颜色、字体与全局样式
├── Cargo.toml
└── Cargo.lock
```

## 字体授权

`assets/fonts` 中的 Noto Sans SC 字体来自 [notofonts/noto-cjk](https://github.com/notofonts/noto-cjk)，遵循 SIL Open Font License 1.1，完整授权见 [assets/fonts/OFL.txt](assets/fonts/OFL.txt)。
