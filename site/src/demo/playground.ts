import { gsap } from "gsap";
import { all, required, wait } from "../lib/dom";
import type { Action, Request, Response } from "./protocol";

const script = ["Thank ", "accept", " for your em", "accept", ". I am looking forw", "accept", " seeing you next we", "accept"] as const;

export function setupPlayground() {
  const root = required(".playground");
  const textarea = required<HTMLTextAreaElement>("textarea", root);
  const mirror = required(".mirror", root);
  const status = required(".status", root);
  const meter = required(".meter", root);
  const savedCounter = required(".saved strong", root);
  const buttons = all<HTMLButtonElement>("button", root);
  const megabytes = Math.round(__ENGINE_BYTES__ / 1_000_000);

  let worker: Worker | undefined;
  let revision = 0;
  let suggestion = "";
  let saved = 0;
  let demoRun = 0;
  let settle: (() => void) | undefined;

  const send = (request: Request) => worker?.postMessage(request);

  const render = (correction: boolean) => {
    const typed = document.createElement("span");
    typed.textContent = textarea.value;
    const ghost = document.createElement("span");
    ghost.className = "ghost";
    ghost.textContent = correction ? ` → ${suggestion}` : suggestion;
    mirror.replaceChildren(typed, ghost, "\u200b");
    mirror.scrollTop = textarea.scrollTop;
  };

  const sendText = () => {
    suggestion = "";
    render(false);
    send({ type: "text", value: textarea.value, revision: ++revision });
  };

  const act = (action: Action) => send({ type: "action", action, revision: ++revision });

  const receive = ({ data }: MessageEvent<Response>) => {
    if (data.type === "progress") {
      meter.style.setProperty("--ratio", String(data.ratio));
      status.textContent = `Downloading the model, ${Math.round(data.ratio * 100)}% of ${megabytes} MB`;
    } else if (data.type === "failed") {
      status.textContent = "The engine could not load here. Reload the page to try again.";
    } else if (data.type === "ready") {
      status.textContent = "Running on your device";
      root.classList.add("ready");
      textarea.disabled = false;
      for (const button of buttons) button.disabled = false;
    } else if (data.revision === revision) {
      if (textarea.value !== data.text) textarea.value = data.text;
      suggestion = data.suggestion;
      if (data.accepted > 0) {
        saved += data.accepted;
        savedCounter.textContent = String(saved);
        gsap.fromTo(savedCounter, { scale: 1.8, color: "#38bdf8" }, { scale: 1, color: "#f8fafc", duration: 0.6, ease: "back.out(3)" });
      }
      render(data.correction);
      settle?.();
    }
  };

  new IntersectionObserver(
    ([entry], observer) => {
      if (!entry?.isIntersecting) return;
      observer.disconnect();
      worker = new Worker(new URL("./engine.worker.ts", import.meta.url), { type: "module" });
      worker.addEventListener("message", receive);
      send({ type: "load", url: new URL("engine.wasm", document.baseURI).href });
    },
    { rootMargin: "600px" },
  ).observe(root);

  textarea.addEventListener("input", () => {
    demoRun++;
    sendText();
  });
  textarea.addEventListener("scroll", () => {
    mirror.scrollTop = textarea.scrollTop;
  });
  textarea.addEventListener("keydown", (event) => {
    const action: Action | undefined =
      event.key === "Tab" && !event.shiftKey && suggestion
        ? "accept"
        : event.key === "ArrowRight" && event.ctrlKey && suggestion
          ? "word"
          : event.code === "Space" && event.ctrlKey
            ? "cycle"
            : event.key === "Escape" && suggestion
              ? "dismiss"
              : undefined;
    if (!action) return;
    event.preventDefault();
    demoRun++;
    act(action);
  });

  const answered = (request: () => void) =>
    new Promise<void>((resolve) => {
      settle = resolve;
      request();
    });

  const autoType = async () => {
    const run = ++demoRun;
    textarea.value = "";
    await answered(sendText);
    for (const step of script) {
      if (step === "accept") {
        await wait(650);
        if (run !== demoRun) return;
        if (suggestion) await answered(() => act("accept"));
        continue;
      }
      for (const character of step) {
        await wait(60);
        if (run !== demoRun) return;
        textarea.value += character;
        await answered(sendText);
      }
    }
  };

  for (const button of buttons) {
    button.addEventListener("click", () => {
      const action = button.dataset.action as Action | "demo";
      if (action === "demo") {
        void autoType();
        return;
      }
      demoRun++;
      textarea.focus({ preventScroll: true });
      act(action);
    });
  }
}
