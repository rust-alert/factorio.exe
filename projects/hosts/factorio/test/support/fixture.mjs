/**
 * 测试自有夹具：在临时目录里搭最小 Factorio 安装根（不含任何商业素材）。
 *
 * 目录结构与 Rust `fa_game::install` 单测、JS `scripts/install-check.mjs`、
 * TS `src/install.ts` 共用；每端测试都覆盖同一组场景与错误码。
 */

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

/**
 * @param {string} tag
 * @returns {{ root: string, write(rel: string, text: string): void, path(rel?: string): string, cleanup(): void }}
 */
export function makeInstallFixture(tag = "case") {
    const root = mkdtempSync(path.join(tmpdir(), `fa-install-fixture-${tag}-`));
    const api = {
        root,
        path(rel = "") {
            return rel ? path.join(root, rel) : root;
        },
        write(rel, text) {
            const p = path.join(root, rel);
            mkdirSync(path.dirname(p), { recursive: true });
            writeFileSync(p, text, "utf8");
        },
        cleanup() {
            rmSync(root, { recursive: true, force: true });
        },
    };
    return api;
}

/**
 * 写一套完整、通过校验的最小夹具。
 * @param {string} tag
 * @param {{ version?: string, withExe?: boolean }} [opts]
 */
export function makeValidInstall(tag = "valid", opts = {}) {
    const { version = "2.1.28", withExe = process.platform === "win32" } = opts;
    const fx = makeInstallFixture(tag);
    fx.write("data/core/info.json", JSON.stringify({ name: "core", version: "2.0.0" }));
    fx.write("data/core/data.lua", "data = data or { raw = {} }\n");
    fx.write("data/base/data.lua", "data = data or { raw = {} }\n");
    fx.write("data/base/info.json", JSON.stringify({ name: "base", version }));
    if (withExe) {
        fx.write("bin/x64/factorio.exe", "stub");
    }
    return fx;
}

/** 与 Rust/JS/TS 三端测试一致的夹具场景表。 */
export const INSTALL_CASES = [
    { name: "empty", code: "INSTALL_PATH_EMPTY" },
    { name: "missing", code: "INSTALL_NOT_FOUND" },
    { name: "file", code: "INSTALL_NOT_DIRECTORY" },
    { name: "no-data", code: "INSTALL_DATA_MISSING" },
    { name: "no-base", code: "INSTALL_DATA_MISSING" },
    { name: "no-data-lua", code: "INSTALL_FILE_MISSING" },
    { name: "no-info-json", code: "INSTALL_FILE_MISSING" },
    { name: "bad-info-json", code: "INSTALL_INFO_INVALID" },
    { name: "old-version", code: "INSTALL_VERSION_UNSUPPORTED" },
    { name: "no-exe", code: process.platform === "win32" ? "INSTALL_PLATFORM_BINARY_MISSING" : null },
];

/**
 * 按场景名构造夹具并返回检查目标；调用方负责 cleanup。
 * @param {string} name
 * @param {{ platform?: NodeJS.Platform }} [opts]
 */
export function buildInstallCase(name, opts = {}) {
    const platform = opts.platform ?? process.platform;
    switch (name) {
        case "empty": {
            return { target: "   ", cleanup() {} };
        }
        case "missing": {
            const fx = makeInstallFixture("missing");
            return { target: path.join(fx.root, "nope"), cleanup: fx.cleanup };
        }
        case "file": {
            const fx = makeInstallFixture("file");
            fx.write("a-file", "x");
            return { target: fx.path("a-file"), cleanup: fx.cleanup };
        }
        case "no-data": {
            const fx = makeInstallFixture("no-data");
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "no-base": {
            const fx = makeValidInstall("no-base", { withExe: platform === "win32" });
            rmSync(fx.path("data/base"), { recursive: true, force: true });
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "no-data-lua": {
            const fx = makeValidInstall("no-lua", { withExe: platform === "win32" });
            rmSync(fx.path("data/base/data.lua"));
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "no-info-json": {
            const fx = makeValidInstall("no-info", { withExe: platform === "win32" });
            rmSync(fx.path("data/core/info.json"));
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "bad-info-json": {
            const fx = makeValidInstall("bad-info", { withExe: platform === "win32" });
            fx.write("data/base/info.json", "{ not json");
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "old-version": {
            const fx = makeValidInstall("old-version", { version: "1.1.110", withExe: platform === "win32" });
            return { target: fx.root, cleanup: fx.cleanup };
        }
        case "no-exe": {
            const fx = makeValidInstall("no-exe", { withExe: false });
            return { target: fx.root, cleanup: fx.cleanup };
        }
        default:
            throw new Error(`未知夹具场景：${name}`);
    }
}