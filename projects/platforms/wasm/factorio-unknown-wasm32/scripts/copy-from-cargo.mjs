/**
 * ? `fa-wasm` ? release Wasm ??????? `fa_bg.wasm`?
 */
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pkgRoot = resolve(here, "..");
const repoRoot = resolve(pkgRoot, "../../../..");
const src = join(
    repoRoot,
    "target/wasm32-unknown-unknown/release/fa_wasm.wasm",
);
const dest = join(pkgRoot, "fa_bg.wasm");

if (!existsSync(src)) {
    console.error(
        `??? ${src}\n???rustup target add wasm32-unknown-unknown\n???cargo build -p fa-wasm --target wasm32-unknown-unknown --release`,
    );
    process.exit(1);
}

mkdirSync(pkgRoot, { recursive: true });
copyFileSync(src, dest);
console.log(`??? ? ${dest}`);
