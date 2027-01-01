/// <reference lib="webworker" />
import type { Action, Request, Response as Reply } from "./protocol";

interface Engine {
  memory: WebAssembly.Memory;
  init(): void;
  clear(): void;
  type_char(code: number): void;
  seed_char(code: number): void;
  seed_commit(): void;
  press(key: number): void;
  state_ptr(): number;
  state_len(): number;
}

const BACKSPACE = 1;
const actionKeys: Record<Action, number> = { dismiss: 4, accept: 5, word: 6, cycle: 7 };
const decoder = new TextDecoder();
let engine: Engine | undefined;

const reply = (response: Reply) => postMessage(response);

function read(loaded: Engine) {
  const raw = decoder.decode(new Uint8Array(loaded.memory.buffer, loaded.state_ptr(), loaded.state_len()));
  const separator = raw.indexOf("\u0001");
  return {
    correction: raw[0] === "2",
    suggestion: raw.slice(1, separator),
    text: raw.slice(separator + 1),
  };
}

async function load(url: string) {
  const response = await fetch(url);
  if (!response.ok || !response.body) throw new Error(`Engine download failed: ${response.status}`);
  let received = 0;
  const counted = response.body.pipeThrough(
    new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        received += chunk.byteLength;
        reply({ type: "progress", ratio: Math.min(received / __ENGINE_BYTES__, 1) });
        controller.enqueue(chunk);
      },
    }),
  );
  const bytes = await new globalThis.Response(counted).arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  engine = instance.exports as unknown as Engine;
  engine.init();
  reply({ type: "ready" });
}

function sync(loaded: Engine, value: string) {
  const { text } = read(loaded);
  if (value === text) return;
  if (value.startsWith(text)) {
    for (const character of value.slice(text.length)) loaded.type_char(character.codePointAt(0)!);
  } else if (text.startsWith(value)) {
    for (const _ of text.slice(value.length)) loaded.press(BACKSPACE);
  } else {
    loaded.clear();
    const last = Array.from(value).pop();
    for (const character of value.slice(0, value.length - (last?.length ?? 0))) loaded.seed_char(character.codePointAt(0)!);
    loaded.seed_commit();
    if (last) loaded.type_char(last.codePointAt(0)!);
  }
}

addEventListener("message", ({ data }: MessageEvent<Request>) => {
  if (data.type === "load") {
    load(data.url).catch(() => reply({ type: "failed" }));
    return;
  }
  if (!engine) return;
  let accepted = 0;
  if (data.type === "text") {
    sync(engine, data.value);
  } else {
    const before = read(engine).text;
    engine.press(actionKeys[data.action]);
    const after = read(engine).text;
    if (data.action === "accept" || data.action === "word") accepted = Math.max(0, after.length - before.length - 1);
  }
  reply({ type: "state", revision: data.revision, accepted, ...read(engine) });
});
