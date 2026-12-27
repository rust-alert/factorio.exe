import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { test } from "node:test";

import { loadFactorio, resolveNative, resolveNativePath, WASM_PLATFORM_PACKAGE } from "../dist/index.js";

const requireAddon = createRequire(import.meta.url);

function requireAddonPath() {
    // 本地/CI 必须先 node scripts/build/napi.mjs 生成 .node；缺失时明确失败，不跳过。
    try {
        return resolveNativePath();
    } catch (error) {
        assert.fail(`未找到原生 addon，请先构建：${error instanceof Error ? error.message : String(error)}`);
    }
}

test("显式平台选择：当前平台可解析，WASM/未知/错平台请求被拒绝", () => {
    const addonPath = requireAddonPath();
    const current = `@game-gpt/factorio-${process.platform}-${process.arch === "x64" ? "x64" : process.arch}`;
    if (process.platform === "win32" && process.arch === "x64") {
        const resolved = resolveNative({ platformPackage: "@game-gpt/factorio-win32-x64" });
        assert.equal(resolved.path, addonPath);
        assert.equal(current, "@game-gpt/factorio-win32-x64");
    }
    assert.throws(() => resolveNative({ platformPackage: WASM_PLATFORM_PACKAGE }), /只加载原生/);
    assert.throws(() => resolveNative({ platformPackage: "@game-gpt/factorio-nope" }), /不受支持的原生平台包/);
    const wrong = process.platform === "win32" ? "@game-gpt/factorio-linux-x64" : "@game-gpt/factorio-win32-x64";
    assert.throws(() => resolveNative({ platformPackage: wrong }), /平台包不匹配/);
});

test("FA_NATIVE_NODE 指向不存在的文件时直接报错", () => {
    const saved = process.env.FA_NATIVE_NODE;
    process.env.FA_NATIVE_NODE = "Z:\\definitely-missing\\fa.node";
    try {
        assert.throws(() => resolveNativePath(), /FA_NATIVE_NODE/);
    } finally {
        if (saved === undefined) {
            delete process.env.FA_NATIVE_NODE;
        } else {
            process.env.FA_NATIVE_NODE = saved;
        }
    }
});

test("宿主初始状态 idle、无原型计数", () => {
    requireAddonPath();
    const host = loadFactorio();
    const state = host.sessionState();
    assert.equal(state.status, "idle");
    assert.equal(state.prototypes, undefined);
    assert.equal(host.prototypeCount(), undefined);
    assert.equal(host.info().npmPackage, "@game-gpt/factorio");
});

test("同一宿主失败后状态为 failed 且不保留旧计数；另一宿主互不串值", () => {
    const addonPath = requireAddonPath();
    const a = loadFactorio();
    const addon = requireAddon(addonPath);
    const rawB = new addon.JsFactorioHost();
    assert.equal(rawB.sessionState().status, "idle");

    assert.throws(() => a.emulate("Z:\\definitely-missing-factorio"), /INSTALL_/);
    const afterA = a.sessionState();
    assert.equal(afterA.status, "failed");
    assert.equal(afterA.prototypes, undefined);
    assert.match(afterA.error ?? "", /^INSTALL_/);
    assert.equal(a.prototypeCount(), undefined);

    const afterB = rawB.sessionState();
    assert.equal(afterB.status, "idle");
    assert.equal(afterB.error, undefined);
    assert.equal(rawB.prototypeCount(), undefined);
});

test("validatePath 失败带 Rust 稳定错误码且不改变会话状态", () => {
    const addonPath = requireAddonPath();
    const addon = requireAddon(addonPath);
    const host = new addon.JsFactorioHost();
    assert.equal(host.sessionState().status, "idle");
    assert.throws(() => host.validatePath("Z:\\definitely-missing-factorio"), /INSTALL_/);
    assert.equal(host.sessionState().status, "idle");
});