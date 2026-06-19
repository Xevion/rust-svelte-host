// Runtime bootstrap for the mounted deno_* extensions.
//
// deno_core registers each extension's ops + ESM modules, but those modules only *export* their
// classes (TextEncoder, URL, crypto, ...) - nothing installs them on globalThis. In a real Deno that
// is deno_runtime's bootstrap; here we are our own runtime, so this module (the extension's
// esm_entry_point) imports the public surface and defines it on the global object, the way the Web
// platform expects. Web globals are writable/configurable but non-enumerable, so we match that.
//
// ASCII only: deno_core embeds this via `ascii_str_include!`.

import { URL, URLSearchParams } from "ext:deno_url/00_url.js";
import { URLPattern } from "ext:deno_url/01_urlpattern.js";

import { TextDecoder, TextEncoder, TextDecoderStream, TextEncoderStream } from "ext:deno_web/08_text_encoding.js";
import { atob, btoa } from "ext:deno_web/05_base64.js";
import { DOMException } from "ext:deno_web/01_dom_exception.js";
import {
  CloseEvent, CustomEvent, ErrorEvent, Event, EventTarget,
  MessageEvent, ProgressEvent, PromiseRejectionEvent, reportError,
} from "ext:deno_web/02_event.js";
import { structuredClone } from "ext:deno_web/02_structured_clone.js";
import { clearInterval, clearTimeout, setInterval, setTimeout } from "ext:deno_web/02_timers.js";
import { AbortController, AbortSignal } from "ext:deno_web/03_abort_signal.js";
import { Blob, File } from "ext:deno_web/09_file.js";
import { FileReader } from "ext:deno_web/10_filereader.js";
import { MessageChannel, MessagePort } from "ext:deno_web/13_message_port.js";
import { CompressionStream, DecompressionStream } from "ext:deno_web/14_compression.js";
import { Performance, performance, PerformanceEntry, PerformanceMark, PerformanceMeasure } from "ext:deno_web/15_performance.js";
import {
  ByteLengthQueuingStrategy, CountQueuingStrategy,
  ReadableStream, TransformStream, WritableStream,
} from "ext:deno_web/06_streams.js";

import { ImageData } from "ext:deno_web/16_image_data.js";
// deno_core requires every module listed in an extension's `esm = [...]` to be evaluated; these
// leaf modules define global-scope interfaces the real runtime bootstrap imports. We evaluate them
// for that reason (and to expose ImageData) even though the SSR path never touches them.
import "ext:deno_web/04_global_interfaces.js";
import "ext:deno_web/12_location.js";

import { Crypto, crypto, CryptoKey, SubtleCrypto } from "ext:deno_crypto/00_crypto.js";

const g = globalThis;
function def(name, value) {
  Object.defineProperty(g, name, { value, writable: true, enumerable: false, configurable: true });
}

// deno_url
def("URL", URL);
def("URLSearchParams", URLSearchParams);
def("URLPattern", URLPattern);

// deno_web - encoding
def("TextEncoder", TextEncoder);
def("TextDecoder", TextDecoder);
def("TextEncoderStream", TextEncoderStream);
def("TextDecoderStream", TextDecoderStream);
def("atob", atob);
def("btoa", btoa);

// deno_web - errors / events
def("DOMException", DOMException);
def("Event", Event);
def("EventTarget", EventTarget);
def("CustomEvent", CustomEvent);
def("ErrorEvent", ErrorEvent);
def("MessageEvent", MessageEvent);
def("CloseEvent", CloseEvent);
def("ProgressEvent", ProgressEvent);
def("PromiseRejectionEvent", PromiseRejectionEvent);
def("reportError", reportError);

// deno_web - abort, timers, clone
def("AbortController", AbortController);
def("AbortSignal", AbortSignal);
def("structuredClone", structuredClone);
def("setTimeout", setTimeout);
def("clearTimeout", clearTimeout);
def("setInterval", setInterval);
def("clearInterval", clearInterval);

// deno_web - files, messaging, streams, compression, performance
def("Blob", Blob);
def("File", File);
def("FileReader", FileReader);
def("MessageChannel", MessageChannel);
def("MessagePort", MessagePort);
def("ReadableStream", ReadableStream);
def("WritableStream", WritableStream);
def("TransformStream", TransformStream);
def("ByteLengthQueuingStrategy", ByteLengthQueuingStrategy);
def("CountQueuingStrategy", CountQueuingStrategy);
def("CompressionStream", CompressionStream);
def("DecompressionStream", DecompressionStream);
def("Performance", Performance);
def("performance", performance);
def("PerformanceEntry", PerformanceEntry);
def("PerformanceMark", PerformanceMark);
def("PerformanceMeasure", PerformanceMeasure);

def("ImageData", ImageData);

// navigator is not an extension global - the runtime supplies it (real Deno does this in its
// bootstrap too). A minimal object is enough for the SSR surface; userAgent identifies the host.
def("navigator", { userAgent: "Deno/rust-svelte-host (deno_core)" });

// deno_crypto
def("Crypto", Crypto);
def("crypto", crypto);
def("CryptoKey", CryptoKey);
def("SubtleCrypto", SubtleCrypto);
