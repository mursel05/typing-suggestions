import { gsap } from "gsap";
import { all, reducedMotion, required } from "../lib/dom";

const parts = [
  ["Thank ", "you"],
  [" for your em", "ail"],
  [". I am looking forw", "ard to"],
  [" seeing you next we", "ek"],
] as const;

export function setupStory() {
  const line = required(".story-text");
  const saved = required(".story-saved");
  const key = required(".story-key");
  const steps = all(".story-steps li");

  const segments = parts.map(([typedText, ghostText]) => {
    const typed = document.createElement("span");
    const ghost = document.createElement("span");
    ghost.className = "ghost";
    line.append(typed, ghost);
    return { typed, ghost, typedText, ghostText };
  });
  const caret = document.createElement("span");
  caret.className = "caret";

  const totalSaved = parts.reduce((sum, [, ghostText]) => sum + ghostText.length - 1, 0);
  const period = document.createElement("span");
  line.append(period);
  let pressedSegment = -1;

  const pressKey = () => {
    gsap.fromTo(key, { y: 16, scale: 0.9, "--flash": 1 }, { y: 0, scale: 1, "--flash": 0, duration: 0.5, ease: "back.out(3)" });
  };

  const render = (progress: number) => {
    const position = Math.min(progress * parts.length, parts.length);
    const active = Math.min(Math.floor(position), parts.length - 1);
    const local = position - active;
    let savedKeys = 0;
    let step = 0;
    segments.forEach(({ typed, ghost, typedText, ghostText }, index) => {
      const amount = index < active ? 1 : index === active ? local : 0;
      typed.textContent = typedText.slice(0, Math.round(Math.min(amount / 0.5, 1) * typedText.length));
      ghost.textContent = amount >= 0.55 ? ghostText : "";
      const accepted = amount >= 0.82;
      ghost.classList.toggle("accepted", accepted);
      if (accepted) savedKeys += ghostText.length - 1;
      if (index === active) {
        step = accepted ? 2 : amount >= 0.55 ? 1 : 0;
        const anchor = accepted ? ghost : typed;
        anchor.after(caret);
        if (accepted && pressedSegment !== index) pressKey();
        pressedSegment = accepted ? index : -1;
      }
    });
    period.textContent = position >= parts.length ? "." : "";
    if (period.textContent) period.after(caret);
    saved.textContent = String(savedKeys);
    steps.forEach((element, index) => element.classList.toggle("on", index === step));
  };

  if (reducedMotion) {
    render(1);
    saved.textContent = String(totalSaved);
    return;
  }

  const state = { progress: 0 };
  render(0);
  gsap.to(state, {
    progress: 1,
    ease: "none",
    onUpdate: () => render(state.progress),
    scrollTrigger: { trigger: ".story", start: "top top", end: "+=320%", pin: ".story-stage", scrub: 0.4 },
  });
}
