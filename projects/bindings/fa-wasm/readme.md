# `fa-wasm`

Factorio Wasm 绑定。导出 C ABI，产物拷至 `projects/platforms/wasm/factorio-unknown-wasm32`。

```bash
cargo build -p fa-wasm --target wasm32-unknown-unknown --release
```

桌面游玩仍经 `@game-gpt/factorio` → `fa-napi`。
