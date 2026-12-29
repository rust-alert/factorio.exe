#!/usr/bin/env node
/**
 * 产品入口：
 *
 *   factorio validate --path <Factorio 安装根>
 *   factorio info [--json]
 *   factorio emulate  --path <Factorio 安装根> [--report <文件>]
 *   factorio unpack   --path <安装根> --out <目录> [--only <子串>]
 *   factorio render   --case <FA-R01..FA-R11> --out <目录> [--path <安装根>]
 *   factorio extract  --path <安装根> --out <目录> [--only <子串>]
 *
 * 窗口只由 emulate 打开。unpack / extract 不把文件写进本仓库。
 */

import { writeFileSync } from "node:fs";
import { FactorioInstallError, loadFactorio, nativeIdentity, validateInstall } from "./index";

function usage(): never {
    console.error(`用法：
  factorio validate --path <Factorio 安装根>
  factorio info [--json]
  factorio headless --case <FA-H01..FA-H12> [--seed N] [--path <安装根>] [--report <文件>]
  factorio render   --case <FA-R01..FA-R11> --out <目录> [--path <安装根>]
  factorio emulate  --path <Factorio 安装根> [--report <桌面会话报告>]
  factorio unpack   --path <安装根> --out <目录> [--only <子串>]
  factorio extract  --path <安装根> --out <目录> [--only <子串>]

须传入已安装且受支持的 Factorio 根目录（含 data/base、data/core，Windows 还需 bin/x64/factorio.exe）。
本仓库不附带商业素材。unpack / extract 的 --out 必须在仓库和安装目录之外。
不能用 cargo run 启动游戏。`);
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

function parsePath(argv: string[]): {
    path: string;
    out?: string;
    only: string[];
    report?: string;
} {
    let original: string | undefined;
    let out: string | undefined;
    let report: string | undefined;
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
        if (a === "--report") {
            if (report !== undefined) {
                console.error("重复指定 --report。");
                usage();
            }
            report = takeValue(argv, ++i, a);
            continue;
        }
        if (a.startsWith("--report=")) {
            if (report !== undefined) {
                console.error("重复指定 --report。");
                usage();
            }
            report = a.slice("--report=".length);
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
    return { path: original.trim(), out: out?.trim(), only, report: report?.trim() };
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

function runInfo(argv: string[]) {
    let json = false;
    for (const a of argv) {
        if (a === "--json") {
            json = true;
        } else {
            console.error(`未知参数：${a}`);
            usage();
        }
    }
    const identity = nativeIdentity();
    if (!identity.loaded) {
        throw new Error(`原生插件未被 Node 模块缓存实际加载：${identity.path}`);
    }
    if (json) {
        console.log(JSON.stringify(identity, null, 2));
        return;
    }
    console.log(`宿主：@game-gpt/factorio ${identity.hostVersion}`);
    console.log(`平台包：${identity.packageName}（${identity.triple}）`);
    console.log(`实际加载：${identity.realPath}`);
    console.log(`摘要：sha256:${identity.sha256}（${identity.bytes} 字节）`);
    console.log(`运行时：Node ${identity.nodeVersion} / N-API ${identity.napiVersion} / ${identity.platform}-${identity.arch}`);
    if (identity.buildInfo) {
        console.log(`构建：${JSON.stringify(identity.buildInfo)}`);
    }
}

function main() {
    const [command, ...rest] = process.argv.slice(2);
    if (command === "info") {
        runInfo(rest);
        return;
    }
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
    const parsed = parsePath(rest);
    const { path, out, only, report } = parsed;
    if (command !== "emulate" && report !== undefined) {
        console.error(`${command} 不接受 --report。`);
        usage();
    }
    if (report !== undefined && report === "") {
        console.error("--report 不能为空。");
        usage();
    }

    // emulate 由宿主统一完成安装校验/数据阶段/桌面启动，错误阶段同时写入报告。
    if (command === "emulate") {
        if (out || only.length > 0) {
            console.error("emulate 不接受 --out / --only。");
            usage();
        }
        const host = loadFactorio();
        console.log(`factorio emulate：安装根 ${path}`);
        try {
            if (report !== undefined) {
                host.emulateWithReport(path, report);
            } else {
                host.emulate(path);
            }
        } catch (error) {
            console.error(
                `emulate 失败（数据阶段/桌面）：${error instanceof Error ? error.message : String(error)}`,
            );
            process.exitCode = 1;
        }
        return;
    }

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
    if (error instanceof Error && error.message === "usage") {
        process.exitCode = 2;
    } else {
        console.error(error instanceof Error ? error.message : String(error));
        process.exitCode = 1;
    }
}