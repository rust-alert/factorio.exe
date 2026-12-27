import assert from "node:assert/strict";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { test } from "node:test";

import { FactorioInstallError, inspectInstall, validateInstall } from "../dist/index.js";
import * as mirror from "../../../../scripts/install-check.mjs";
import { INSTALL_CASES, buildInstallCase, makeValidInstall } from "./support/fixture.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..", "..");

test("夹具场景在 TS 与启动器 JS 中给出一致错误码", () => {
    for (const c of INSTALL_CASES) {
        if (c.code === null) {
            continue;
        }
        const built = buildInstallCase(c.name);
        try {
            const tsResult = inspectInstall(built.target);
            const jsResult = mirror.inspectInstall(built.target);
            assert.equal(tsResult.ok, false, `${c.name}：TS 应拒绝`);
            assert.equal(jsResult.ok, false, `${c.name}：JS 应拒绝`);
            assert.equal(tsResult.error.code, c.code, `${c.name}：TS 错误码`);
            assert.equal(jsResult.error.code, c.code, `${c.name}：JS 错误码`);
        } finally {
            built.cleanup();
        }
    }
});

test("合法安装通过校验并给出规范化根与版本", () => {
    const fx = makeValidInstall("ok", { version: "2.1.28" });
    try {
        const ts = validateInstall(fx.root);
        const js = mirror.validateInstall(fx.root);
        assert.equal(ts.version, "2.1.28");
        assert.equal(js.version, "2.1.28");
        assert.equal(ts.root.toLowerCase(), js.root.toLowerCase());
        assert.ok(path.isAbsolute(ts.root));
        // 相对路径与前后空白都应接受
        const rel = path.relative(process.cwd(), fx.root);
        assert.equal(validateInstall(`  ${rel}  `).version, "2.1.28");
    } finally {
        fx.cleanup();
    }
});

test("validateInstall 抛出的错误带稳定 code", () => {
    const built = buildInstallCase("no-data");
    try {
        assert.throws(
            () => validateInstall(built.target),
            (err) => err instanceof FactorioInstallError && err.code === "INSTALL_DATA_MISSING",
        );
        assert.throws(
            () => mirror.validateInstall(built.target),
            (err) => err instanceof mirror.InstallCheckError && err.code === "INSTALL_DATA_MISSING",
        );
    } finally {
        built.cleanup();
    }
});

test("平台参数可显式指定：非 Windows 不要求 factorio.exe", () => {
    const fx = makeValidInstall("no-exe-linux", { withExe: false });
    try {
        assert.equal(inspectInstall(fx.root, "linux").ok, true);
        assert.equal(mirror.inspectInstall(fx.root, "linux").ok, true);
        const win = inspectInstall(fx.root, "win32");
        assert.equal(win.ok, false);
        if (!win.ok) {
            assert.equal(win.error.code, "INSTALL_PLATFORM_BINARY_MISSING");
        }
        const winJs = mirror.inspectInstall(fx.root, "win32");
        assert.equal(winJs.ok, false);
        if (!winJs.ok) {
            assert.equal(winJs.error.code, "INSTALL_PLATFORM_BINARY_MISSING");
        }
    } finally {
        fx.cleanup();
    }
});

test("包含中文与空格的安装路径可用", () => {
    const fx = makeValidInstall("中文 空格 路径");
    try {
        const info = validateInstall(fx.root);
        assert.equal(info.version, "2.1.28");
    } finally {
        fx.cleanup();
    }
});

test("启动器模块可被直接导入（launch.mjs 的解析函数不触发构建）", async () => {
    const mod = await import(pathToFileURL(path.join(repoRoot, "scripts", "launch.mjs")).href);
    assert.equal(typeof mod.parseArgs, "function");
    assert.equal(typeof mod.resolveInstall, "function");
});