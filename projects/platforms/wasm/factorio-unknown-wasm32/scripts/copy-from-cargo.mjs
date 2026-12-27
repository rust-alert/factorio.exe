/**
 * 把 `fa-wasm` 的 release Wasm 复制为平台包根目录的 `fa_bg.wasm`。
 *
 * 目标目录优先读取 `CARGO_TARGET_DIR`（与 cargo 一致），否则回退到仓库内 `target/`。
 */

import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(here, "..");
const repoRoot = resolve(pkgRoot, "../../../..");
const targetDir = process.env.CARGO_TARGET_DIR
    ? resolve(repoRoot, process.env.CARGO_TARGET_DIR)
    : join(repoRoot, "target");
const src = join(targetDir, "wasm32-unknown-unknown", "release", "fa_wasm.wasm");
const dest = join(pkgRoot, "fa_bg.wasm");

if (!existsSync(src)) {
    console.error(
        `找不到 Wasm 产物：${src}\n` +
            `请先 rustup target add wasm32-unknown-unknown，再执行：\n` +
            `  cargo build -p fa-wasm --target wasm32-unknown-unknown --release`,
    );
    process.exit(1);
}

mkdirSync(pkgRoot, { recursive: true });
copyFileSync(src, dest);
console.log(`Wasm 已复制：${src} → ${dest}`);