/**
 * `pnpm launch`：先确认安装根，再编译当前 Rust 与 TypeScript，最后启动 Factorio。
 *
 *   pnpm launch                        自动发现本机 Steam 版安装
 *   pnpm launch -- --path <安装根>     显式路径优先（支持含空格/中文的相对路径）
 *   pnpm launch -- --discover          强制自动发现（与 --path 冲突）
 *   pnpm launch -- --release           发布构建
 *   pnpm launch -- --check             只校验参数与安装，不构建、不开窗
 *
 * 安装判定与错误码来自 `scripts/install-check.mjs`（与 Rust / TS 同一套规则）。
 * 错误输入一律在编译与开窗之前失败。
 */

import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { InstallCheckError, discoverInstall, inspectInstall, validateInstall } from "./install-check.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(path.join(root, "package.json"));

class LaunchError extends Error {
    constructor(code, message) {
        super(`${code}：${message}`);
        this.name = "LaunchError";
        this.code = code;
    }
}

function fail(error) {
    if (error instanceof LaunchError || error instanceof InstallCheckError) {
        console.error(error.message);
    } else {
        console.error(error instanceof Error ? error.message : String(error));
    }
    process.exit(1);
}

function run(command, args) {
    const result = spawnSync(command, args, {
        cwd: root,
        stdio: "inherit",
        windowsHide: false,
    });
    if (result.error) {
        fail(new LaunchError("LAUNCH_SPAWN_FAILED", result.error.message));
    }
    if ((result.status ?? 1) !== 0) {
        process.exit(result.status ?? 1);
    }
}

/** 解析 `pnpm launch` 参数；非法输入抛 {@link LaunchError}。 */
export function parseArgs(argv) {
    let install;
    let release = false;
    let discover = false;
    let check = false;
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (arg === "--") {
            continue;
        }
        if (arg === "--release") {
            release = true;
            continue;
        }
        if (arg === "--discover") {
            discover = true;
            continue;
        }
        if (arg === "--check") {
            check = true;
            continue;
        }
        if (arg === "--path" || arg === "-p") {
            const value = argv[++i];
            if (value === undefined || value.startsWith("--")) {
                throw new LaunchError("LAUNCH_PATH_MISSING_VALUE", `${arg} 缺少安装路径`);
            }
            if (install !== undefined) {
                throw new LaunchError("LAUNCH_PATH_CONFLICT", "重复指定 --path");
            }
            install = value;
            continue;
        }
        if (arg.startsWith("--path=")) {
            if (install !== undefined) {
                throw new LaunchError("LAUNCH_PATH_CONFLICT", "重复指定 --path");
            }
            install = arg.slice("--path=".length);
            continue;
        }
        throw new LaunchError("LAUNCH_UNKNOWN_ARG", `未知参数：${arg}`);
    }
    if (install !== undefined && install.trim() === "") {
        throw new InstallCheckError("INSTALL_PATH_EMPTY", "", "安装路径为空");
    }
    if (install !== undefined && discover) {
        throw new LaunchError("LAUNCH_OPTION_CONFLICT", "--path 与 --discover 不能同时使用");
    }
    return { install: install?.trim(), release, discover, check };
}

/**
 * 选择并确认安装根：
 * - 显式 `--path` 只校验该路径，绝不回退到自动发现；
 * - 没有给路径（或 `--discover`）才自动发现，候选先列出再逐个确认。
 */
export function resolveInstall(options) {
    if (options.install !== undefined) {
        return validateInstall(options.install);
    }
    const found = discoverInstall();
    if (!found) {
        throw new LaunchError(
            "LAUNCH_INSTALL_NOT_DISCOVERED",
            "没有发现本机 Factorio。请安装 Steam 版，或执行：pnpm launch -- --path <安装根>",
        );
    }
    if (!found.info) {
        const detail = found.checked
            .map((c) => `  - ${c.path}：${c.code}`)
            .join("\n");
        throw new LaunchError(
            "LAUNCH_INSTALL_NOT_SUPPORTED",
            `发现候选但都不受支持：\n${detail}`,
        );
    }
    return found.info;
}

function resolveTypescript() {
    let pkgJson;
    try {
        pkgJson = require.resolve("typescript/package.json");
    } catch {
        fail(new LaunchError("LAUNCH_TYPESCRIPT_MISSING", "未安装 typescript。请在仓库根执行 pnpm install。"));
    }
    const pkg = JSON.parse(readFileSync(pkgJson, "utf8"));
    const bin = typeof pkg.bin === "string" ? pkg.bin : pkg.bin?.tsc;
    if (!bin) {
        fail(new LaunchError("LAUNCH_TYPESCRIPT_MISSING", "typescript 包没有 tsc 可执行文件。"));
    }
    return path.join(path.dirname(pkgJson), bin);
}

function main() {
    let options;
    let info;
    try {
        options = parseArgs(process.argv.slice(2));
        info = resolveInstall(options);
    } catch (error) {
        fail(error);
    }

    console.log(`pnpm launch：Factorio ${info.version} → ${info.root}`);
    if (options.check) {
        console.log("pnpm launch：--check 通过（未构建、未开窗）");
        return;
    }

    const napiArgs = [path.join(root, "scripts", "build", "napi.mjs")];
    if (options.release) {
        napiArgs.push("--release");
    }
    run(process.execPath, napiArgs);
    run(process.execPath, [
        resolveTypescript(),
        "-p",
        path.join(root, "projects", "hosts", "factorio", "tsconfig.json"),
    ]);
    run(process.execPath, [
        path.join(root, "projects", "hosts", "factorio", "dist", "cli.js"),
        "emulate",
        "--path",
        info.root,
    ]);
}

const invokedDirectly = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (invokedDirectly) {
    main();
}