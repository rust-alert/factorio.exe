/**
 * 安装根判定（与 Rust `fa_game::install` 同一套规则与错误码）。
 *
 * 判定顺序：
 *   1. 路径非空 → `INSTALL_PATH_EMPTY`
 *   2. 存在且为目录 → `INSTALL_NOT_FOUND` / `INSTALL_NOT_DIRECTORY`
 *   3. data/、data/core、data/base 目录 → `INSTALL_DATA_MISSING`
 *   4. data/{core,base} 下的 data.lua 与 info.json → `INSTALL_FILE_MISSING`
 *   5. data/base/info.json 可解析且 version 为字符串 → `INSTALL_INFO_INVALID`
 *   6. 主版本为 2 → `INSTALL_VERSION_UNSUPPORTED`
 *   7. Windows 上存在 bin/x64/factorio.exe → `INSTALL_PLATFORM_BINARY_MISSING`
 *
 * `scripts/install-check.mjs` 是启动器在编译前使用的镜像实现，两端测试用同一组夹具。
 */

import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";

export type InstallErrorCode =
    | "INSTALL_PATH_EMPTY"
    | "INSTALL_NOT_FOUND"
    | "INSTALL_NOT_DIRECTORY"
    | "INSTALL_DATA_MISSING"
    | "INSTALL_FILE_MISSING"
    | "INSTALL_INFO_INVALID"
    | "INSTALL_VERSION_UNSUPPORTED"
    | "INSTALL_PLATFORM_BINARY_MISSING";

export const SUPPORTED_MAJOR_VERSION = 2;

export interface InstallInfo {
    /** 规范化后的安装根绝对路径。 */
    root: string;
    /** `data/base/info.json` 的版本，例如 `2.1.28`。 */
    version: string;
}

export interface InstallFailure {
    code: InstallErrorCode;
    path: string;
    detail: string;
}

export type InstallInspection =
    | { ok: true; info: InstallInfo }
    | { ok: false; error: InstallFailure };

/** 安装校验失败；`message` 以稳定错误码开头。 */
export class FactorioInstallError extends Error {
    readonly code: InstallErrorCode;
    readonly path: string;
    readonly detail: string;

    constructor(failure: InstallFailure) {
        super(`${failure.code}：${failure.detail}（${failure.path}）`);
        this.name = "FactorioInstallError";
        this.code = failure.code;
        this.path = failure.path;
        this.detail = failure.detail;
    }
}

function fail(
    code: InstallErrorCode,
    shownPath: string,
    detail: string,
): InstallInspection {
    return { ok: false, error: { code, path: shownPath, detail } };
}

function isDirectory(p: string): boolean {
    try {
        return statSync(p).isDirectory();
    } catch {
        return false;
    }
}

function isFile(p: string): boolean {
    try {
        return statSync(p).isFile();
    } catch {
        return false;
    }
}

/** 检查安装根，不抛异常。 */
export function inspectInstall(
    inputPath: string,
    platform: NodeJS.Platform = process.platform,
): InstallInspection {
    if (typeof inputPath !== "string" || inputPath.trim() === "") {
        return fail("INSTALL_PATH_EMPTY", "", "安装路径为空");
    }
    const resolved = path.resolve(inputPath.trim());
    if (!existsSync(resolved)) {
        return fail("INSTALL_NOT_FOUND", resolved, "路径不存在");
    }
    if (!isDirectory(resolved)) {
        return fail(
            "INSTALL_NOT_DIRECTORY",
            resolved,
            "路径不是目录，须指向 Factorio 安装根",
        );
    }
    const data = path.join(resolved, "data");
    if (!isDirectory(data)) {
        return fail(
            "INSTALL_DATA_MISSING",
            resolved,
            "未找到 data/，须指向含 data/base 与 data/core 的安装根",
        );
    }
    for (const modName of ["core", "base"]) {
        const modRoot = path.join(data, modName);
        if (!isDirectory(modRoot)) {
            return fail(
                "INSTALL_DATA_MISSING",
                resolved,
                `未找到 data/${modName}/，安装不完整`,
            );
        }
        for (const file of ["data.lua", "info.json"]) {
            if (!isFile(path.join(modRoot, file))) {
                return fail(
                    "INSTALL_FILE_MISSING",
                    resolved,
                    `未找到 data/${modName}/${file}`,
                );
            }
        }
    }

    let version: unknown;
    try {
        const text = readFileSync(path.join(data, "base", "info.json"), "utf8");
        const parsed = JSON.parse(text) as { version?: unknown };
        version = parsed.version;
    } catch (error) {
        return fail(
            "INSTALL_INFO_INVALID",
            resolved,
            `解析 data/base/info.json 失败：${error instanceof Error ? error.message : String(error)}`,
        );
    }
    if (typeof version !== "string" || version.trim() === "") {
        return fail(
            "INSTALL_INFO_INVALID",
            resolved,
            "data/base/info.json 缺少字符串字段 version",
        );
    }
    const major = Number.parseInt(version.split(".")[0] ?? "", 10);
    if (major !== SUPPORTED_MAJOR_VERSION) {
        return fail(
            "INSTALL_VERSION_UNSUPPORTED",
            resolved,
            `不支持的 Factorio 版本 ${version}（仅支持 ${SUPPORTED_MAJOR_VERSION}.x）`,
        );
    }
    if (platform === "win32") {
        const exe = path.join(resolved, "bin", "x64", "factorio.exe");
        if (!isFile(exe)) {
            return fail(
                "INSTALL_PLATFORM_BINARY_MISSING",
                resolved,
                "未找到 bin/x64/factorio.exe",
            );
        }
    }

    let root = resolved;
    try {
        root = realpathSync.native(resolved);
    } catch {
        /* 保留 resolve 结果 */
    }
    return { ok: true, info: { root, version } };
}

/** 校验安装根；失败抛出带稳定错误码的 {@link FactorioInstallError}。 */
export function validateInstall(
    inputPath: string,
    platform: NodeJS.Platform = process.platform,
): InstallInfo {
    const result = inspectInstall(inputPath, platform);
    if (!result.ok) {
        throw new FactorioInstallError(result.error);
    }
    return result.info;
}