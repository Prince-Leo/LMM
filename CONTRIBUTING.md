# 参与贡献

欢迎提交问题报告和改进。提交前请先确认问题可以在最新版本中复现。

## 开发环境

- Windows 10 / 11，64 位（正式分发目标）。
- Rust 1.95 或更高版本，使用 Cargo。
- 界面使用系统自带的中文字体；Windows 上优先使用 Microsoft YaHei。

## 本地检查

提交前请运行：

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

部分手动验证测试默认忽略，运行 `cargo test -- --ignored` 会访问网络、启动短暂的 Windows 批处理窗口，请按需执行。

## 约定

- 界面文案使用简体中文。
- 涉及模组文件和游戏目录的改动需要额外注意失败回滚和数据保护。
- 新功能或缺陷修复应尽量补充自动化测试。
- 不要提交 `target/`、`dist/`、`LMManager/`、Nexus API Key、AI API Key 或本机配置。
- 界面和功能变化请同步更新 README 与预览图。
- 发布版本统一在 `Cargo.toml` 的 `version` 修改（应用界面、User-Agent 与 Windows 文件版本均读取 `CARGO_PKG_VERSION`），并同步 README、`SECURITY.md` 与预览图中的版本字样。
- 贡献内容按 MIT License 授权。
