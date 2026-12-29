import { createHash } from "node:crypto";
import { readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";

import {
    detectNativePlatformPackage,
    listPlatformPackages,
    resolveNative,
    resolveNativePath,
    WASM_PLATFORM_PACKAGE,
    type FactorioPlatformPackage,
    type NativeLoadOptions,
    type ResolvedNative,
} from "./platform";

export {
    detectNativePlatformPackage,
    listPlatformPackages,
    nativePackageName,
    platformShort,
    platformTriple,
    resolveNative,
    resolveNativePath,
    WASM_PLATFORM_PACKAGE,
    type PlatformInfo,
    type FactorioNativeShort,
    type FactorioPlatformPackage,
    type NativeLoadOptions,
    type ResolvedNative,
} from "./platform";

export {
    FactorioInstallError,
    SUPPORTED_MAJOR_VERSION,
    inspectInstall,
    validateInstall,
    type InstallErrorCode,
    type InstallFailure,
    type InstallInfo,
    type InstallInspection,
} from "./install";

const nodeRequire = createRequire(__filename);

/** 宿主会话状态（Rust `SessionView` / WAE `JsSessionState` 的 TS 视图）。 */
export interface SessionState {
    /** `idle` / `running` / `completed` / `failed`。 */
    status: "idle" | "running" | "completed" | "failed";
    /** 本次或最近一次运行的安装根；未运行时不出现。 */
    installRoot?: string;
    /** 最近一次成功数据阶段的原型总数；未运行或失败时不出现。 */
    prototypes?: number;
    /** `item` 原型数。 */
    items?: number;
    /** `recipe` 原型数。 */
    recipes?: number;
    /** `tile` 原型数。 */
    tiles?: number;
    /** 最近一次失败的错误文本。 */
    error?: string;
}

/** 与 `fa-napi`（`JsFactorioHost`）对齐。 */
export interface FactorioHostBindings {
    info(): { name: string; version: string; npmPackage: string };
    vec2Length(x: number, y: number): number;
    /** 最近一次成功会话的原型总数；未运行或最近一次失败时为 `undefined`。 */
    prototypeCount(): number | undefined;
    /** 当前会话状态（与 Rust / WAE 读同一份数据）。 */
    sessionState(): SessionState;
    validatePath(path: string): void;
    /** 阻塞至窗口关闭。`path` 必须是 Factorio 安装根。 */
    emulate(path: string): void;
    /** 阻塞至窗口关闭，并写出可选桌面会话报告（`factorio.desktop.report/v1`）。 */
    emulateWithReport(path: string, reportPath?: string): void;
    /** 复制 PNG。`out` 必须在仓库和安装目录之外。 */
    unpack(path: string, out: string, only: string[]): string;
    /** 校验并写出 PNG。 */
    extract(path: string, out: string, only: string[]): string;
    /** 产品级 Headless 用例（FA-H01–FA-H12）：返回 `factorio.headless.report/v1` JSON。 */
    headless(caseId: string, seed: number, installRoot?: string): string;
    /** 渲染验收用例（FA-R01–FA-R11）：写出 PNG/报告并返回 `factorio.render.report/v1` JSON。 */
    render(caseId: string, installRoot: string | undefined, outDir: string): string;
}

interface RawAddonHost {
    info(): { name: string; version: string; npmPackage: string };
    vec2Length(x: number, y: number): number;
    prototypeCount(): number | undefined;
    sessionState(): SessionState;
    validatePath(path: string): void;
    emulate(path: string): void;
    emulateWithReport(path: string, reportPath?: string): void;
    unpack(path: string, out: string, only: string[]): string;
    extract(path: string, out: string, only: string[]): string;
    headless(caseId: string, seed: number, installRoot?: string): string;
    render(caseId: string, installRoot: string | undefined, outDir: string): string;
}

interface FactorioAddon {
    JsFactorioHost: new () => RawAddonHost;
}

export interface LoadOptions extends NativeLoadOptions {}

interface CacheEntry {
    path: string;
    bindings: FactorioHostBindings;
}

let _cached: CacheEntry | undefined;

function bindHost(host: RawAddonHost): FactorioHostBindings {
    return {
        info: () => {
            const i = host.info();
            return {
                name: i.name,
                version: i.version,
                npmPackage: i.npmPackage,
            };
        },
        vec2Length: (x, y) => host.vec2Length(x, y),
        prototypeCount: () => host.prototypeCount(),
        sessionState: () => {
            const s = host.sessionState();
            const out: SessionState = {
                status: s.status,
            };
            if (s.installRoot !== undefined) out.installRoot = s.installRoot;
            if (s.prototypes !== undefined) out.prototypes = s.prototypes;
            if (s.items !== undefined) out.items = s.items;
            if (s.recipes !== undefined) out.recipes = s.recipes;
            if (s.tiles !== undefined) out.tiles = s.tiles;
            if (s.error !== undefined) out.error = s.error;
            return out;
        },
        validatePath: (path) => host.validatePath(path),
        emulate: (path) => host.emulate(path),
        emulateWithReport: (path, reportPath) =>
            host.emulateWithReport(path, reportPath),
        unpack: (path, out, only) => host.unpack(path, out, only),
        extract: (path, out, only) => host.extract(path, out, only),
        headless: (caseId, seed, installRoot) =>
            host.headless(caseId, seed, installRoot),
        render: (caseId, installRoot, outDir) =>
            host.render(caseId, installRoot, outDir),
    };
}

/**
 * 加载当前平台原生绑定。
 *
 * 选项校验先于缓存：显式 `platformPackage` 必须与当前宿主平台一致，未知平台包、
 * WASM 平台包或无权限/缺文件都会直接抛错，不会命中旧缓存。
 */
export function loadFactorio(options: LoadOptions = {}): FactorioHostBindings {
    const resolved: ResolvedNative = resolveNative(options);
    if (_cached && _cached.path === resolved.path) {
        return _cached.bindings;
    }
    const addon = nodeRequire(resolved.path) as FactorioAddon;
    if (typeof addon.JsFactorioHost !== "function") {
        throw new Error(
            `原生插件缺少 JsFactorioHost：${resolved.path}。请运行 node scripts/build/napi.mjs`,
        );
    }
    const host = new addon.JsFactorioHost();
    const bindings = bindHost(host);
    _cached = { path: resolved.path, bindings };
    return bindings;
}

export function currentNativePackage() {
    return detectNativePlatformPackage();
}

/** 平台包构建时写入的身份信息（可选；旧制品可能没有）。 */
export interface NativeBuildInfo {
    package?: string;
    triple?: string;
    rustHost?: string;
    profile?: string;
    binary?: string;
    bytes?: number;
    sha256?: string;
}

/** 实际加载的原生制品身份。 */
export interface NativeIdentity {
    packageName: string;
    triple: string;
    binary: string;
    /** 解析并加载的绝对路径。 */
    path: string;
    realPath: string;
    loaded: boolean;
    bytes: number;
    sha256: string;
    packageVersion: string;
    hostVersion: string;
    nodeVersion: string;
    napiVersion: string;
    platform: string;
    arch: string;
    buildInfo?: NativeBuildInfo;
}

function readJsonFile<T>(file: string): T | undefined {
    try {
        return JSON.parse(readFileSync(file, "utf8")) as T;
    } catch {
        return undefined;
    }
}

/**
 * 加载当前平台原生绑定并返回实际加载路径、摘要、版本与 ABI 身份。
 * 先调用 `loadFactorio`，并以 Node 模块缓存确认该路径已被真正加载。
 */
export function nativeIdentity(options: LoadOptions = {}): NativeIdentity {
    const host = loadFactorio(options);
    const resolved = resolveNative(options);
    const absolute = path.resolve(resolved.path);
    let realPath = absolute;
    try {
        realPath = realpathSync.native(absolute);
    } catch {
        /* 保留解析路径 */
    }
    const normalized = (p: string) => path.resolve(p).toLowerCase();
    const loaded = Object.keys(nodeRequire.cache).some(
        (key) => normalized(key) === normalized(absolute),
    );
    const bytes = readFileSync(absolute);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    const packageDir = path.dirname(absolute);
    const platformPkg = readJsonFile<{ version?: string }>(
        path.join(packageDir, "package.json"),
    );
    const buildInfo = readJsonFile<NativeBuildInfo>(
        path.join(packageDir, "build-info.json"),
    );
    return {
        packageName: resolved.packageName,
        triple: resolved.triple,
        binary: resolved.binary,
        path: absolute,
        realPath,
        loaded,
        bytes: bytes.byteLength,
        sha256,
        packageVersion: platformPkg?.version ?? "unknown",
        hostVersion: host.info().version,
        nodeVersion: process.version,
        napiVersion: process.versions.napi ?? "unknown",
        platform: process.platform,
        arch: process.arch,
        ...(buildInfo ? { buildInfo } : {}),
    };
}