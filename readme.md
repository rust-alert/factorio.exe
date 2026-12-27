# Factorio（Rust rewrite）

用 Rust + Spark 运行时重写的 **Factorio（异星工厂）** 客户端实验仓。

**本仓库不是引擎。** Spark 是引擎，本仓是游戏。

运行前你必须拥有并安装 Factorio（Steam / GOG 等均可）。

- `--path` 必须指向 **Factorio 安装根**（该目录下要有 `data/base/`、`data/core/`）。
- 本仓库 **不附带**、也 **不重新分发**任何商业素材或从安装中批量导出的内容数据包。
- 图片、音频、字体与 Lua 原型在运行时从用户的 Factorio 安装中只读加载。玩法定义以数据阶段 `data.raw` 为权威，vanilla 与 mod 使用同一套加载机制。
- 原版不支持的平台可导入由用户从自己安装生成的私有运行包。该运行包由用户自行保管和传输，本项目不上传、托管或分发。
- 没有 Factorio 安装根时，CLI 会直接失败，不会静默降级。

## 本机启动

```bash
pnpm install
pnpm launch
```

`pnpm launch` 会编译当前 Rust 与 TypeScript，再从本机 Steam 库找到 Factorio 安装根，并调用：

```text
factorio emulate --path <安装根>
```

安装不在默认库时：

```bash
pnpm launch -- --path "<Factorio 安装根>"
```

发布构建：`pnpm launch -- --release`。

只校验参数与安装根（不构建、不开窗）：`pnpm launch -- --check`。
`--path` 缺值、重复、与 `--discover` 冲突都会在编译前失败（稳定错误码 `LAUNCH_*` / `INSTALL_*`）。
安装校验条件与错误码见 `scripts/install-check.mjs`（与 Rust `fa_game::install`、TS `install.ts` 同一套）。

环境变量：

| 变量             | 含义                                 |
|------------------|--------------------------------------|
| `FA_NATIVE_NODE` | 可选，强制指定 `.node` 路径          |

`--path` 只作为 `emulate` 参数传递，不写入进程全局环境变量。

## 素材命令

窗口以外还可以：

```bash
factorio validate --path <Factorio 安装根>
factorio unpack --path <Factorio 安装根> --out <仓库外目录>
factorio extract --path <Factorio 安装根> --out <仓库外目录> [--only iron-plate]
```

`extract` 会先用 Spark 像素图校验 PNG 可读再写出。输出目录不能在本仓库或 Factorio 安装目录内。

## 测试

```bash
cargo test --locked --workspace            # 夹具数据阶段、宿主状态、安装校验单测
cargo test --locked -p fa-core --test data_stage -- --ignored   # 真实安装专项（需 FA_TEST_INSTALL）
node scripts/build/napi.mjs && pnpm build
node --test projects/hosts/factorio/test   # 安装判定、启动器、会话状态
node --test projects/platforms/wasm/factorio-unknown-wasm32/test   # Wasm 加载器（需先复制 fa_bg.wasm）
```

## 开发构建

Spark 依赖根 `Cargo.toml` 的 git `dev` 分支。本机已有检出时，把 `.cargo/config.toml.example` 复制为 `.cargo/config.toml`（不入库），用 path 覆盖。不要改 `Cargo.toml`。

```bash
cargo check -p fa-napi
```
