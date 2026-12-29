import { createRequire } from "node:module";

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