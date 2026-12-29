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

渲染验收（V0 产品渲染包 + V1 独立 CPU 参照 + V2 wgpu 离屏提交与读回；不创建窗口）：

```text
factorio render --case <FA-R01..FA-R11> --out <仓库外产物目录> [--path <安装根>]
```

`FA-R01`–`FA-R09`、`FA-R11` 使用合成场景/合成夹具；`FA-R10` 需 `--path` 指向真实安装并只读加载。每个用例写出 `FA-Rxx.json`（`factorio.render.report/v1`）以及 `baseline` / `current` / `diff` / `zoom_baseline` / `zoom_current` / `zoom_diff` PNG（`FA-R08` 为预期缺失纹理错误，不产出图像）。`status` 非 `passed` 时退出码 1。
