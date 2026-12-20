/**
 * arrolio-ts — TypeScript runtime for the Arrolio paged-media engine.
 *
 * Wraps `@arrolio/wasm` with a checksum-verified wasm bootstrap and
 * camelCase helpers over the JSON-level engine surface. Call
 * {@link initArrolio} once with the wasm bytes (verifying their SHA-256
 * when supplied) before using any engine function.
 */
import * as wasm from "@arrolio/wasm";

/** Options accepted by the engine entry points (serialized to JSON). */
export interface ArrolioOptions {
  input_path?: string;
  extra_image_dirs?: string[];
  logo_path?: string;
  strict?: boolean;
  max_passes?: number;
  metadata?: Record<string, unknown>;
  conformance?: string;
  /** In-memory flavor configuration (required in WebAssembly: no filesystem). */
  flavor?: {
    name?: string;
    layout_spec: string;
    adapter_rules: string;
    flow_rules: string;
  };
}

/** Raised when the wasm bytes do not match the expected SHA-256 digest. */
export class ArrolioChecksumError extends Error {
  constructor(actual: string, expected: string) {
    super(
      `arrolio wasm checksum mismatch: expected ${expected}, got ${actual}`,
    );
    this.name = "ArrolioChecksumError";
  }
}

let initialized = false;

function ensureInitialized(): void {
  if (!initialized) {
    throw new Error(
      "arrolio-ts: call initArrolio(wasmBytes) before using the engine",
    );
  }
}

function optionsJson(
  options?: ArrolioOptions | string | null,
): string | null {
  if (options === undefined || options === null) {
    return null;
  }
  return typeof options === "string" ? options : JSON.stringify(options);
}

/** Lowercase hex SHA-256 digest of the given bytes (Web Crypto). */
export async function sha256Hex(bytes: BufferSource): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

/**
 * Initialises the wasm module from `wasmBytes`.
 *
 * When `expectedSha256` is given the bytes are checked first and an
 * {@link ArrolioChecksumError} is thrown on mismatch. Nothing is
 * initialised on mismatch.
 */
export async function initArrolio(
  wasmBytes: BufferSource,
  expectedSha256?: string,
): Promise<void> {
  if (expectedSha256 !== undefined) {
    const actual = await sha256Hex(wasmBytes);
    if (actual.toLowerCase() !== expectedSha256.toLowerCase()) {
      throw new ArrolioChecksumError(actual, expectedSha256);
    }
  }
  type InitInput = Parameters<typeof wasm.initSync>[0];
  wasm.initSync({ module: wasmBytes } as unknown as InitInput);
  initialized = true;
}

/** Engine crate version. */
export function version(): string {
  ensureInitialized();
  return wasm.version();
}

/** Canonical PSM `layout.json` artifact. */
export function layoutJson(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string {
  ensureInitialized();
  return wasm.layout_json(xml, flavorDir, optionsJson(options));
}

/** Canonical PPS artifact. */
export function ppsJson(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string {
  ensureInitialized();
  return wasm.pps_json(xml, flavorDir, optionsJson(options));
}

/** Canonical `diagnostics.json` artifact. */
export function diagnosticsJson(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string {
  ensureInitialized();
  return wasm.diagnostics_json(xml, flavorDir, optionsJson(options));
}

/** Canonical `content.json` artifact. */
export function contentJson(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string {
  ensureInitialized();
  return wasm.content_json(xml, flavorDir, optionsJson(options));
}

/** Multi-page PDF document bytes. */
export function renderPdf(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): Uint8Array {
  ensureInitialized();
  return wasm.render_pdf(xml, flavorDir, optionsJson(options));
}

/** SVG preview documents, one string per page. */
export function renderSvgPages(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string[] {
  ensureInitialized();
  return wasm.render_svg_pages(xml, flavorDir, optionsJson(options));
}

/** Fixed-layout HTML5 document. */
export function renderHtml(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): string {
  ensureInitialized();
  return wasm.render_html(xml, flavorDir, optionsJson(options));
}

/** Fixed-layout EPUB 3 bytes. */
export function renderEpub(
  xml: string,
  flavorDir = "",
  options?: ArrolioOptions | string | null,
): Uint8Array {
  ensureInitialized();
  return wasm.render_epub(xml, flavorDir, optionsJson(options));
}

/** Validates a JSON model document; returns `{schema, schema_version, kind}`. */
export function validateJson(text: string): string {
  ensureInitialized();
  return wasm.validate_json(text);
}

/** Returns the model-language dialect keyword (`psm`, `pps`, `layoutspec`). */
export function detectDialect(input: string): string {
  ensureInitialized();
  return wasm.detect_dialect(input);
}

/** Canonical projection of a model-language document. */
export function formatModelLanguage(input: string): string {
  ensureInitialized();
  return wasm.format_model_language(input);
}
