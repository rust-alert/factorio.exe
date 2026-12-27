/**
 * 安装根判定的 JS 镜像实现（启动器在编译前使用）。
 *
 * 规则与错误码必须与 Rust `fa_game::install`、TS `projects/hosts/factorio/src/install.ts`
 * 一致；三端测试使用同一组夹具场景。
 *
 * 发现（discover）只负责列出 Steam 库里的候选目录，不判断是否受支持；
 * 确认（inspectInstall）才给出 `ok` 或带错误码的失败。
 */

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";

export const SUPPORTED_MAJOR_VERSION = 2;

export const INSTALL_CODES = Object.freeze([
    "INSTALL_PATH_EMPTY",
    "INSTALL_NOT_FOUND",
    "INSTALL_NOT_DIRECTORY",
    "INSTALL_DATA_MISSING",
    "INSTALL_FILE_MISSING",
    "INSTALL_INFO_INVALID",
    "INSTALL_VERSION_UNSUPPORTED",
    "INSTALL_PLATFORM_BINARY_MISSING",
]);

export class InstallCheckError extends Error {
    constructor(code, targetPath, detail) {
        super(`${code}：${detail}（${targetPath}）`);
        this.name = "InstallCheckError";
        this.code = code;
        this.path = targetPath;
        this.detail = detail;
    }
}

function fail(code, shownPath, detail) {
    return { ok: false, error: { code, path: shownPath, detail } };
}

function isDirectory(p) {
    try {
        return statSync(p).isDirectory();
    } catch {
        return false;
    }
}

function isFile(p) {
    try {
        return statSync(p).isFile();
    } catch {
        return false;
    }
}

/** 检查安装根，不抛异常。 */
export function inspectInstall(inputPath, platform = process.platform) {
    if (typeof inputPath !== "string" || inputPath.trim() === "") {
        return fail("INSTALL_PATH_EMPTY", "", "安装路径为空");
    }
    const resolved = path.resolve(inputPath.trim());
    if (!existsSync(resolved)) {
        return fail("INSTALL_NOT_FOUND", resolved, "路径不存在");
    }
    if (!isDirectory(resolved)) {
        return fail("INSTALL_NOT_DIRECTORY", resolved, "路径不是目录，须指向 Factorio 安装根");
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
            return fail("INSTALL_DATA_MISSING", resolved, `未找到 data/${modName}/，安装不完整`);
        }
        for (const file of ["data.lua", "info.json"]) {
            if (!isFile(path.join(modRoot, file))) {
                return fail("INSTALL_FILE_MISSING", resolved, `未找到 data/${modName}/${file}`);
            }
        }
    }

    let version;
    try {
        const text = readFileSync(path.join(data, "base", "info.json"), "utf8");
        version = JSON.parse(text).version;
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
            return fail("INSTALL_PLATFORM_BINARY_MISSING", resolved, "未找到 bin/x64/factorio.exe");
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

/** 检查安装根；失败抛出带稳定错误码的 {@link InstallCheckError}。 */
export function validateInstall(inputPath, platform = process.platform) {
    const result = inspectInstall(inputPath, platform);
    if (!result.ok) {
        throw new InstallCheckError(result.error.code, result.error.path, result.error.detail);
    }
    return result.info;
}

function decodeReg(buffer) {
    const utf16 = buffer.toString("utf16le");
    if (utf16.includes("SteamPath")) {
        return utf16;
    }
    return buffer.toString("utf8");
}

/** Steam 根目录（只列已知位置，不验证 Factorio）。 */
export function steamRoots() {
    const roots = [];
    if (process.platform === "win32") {
        try {
            const out = execFileSync("reg", ["query", "HKCU\\Software\\Valve\\Steam", "/v", "SteamPath"], {
                windowsHide: true,
            });
            const text = decodeReg(out);
            const match = text.match(/SteamPath\s+REG_\w+\s+(\S.*)/);
            if (match) {
                roots.push(match[1].trim());
            }
        } catch {
            /* 未装 Steam 或没有注册表项 */
        }
        for (const key of ["ProgramFiles(x86)", "ProgramFiles"]) {
            const base = process.env[key];
            if (base) {
                roots.push(path.join(base, "Steam"));
            }
        }
    } else if (process.platform === "darwin") {
        const home = process.env.HOME;
        if (home) {
            roots.push(path.join(home, "Library", "Application Support", "Steam"));
        }
    } else if (process.env.HOME) {
        roots.push(path.join(process.env.HOME, ".steam", "steam"));
        roots.push(path.join(process.env.HOME, ".local", "share", "Steam"));
    }
    return roots;
}

/** 某个 Steam 根下的全部库目录。 */
export function libraryRoots(steamRoot) {
    const libs = [steamRoot];
    const vdbs = [
        path.join(steamRoot, "steamapps", "libraryfolders.vdf"),
        path.join(steamRoot, "config", "libraryfolders.vdf"),
    ];
    for (const vdf of vdbs) {
        if (!existsSync(vdf)) {
            continue;
        }
        const text = readFileSync(vdf, "utf8");
        for (const match of text.matchAll(/"path"\s+"([^"]+)"/g)) {
            libs.push(match[1].replace(/\\\\/g, "\\"));
        }
    }
    return libs;
}

/**
 * 列出存在的 Factorio 安装候选目录（不判断是否受支持）。
 * 返回绝对路径数组，已去重并保持发现顺序。
 */
export function discoverCandidates() {
    const seen = new Set();
    const out = [];
    for (const steam of steamRoots()) {
        for (const lib of libraryRoots(steam)) {
            const candidate = path.resolve(lib, "steamapps", "common", "Factorio");
            const key = candidate.toLowerCase();
            if (seen.has(key)) {
                continue;
            }
            seen.add(key);
            if (isDirectory(candidate)) {
                out.push(candidate);
            }
        }
    }
    return out;
}

/**
 * 在候选目录中找第一个通过校验的安装。
 * @returns {{ info: { root: string, version: string }, checked: Array<{ path: string, code?: string }> } | null}
 */
export function discoverInstall() {
    const candidates = discoverCandidates();
    if (candidates.length === 0) {
        return null;
    }
    const checked = [];
    for (const candidate of candidates) {
        const result = inspectInstall(candidate);
        if (result.ok) {
            checked.push({ path: candidate });
            return { info: result.info, checked };
        }
        checked.push({ path: candidate, code: result.error.code });
    }
    return { info: null, checked };
}