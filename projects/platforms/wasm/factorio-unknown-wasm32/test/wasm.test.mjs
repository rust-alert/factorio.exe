import assert from "node:assert/strict";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import {
    FactorioWasmError,
    defaultWasmPath,
    loadFactorioWasm,
    platformPackage,
    rustTarget,
} from "../dist/index.js";

function tempFile(name, bytes) {
    const dir = mkdtempSync(path.join(tmpdir(), "fa-wasm-test-"));
    const file = path.join(dir, name);
    writeFileSync(file, bytes);
    return { file, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

test("平台包常量", () => {
    assert.equal(rustTarget, "wasm32-unknown-unknown");
    assert.equal(platformPackage, "@game-gpt/factorio-unknown-wasm32");
});

test("缺少 fa_bg.wasm 明确失败，不静默执行 JS", async () => {
    await assert.rejects(
        () => loadFactorioWasm({ wasmPath: "Z:\\definitely-missing\\fa_bg.wasm" }),
        (err) => err instanceof FactorioWasmError && err.code === "WASM_FILE_MISSING",
    );
});

test("损坏的 wasm 明确失败", async () => {
    const t = tempFile("bad.wasm", Buffer.from("not a wasm module"));
    try {
        await assert.rejects(
            () => loadFactorioWasm({ wasmPath: t.file }),
            (err) => err instanceof FactorioWasmError && err.code === "WASM_INSTANTIATE_FAILED",
        );
    } finally {
        t.cleanup();
    }
});

test("合法但缺少导出的 wasm 明确失败", async () => {
    // 最小合法 wasm 模块：magic + version，无任何导出段
    const emptyModule = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
    const t = tempFile("empty.wasm", emptyModule);
    try {
        await assert.rejects(
            () => loadFactorioWasm({ wasmPath: t.file }),
            (err) => err instanceof FactorioWasmError && err.code === "WASM_EXPORT_MISSING",
        );
    } finally {
        t.cleanup();
    }
});

test("显式 JS 模式单列并标记 kind=js", async () => {
    const bindings = await loadFactorioWasm({ mode: "js" });
    assert.equal(bindings.info().kind, "js");
    assert.equal(bindings.vec2Length(3, 4), 5);
});

test("未知模式直接拒绝", async () => {
    await assert.rejects(() => loadFactorioWasm({ mode: "auto" }), /未知的 Wasm 加载模式/);
});

test("真实 Wasm 产物可实例化并导出函数可用", async () => {
    const wasmPath = defaultWasmPath();
    assert.ok(
        existsSync(wasmPath),
        `缺少 ${wasmPath}：请先 cargo build -p fa-wasm --target wasm32-unknown-unknown --release 并执行 copy:wasm`,
    );
    const bindings = await loadFactorioWasm();
    const info = bindings.info();
    assert.equal(info.kind, "wasm");
    assert.equal(info.npm_package, platformPackage);
    assert.equal(info.version, "0.0.0");
    assert.equal(bindings.vec2Length(3, 4), 5);
});