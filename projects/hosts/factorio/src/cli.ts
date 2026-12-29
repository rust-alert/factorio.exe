#!/usr/bin/env node
/**
 * 产品入口：
 *
 *   factorio validate --path <Factorio 安装根>
 *   factorio emulate  --path <Factorio 安装根>
 *   factorio unpack   --path <安装根> --out <目录> [--only <子串>]
 *   factorio render   --case <FA-R01..FA-R11> --out <目录> [--path <安装根>]
 *   factorio extract  --path <安装根> --out <目录> [--only <子串>]
 *
 * 窗口只由 emulate 打开。unpack / extract 不把文件写进本仓库。
 */

import { writeFileSync } from "node:fs";
import { FactorioInstallError, loadFactorio, validateInstall } from "./index";

function usage(): never {
    console.error(`用法：
  factorio validate --path <Factorio 安装根>
  factorio headless --case <FA-H01..FA-H12> [--seed N] [--path <安装根>] [--report <文件>]
  factorio render   --case <FA-R01..FA-R11> --out <目录> [--path <安装根>]
  factorio emulate  --path <Factorio 安装根>
  factorio unpack   --path <安装根> --out <目录> [--only <子串>]
  factorio extract  --path <安装根> --out <目录> [--only <子串>]

须传入已安装且受支持的 Factorio 根目录（含 data/base、data/core，Windows 还需 bin/x64/factorio.exe）。
本仓库不附带商业素材。unpack / extract 的 --out 必须在仓库和安装目录之外。
不能用 cargo run 启动游戏。`);
    process.exitCode = 2;
    throw new Error("usage");
}

function takeValue(argv: string[], i: number, flag: string): string {
    const value = argv[i];
    if (value === undefined || value.startsWith("--")) {
        console.error(`${flag} 缺少值。`);
        usage();
    }
    return value;
}

function parsePath(argv: string[]): { path: string; out?: string; only: string[] } {
    let original: string | undefined;
    let out: string | undefined;
    const only: string[] = [];
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--path" || a === "-p") {
            if (original !== undefined) {
                console.error("重复指定 --path。");
                usage();
            }
            original = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--path=")) {
            if (original !== undefined) {
                console.error("重复指定 --path。");
                usage();
            }
            original = a.slice("--path=".length);
            continue;
        }
        if (a === "--out" || a === "-o") {
            out = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--out=")) {
            out = a.slice("--out=".length);
            continue;
        }
        if (a === "--only") {
            only.push(takeValue(argv, ++i, a));
            continue;
        }
        if (a.startsWith("--only=")) {
            only.push(a.slice("--only=".length));
            continue;
        }
        console.error(`未知参数：${a}`);
        usage();
    }
    if (original === undefined || !original.trim()) {
        console.error(`${original === undefined ? "缺少" : "空值"} --path（INSTALL_PATH_EMPTY）。`);
        usage();
    }
    return { path: original.trim(), out: out?.trim(), only };
}

function reportInstallError(error: unknown): never {
    if (error instanceof FactorioInstallError) {
        console.error(`安装校验失败：${error.message}`);
        process.exit(1);
    }
    throw error;
}

function runHeadless(argv: string[]) {
    let caseId: string | undefined;
    let seed = 1;
    let installRoot: string | undefined;
    let reportPath: string | undefined;
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--case") {
            caseId = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--case=")) {
            caseId = a.slice("--case=".length);
            continue;
        }
        if (a === "--seed") {
            seed = Number(takeValue(argv, ++i, a));
            continue;
        }
        if (a.startsWith("--seed=")) {
            seed = Number(a.slice("--seed=".length));
            continue;
        }
        if (a === "--path" || a === "-p") {
            installRoot = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--path=")) {
            installRoot = a.slice("--path=".length);
            continue;
        }
        if (a === "--report") {
            reportPath = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--report=")) {
            reportPath = a.slice("--report=".length);
            continue;
        }
        console.error(`未知参数：${a}`);
        usage();
    }
    if (!caseId || !caseId.trim()) {
        console.error("缺少 --case（如 FA-H05）。");
        usage();
    }
    if (!Number.isFinite(seed) || seed < 0 || !Number.isInteger(seed)) {
        console.error("--seed 必须是非负整数。");
        usage();
    }
    const host = loadFactorio();
    const json = host.headless(caseId.trim(), seed, installRoot?.trim());
    if (reportPath) {
        writeFileSync(reportPath.trim(), `${json}\n`, "utf8");
    }
    console.log(json);
    const report = JSON.parse(json) as { status?: string };
    if (report.status !== "passed" && report.status !== "cancelled") {
        process.exitCode = 1;
    }
}

function runRender(argv: string[]) {
    let caseId: string | undefined;
    let installRoot: string | undefined;
    let outDir: string | undefined;
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--case") {
            caseId = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--case=")) {
            caseId = a.slice("--case=".length);
            continue;
        }
        if (a === "--path" || a === "-p") {
            installRoot = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--path=")) {
            installRoot = a.slice("--path=".length);
            continue;
        }
        if (a === "--out" || a === "-o") {
            outDir = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--out=")) {
            outDir = a.slice("--out=".length);
            continue;
        }
        console.error(`未知参数：${a}`);
        usage();
    }
    if (!caseId || !caseId.trim()) {
        console.error("缺少 --case（如 FA-R01）。");
        usage();
    }
    if (!outDir || !outDir.trim()) {
        console.error("缺少 --out（渲染验收产物目录）。");
        usage();
    }
    const host = loadFactorio();
    const json = host.render(caseId.trim(), installRoot?.trim(), outDir.trim());
    console.log(json);
    const report = JSON.parse(json) as { status?: string };
    if (report.status !== "passed") {
        process.exitCode = 1;
    }
}

function main() {
    const [command, ...rest] = process.argv.slice(2);
    if (command === "headless") {
        runHeadless(rest);
        return;
    }
    if (command === "render") {
        runRender(rest);
        return;
    }
    if (
        command !== "validate" &&
        command !== "emulate" &&
        command !== "unpack" &&
        command !== "extract"
    ) {
        usage();
    }
    let parsed: ReturnType<typeof parsePath>;
    try {
        parsed = parsePath(rest);
    } catch (error) {
        if (error instanceof Error && error.message === "usage") {
            return;
        }
        throw error;
    }
    const { path, out, only } = parsed;

    let info: { root: string; version: string };
    try {
        info = validateInstall(path);
    } catch (error) {
        reportInstallError(error);
    }

    if (command === "validate") {
        if (out || only.length > 0) {
            console.error("validate 不接受 --out / --only。");
            usage();
        }
        console.log(`ok：Factorio ${info.version} → ${info.root}`);
        return;
    }

    const host = loadFactorio();
    if (command === "emulate") {
        if (out || only.length > 0) {
            console.error("emulate 不接受 --out / --only。");
            usage();
        }
        console.log(`factorio emulate：安装根 ${info.root}`);
        host.emulate(info.root);
        return;
    }
    if (!out) {
        console.error("缺少 --out。解出的文件不能写进仓库。");
        usage();
    }
    const line =
        command === "unpack"
            ? host.unpack(info.root, out, only)
            : host.extract(info.root, out, only);
    console.log(line);
}

try {
    main();
} catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
}