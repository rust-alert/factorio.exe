import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

import { buildInstallCase, makeValidInstall } from "./support/fixture.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..", "..");
const launchScript = path.join(repoRoot, "scripts", "launch.mjs");

function runLaunch(args, opts = {}) {
    return spawnSync(process.execPath, [launchScript, ...args], {
        cwd: opts.cwd ?? repoRoot,
        encoding: "utf8",
        env: { ...process.env, ...(opts.env ?? {}) },
        windowsHide: true,
    });
}

const ARG_CASES = [
    { name: "--path 缺值不回退自动发现", args: ["--check", "--path"], code: "LAUNCH_PATH_MISSING_VALUE" },
    { name: "--path= 空值", args: ["--check", "--path="], code: "INSTALL_PATH_EMPTY" },
    { name: "--path 空白", args: ["--check", "--path", "   "], code: "INSTALL_PATH_EMPTY" },
    { name: "重复 --path 冲突", args: ["--check", "--path", "a", "--path", "b"], code: "LAUNCH_PATH_CONFLICT" },
    { name: "--path 与 --discover 冲突", args: ["--check", "--path", "a", "--discover"], code: "LAUNCH_OPTION_CONFLICT" },
    { name: "未知参数", args: ["--check", "--nope"], code: "LAUNCH_UNKNOWN_ARG" },
];

test("启动器参数错误在编译前失败并给出稳定错误码", () => {
    for (const c of ARG_CASES) {
        const res = runLaunch(c.args);
        assert.notEqual(res.status, 0, `${c.name} 必须失败`);
        assert.match(res.stderr, new RegExp(c.code), `${c.name}：stderr=${res.stderr}`);
        assert.doesNotMatch(res.stdout, /cargo build/, `${c.name} 不应触发构建`);
    }
});

test("显式 --path 的安装错误码与 Rust/TS 一致且不触发构建", () => {
    for (const name of ["missing", "file", "no-data", "no-base", "no-data-lua", "bad-info-json", "old-version", "no-exe"]) {
        const built = buildInstallCase(name);
        try {
            const res = runLaunch(["--check", "--path", built.target]);
            assert.notEqual(res.status, 0, `${name} 必须失败`);
            assert.match(res.stderr, /INSTALL_[A-Z_]+/, `${name}：stderr=${res.stderr}`);
            assert.doesNotMatch(res.stdout, /cargo build/, `${name} 不应触发构建`);
        } finally {
            built.cleanup();
        }
    }
});

test("显式有效路径（含中文与空格）在 --check 下通过且不构建", () => {
    const fx = makeValidInstall("中文 空格 path");
    try {
        const res = runLaunch(["--check", "--path", fx.root]);
        assert.equal(res.status, 0, res.stderr);
        assert.match(res.stdout, /--check 通过/);
        assert.doesNotMatch(res.stdout, /cargo build/);
    } finally {
        fx.cleanup();
    }
});

test("相对路径按当前目录解析", () => {
    const fx = makeValidInstall("relative");
    try {
        const parent = path.dirname(fx.root);
        const rel = path.basename(fx.root);
        const res = runLaunch(["--check", `--path=${rel}`], { cwd: parent });
        assert.equal(res.status, 0, res.stderr);
    } finally {
        fx.cleanup();
    }
});