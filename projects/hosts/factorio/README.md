# `@game-gpt/factorio`

Factorio（异星工厂）产品入口。窗口只能经：

```text
factorio emulate --path <Factorio 安装根>
```

素材：

```text
factorio unpack --path <安装根> --out <仓库外目录>
factorio extract --path <安装根> --out <仓库外目录>
```

须指向含 `data/base` 与 `data/core` 的 Factorio 安装。本包不附带商业素材。

产品级 Headless（不创建窗口、不占用 GPU、不派生子进程；默认使用自包含合成夹具）：

```text
factorio headless --case <FA-H01..FA-H12> [--seed N] [--path <安装根>] [--report <文件>]
```

输出 `factorio.headless.report/v1` JSON：版本、用例/种子/时间序列、实际逻辑步与系统计数、输入交付与消费、断言明细、中止原因、世界摘要、进程/窗口/设备观察与首差位置。`--path` 仅 `FA-H01` 会用真实安装执行数据阶段与单步运行。
