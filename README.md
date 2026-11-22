# AF Selector

AF Selector 是 macOS 上的 A 股盘后研究工作台。打开内置样本或导入日线和股票池，在本机试跑筛选规则、比较信号、核对原始行情。应用使用 Rust、SQLite 和系统 WebView。

## 启动

在装有 Xcode Command Line Tools 和 Rust 1.94 或更新版本的 Mac 上，从仓库根目录运行：

```sh
make build
open "desktop/target/release/AF Selector.app"
```

首次打开会生成包含 3 只股票和 90 个样本交易日的离线项目。在「策略中心」可直接运行放量突破与缩量回踩，也可选择盘后选股、区间回放、个股复盘、复盘报告或策略对照。进入「策略研究」可调整选股规则，在「工作流」中发布的研究流程也会出现在策略中心。

- [桌面使用指南与行情接入](desktop/README.md)
- [首批策略的研究依据与验证方法](docs/strategies.md)
- [离线验收记录与命令](docs/plans/2026-11-22-quant-workbench-m1-m2-acceptance.md)

根目录的 `make run` 启动开发版，`make test` 运行 Rust 测试，`make check` 检查格式和 Clippy。历史 Web 版的设计和发布记录保存在 Git 历史及既有文档中。
