# `@game-gpt/factorio-unknown-wasm32`

Wasm 平台包。桌面窗口仍经 `@game-gpt/factorio` 的 `factorio emulate --path`。

加载器默认只实例化真实的 `fa_bg.wasm`：缺文件、损坏或缺少导出时抛出带错误码的
`FactorioWasmError`（`WASM_FILE_MISSING` / `WASM_INSTANTIATE_FAILED` / `WASM_EXPORT_MISSING`），
不会静默回退到 JS。需要 JS 参考实现时必须显式调用 `loadFactorioWasm({ mode: "js" })`。

`fa_bg.wasm` 不进仓库：由 `cargo build -p fa-wasm --target wasm32-unknown-unknown --release`
后执行本包 `copy:wasm` 生成（尊重 `CARGO_TARGET_DIR`）。